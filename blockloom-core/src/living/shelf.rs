//! The same as [`super::store`] for a place that only keeps text by name,
//! like a browser's storage: the last whole copy and what was accepted
//! since. Each name is written whole or not at all, and nothing makes two of
//! them change together, so the journal says which copy it follows and is
//! nothing without it.
//!
//! No lock is to be had there. The last one to open a world owns it, and
//! whoever had it before finds out at the next write and stops writing.

use super::provider::Providers;
use super::store::{Journal, Opened, Trouble, copy_bytes, copy_from, framed};
use super::world::{Logged, Saved, World};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;

/// Journal lines and bytes after which a whole copy is due: all of it is
/// written again for each line.
const LINES: u64 = 500;
const BYTES: usize = 128 * 1024;

/// Text kept by name.
pub trait Shelf {
    fn get(&self, name: &str) -> Result<Option<String>, String>;
    fn set(&self, name: &str, text: &str) -> Result<(), String>;
    fn remove(&self, name: &str) -> Result<(), String>;
}

/// What a shelf keeps for a save's world.
pub const COPY: &str = "blockloom-living:";
pub const SINCE: &str = "blockloom-living-since:";
pub const OWNER: &str = "blockloom-living-owner:";
pub const ASIDE: &str = "blockloom-living-aside:";

/// Everything a deleted save takes along.
pub fn delete(shelf: &impl Shelf, save: &str) {
    for kind in [COPY, SINCE, OWNER, ASIDE] {
        let _ = shelf.remove(&format!("{kind}{save}"));
    }
}

/// Why `text` may not be written under `name`. A copy and a journal both
/// start with their owner, who has to be the last one that opened the world,
/// and a copy's own name: a journal only goes beside the copy it follows.
pub fn refusal(shelf: &impl Shelf, name: &str, text: &str) -> Option<Trouble> {
    let head = |text: &str| -> (String, String) {
        let mut words = text.split([' ', '\n']).map(str::to_string);
        (
            words.next().unwrap_or_default(),
            words.next().unwrap_or_default(),
        )
    };
    let (kind, save) = [COPY, SINCE]
        .iter()
        .find_map(|kind| Some((*kind, name.strip_prefix(kind)?)))?;
    let (owner, of) = head(text);
    if let Ok(Some(last)) = shelf.get(&format!("{OWNER}{save}"))
        && last != owner
    {
        return Some(Trouble::Elsewhere);
    }
    let copy = || shelf.get(&format!("{COPY}{save}")).ok().flatten();
    if kind == SINCE && copy().map(|copy| head(&copy).1) != Some(of) {
        return Some(Trouble::Disk(
            "the last whole copy isn't there yet".to_string(),
        ));
    }
    None
}

/// A word nobody else has: for an owner, or a copy.
pub fn somebody() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

pub struct TextStore<S> {
    shelf: S,
    save: String,
    owner: String,
    /// The name of the copy the journal follows. None before the first. Two
    /// copies can hold the same world, so what is in it won't do.
    copy: Option<String>,
    /// The journal as it was last written.
    since: String,
    lines: u64,
    over: bool,
}

impl<S: Shelf> TextStore<S> {
    /// Opens the world of `save` and takes it over. `owner` is a word nobody
    /// else uses.
    pub fn open(
        shelf: S,
        save: &str,
        owner: &str,
        providers: &Providers,
    ) -> Result<(Self, Option<Opened>), Trouble> {
        let mut store = Self::start_over(shelf, save, owner);
        store.over = false;
        let copy = store.get(COPY)?;
        let since = store.get(SINCE)?;
        let Some(copy) = copy else {
            if since.is_some_and(|text| journal(&text).is_ok_and(|(_, j)| !j.lines.is_empty())) {
                return Err(Trouble::Broken(
                    "its journal is there and the world it belongs to is missing".to_string(),
                ));
            }
            return Ok((store, None));
        };
        let mut words = copy.splitn(3, ' ').skip(1);
        let (name, text) = (
            words.next().unwrap_or_default().to_string(),
            words.next().unwrap_or_default(),
        );
        let mut world = BASE64
            .decode(text)
            .map_err(|e| format!("the save is damaged: {e}"))
            .and_then(|bytes| copy_from(&bytes))
            .and_then(|saved| World::open(saved, providers))
            .map_err(Trouble::Broken)?;
        if let Some(text) = since {
            let (follows, journal) = journal(&text)?;
            // One that follows an older copy is in this one already.
            if follows == name {
                world.replay(&journal.lines).map_err(Trouble::Broken)?;
                store.lines = journal.lines.len() as u64;
                store.since = text.split_once('\n').map_or("", |(_, rest)| rest).into();
            }
        }
        store.copy = Some(name);
        Ok((
            store,
            Some(Opened {
                world,
                repaired: None,
            }),
        ))
    }

