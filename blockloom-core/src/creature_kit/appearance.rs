//! Content-addressed appearances. The consumer owns births, body state and active versions.
use super::{
    Profile, Rig,
    refs::PartRef,
    surface::{Book, Stretch},
};
use crate::{project::Project, scene::Visual, vfs};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs, path::Path};

mod closet;
mod fit;
mod mount;
pub use closet::Closet;
pub use fit::Fit;
pub use mount::{Mount, Occurrence, Prepared};

/// Pin the complete key with the recipe version. Display names and actor IDs are local.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KitRef {
    pub family: String,
    pub profile: Profile,
    pub digest: String,
}

impl KitRef {
    /// From the plain words another system saved.
    pub fn read(family: &str, profile: &str, digest: &str) -> Result<Self, String> {
        let profile = match profile {
            "Smooth" => Profile::Smooth,
            "Cubic" => Profile::Cubic,
            _ => {
                return Err(format!(
                    "A {profile} look has no volume to wear: choose a Smooth or Cubic one"
                ));
            }
        };
        Ok(Self {
            family: family.into(),
            profile,
            digest: digest.into(),
        })
    }
}

/// The mirror image of a slot, for the right side of a body.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Side {
    pub mm: [[i32; 3]; 2],
    pub visual: Visual,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Slot {
    part: PartRef,
    socket: Option<String>,
    owner: String,
    /// Rounded local limits in millimetres. Paper has no physical size.
    mm: Option<[[i32; 3]; 2]>,
    visual: Visual,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    right: Option<Side>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stretch: Option<Stretch>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Index {
    format: u16,
    family: String,
    profile: Profile,
    source: String,
    slots: BTreeMap<String, Slot>,
}

impl Index {
    /// Looks without a right side or limits keep the first format, and with it their digest.
    fn format(slots: &BTreeMap<String, Slot>) -> u16 {
        let plain = |s: &Slot| s.right.is_none() && s.stretch.is_none();
        if slots.values().all(plain) { 1 } else { 2 }
    }
}

pub struct Edition {
    key: KitRef,
    index: Index,
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn invalid() -> String {
    "Appearance has changed or is missing: restore the pinned edition and its assets".into()
}

fn lost(file: &str) -> String {
    format!("A file is missing or changed: restore {file} from the project that made this look")
}

/// A folder, a web page and an Android package all answer here.
fn read(path: &Path, limit: u64) -> Option<Vec<u8>> {
    if let Ok(stat) = path.symlink_metadata()
        && (!stat.is_file() || stat.len() > limit)
    {
        return None;
    }
    vfs::read(path).ok().filter(|b| b.len() as u64 <= limit)
}

fn encode(value: &impl Serialize) -> Result<Vec<u8>, String> {
    serde_json::to_vec(value).map_err(|_| invalid())
}

fn path(key: &KitRef) -> String {
    format!("assets/creatures/editions/{}.json", key.digest)
}

impl Edition {
    pub fn key(&self) -> &KitRef {
        &self.key
    }

    /// Only use this when choosing a look for a new version.
    pub fn current(dir: &Path) -> Result<Self, String> {
        let bytes = read(&dir.join("looks.json"), 4096).ok_or_else(|| lost("looks.json"))?;
        let key = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
        Self::open(dir, &key)
    }

    /// Loading an older version requires no editor, reimport or generator.
    pub fn open(dir: &Path, key: &KitRef) -> Result<Self, String> {
        Self::open_noting(dir, key, &mut |_| {})
    }

    /// The same. Every file is named to `reads` just before it is read.
    fn open_noting(
        dir: &Path,
        key: &KitRef,
        reads: &mut dyn FnMut(&Path),
    ) -> Result<Self, String> {
        let mut read = |path: &Path, limit| {
            reads(path);
            read(path, limit)
        };
        if key.digest.len() != 64 || !key.digest.bytes().all(|v| v.is_ascii_hexdigit()) {
            return Err(invalid());
        }
        let file = path(key);
        let bytes = read(&dir.join(&file), 2 * 1024 * 1024)
            .filter(|bytes| digest(bytes) == key.digest)
            .ok_or_else(|| lost(&file))?;
        let index: Index = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
        if index.format != Index::format(&index.slots)
            || index.family != key.family
            || index.profile != key.profile
            || index.slots.len() > 320
        {
            return Err(invalid());
        }
        let mut budget = 64 * 1024 * 1024;
        let mut checked = std::collections::BTreeSet::new();
        for (name, slot) in &index.slots {
            if slot.part.family != key.family
                || &slot.part.path != name
                || !index.slots.contains_key(&slot.owner)
            {
                return Err(invalid());
            }
            if let Some(limits) = &slot.stretch {
                limits.validate().map_err(|e| format!("{name} {e}"))?;
            }
            let right = slot.right.as_ref().map(|s| (&s.visual, Some(&s.mm)));
            for (visual, mm) in std::iter::once((&slot.visual, slot.mm.as_ref())).chain(right) {
                let (file, end) = match (visual, key.profile) {
                    (Visual::Image { path, .. }, Profile::Planar) if mm.is_none() => (path, "png"),
                    (Visual::Model { path, scale, .. }, p)
                        if *scale == [1.; 3] && p != Profile::Planar && mm.is_some() =>
                    {
                        (path, "glb")
                    }
                    _ => return Err(invalid()),
                };
                if checked.insert(file) {
                    let id = file
                        .strip_prefix("assets/creatures/")
                        .and_then(|s| s.strip_suffix(&format!(".{end}")))
                        .ok_or_else(invalid)?;
                    if id.len() != 64 || !id.bytes().all(|v| v.is_ascii_hexdigit()) {
                        return Err(invalid());
                    }
                    let data = read(&dir.join(file), budget)
                        .filter(|data| digest(data) == id)
                        .ok_or_else(|| lost(file))?;
                    budget -= data.len() as u64;
                }
            }
        }
        Ok(Self {
            key: key.clone(),
            index,
        })
    }

    pub fn visual(&self, part: &PartRef) -> Result<&Visual, String> {
        Ok(&self.slot(part)?.visual)
    }

    fn slot(&self, part: &PartRef) -> Result<&Slot, String> {
        self.index
            .slots
            .get(&part.path)
            .filter(|s| &s.part == part)
            .ok_or_else(|| {
                "This look has no such slot: choose one it has, with the same function".into()
            })
    }

    pub(super) fn make(
        project: &Project,
        rig: &Rig,
        book: &Book,
        bounds: BTreeMap<String, [[i32; 3]; 2]>,
        mut rights: BTreeMap<String, Side>,
    ) -> Result<Self, String> {
        let mut slots = BTreeMap::new();
        for (owner, surface) in &book.parts {
            for name in std::iter::once(owner).chain(&surface.mate) {
                let role = &rig.roles[name];
                let visual = project
                    .actor(&role.actor)
                    .and_then(|a| a.visual())
                    .ok_or_else(invalid)?
                    .clone();
                slots.insert(
                    name.clone(),
                    Slot {
                        part: rig.reference(name)?,
                        socket: role.socket.clone(),
                        owner: owner.clone(),
                        mm: bounds.get(name).copied(),
                        visual,
                        right: rights.remove(name),
                        stretch: surface.stretch,
                    },
                );
            }
        }
        let index = Index {
            format: Index::format(&slots),
            family: book.family.clone(),
            profile: book.profile,
            source: digest(&encode(&book.parts)?),
            slots,
        };
        let key = KitRef {
            family: book.family.clone(),
            profile: book.profile,
            digest: digest(&encode(&index)?),
        };
        Ok(Self { index, key })
    }

    pub(super) fn write(&self, dir: &Path, book: &Book) -> Result<(), String> {
        if digest(&encode(&book.parts)?) != self.index.source
            || book.family != self.key.family
            || book.profile != self.key.profile
        {
            return Err("Edited appearance: bake the current surfaces before publication".into());
        }
        let file = dir.join(path(&self.key));
        fs::create_dir_all(dir.join("assets/creatures/editions")).map_err(|_| invalid())?;
        let bytes = encode(&self.index)?;
        match fs::File::create_new(&file) {
            Ok(mut out) => std::io::Write::write_all(&mut out, &bytes).map_err(|_| invalid())?,
            Err(e)
                if e.kind() == std::io::ErrorKind::AlreadyExists
                    && read(&file, bytes.len() as u64).as_ref() == Some(&bytes) =>
            {
                ()
            }
            Err(_) => return Err(invalid()),
        }
        fs::write(dir.join("looks.json"), encode(&self.key)?).map_err(|_| invalid())
    }

    pub(super) fn check(&self, game: &Project, rig: &Rig, book: &Book) -> Result<(), String> {
        if self.key.family != book.family
            || self.key.profile != book.profile
            || self.index.source != digest(&encode(&book.parts)?)
            || self.index.slots.len() != book.keys().len()
        {
            return Err(invalid());
        }
        for path in book.keys() {
            let binding = &rig.roles[&path];
            let slot = self.slot(&rig.reference(&path)?)?;
            if binding.socket != slot.socket
                || game.actor(&binding.actor).and_then(|a| a.visual()) != Some(&slot.visual)
            {
                return Err(invalid());
            }
        }
        Ok(())
    }
}