    /// Takes a save for a new world. What is there stays until the new one
    /// is first kept.
    pub fn start_over(shelf: S, save: &str, owner: &str) -> Self {
        let store = Self {
            shelf,
            save: save.to_string(),
            owner: owner.to_string(),
            copy: None,
            since: String::new(),
            lines: 0,
            over: true,
        };
        // Storage that is off or full says so at the first write.
        let _ = store.set(OWNER, owner);
        store
    }

    fn get(&self, kind: &str) -> Result<Option<String>, Trouble> {
        self.shelf
            .get(&format!("{kind}{}", self.save))
            .map_err(Trouble::Disk)
    }

    fn set(&self, kind: &str, text: &str) -> Result<(), Trouble> {
        let name = format!("{kind}{}", self.save);
        if let Some(why) = refusal(&self.shelf, &name, text) {
            return Err(why);
        }
        self.shelf.set(&name, text).map_err(Trouble::Disk)
    }

    /// Writes down what the world accepted. What can't be written is in the
    /// next copy, which is due at once.
    pub fn append(&mut self, lines: &[Logged]) -> Result<(), Trouble> {
        let Some(copy) = &self.copy else {
            return Err(Trouble::Disk("no whole copy could be kept yet".to_string()));
        };
        if lines.is_empty() {
            return Ok(());
        }
        let mut since = self.since.clone();
        if since.is_empty() {
            since = framed(0, "null");
        }
        for (i, line) in lines.iter().enumerate() {
            let json = serde_json::to_string(line)
                .map_err(|e| Trouble::Disk(format!("a line couldn't be written: {e}")))?;
            since.push_str(&framed(self.lines + 1 + i as u64, &json));
        }
        let result = self.set(SINCE, &format!("{} {copy}\n{since}", self.owner));
        if result.is_ok() {
            self.since = since;
            self.lines += lines.len() as u64;
        } else {
            self.copy = None;
        }
        result
    }

    /// Keeps a whole new copy, which has everything in it.
    pub fn keep(&mut self, saved: &Saved) -> Result<(), Trouble> {
        // The journal has no room for what led up to it, so if this fails
        // the next write is a copy as well.
        self.copy = None;
        if self.over {
            if let Some(old) = self.get(COPY)? {
                // The one before that makes room. Without room for it the
                // new world goes first.
                let _ = self.shelf.remove(&format!("{ASIDE}{}", self.save));
                let _ = self.set(ASIDE, &old);
            }
            self.over = false;
        }
        let name = somebody();
        let packed = BASE64.encode(copy_bytes(saved)?);
        self.set(COPY, &format!("{} {name} {packed}", self.owner))?;
        self.copy = Some(name);
        self.since.clear();
        // The journal there follows the copy before and counts for nothing.
        self.lines = 0;
        Ok(())
    }

    /// Only a whole copy will do.
    pub fn needs_copy(&self) -> bool {
        self.copy.is_none()
    }

    /// A whole copy is due.
    pub fn full(&self) -> bool {
        self.lines >= LINES || self.since.len() >= BYTES
    }

    pub fn lines(&self) -> u64 {
        self.lines
    }
}

/// The copy a journal follows, and the journal.
fn journal(text: &str) -> Result<(String, Journal), Trouble> {
    let (head, rest) = text.split_once('\n').unwrap_or((text, ""));
    let follows = head
        .split_once(' ')
        .map(|(_, copy)| copy.to_string())
        .ok_or_else(|| Trouble::Broken("its journal makes no sense".to_string()))?;
    let journal = Journal::parse(rest.as_bytes())?;
    // A name is written whole, so half a line is damage here.
    if journal.torn {
        return Err(Trouble::Broken("its journal is damaged".to_string()));
    }
    Ok((follows, journal))
}
