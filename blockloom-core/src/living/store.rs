//! Where a living world is kept: a whole copy now and then, and a journal of
//! what it was asked since. A crash loses at most what was never confirmed,
//! and damage is reported, never papered over with a new world.
//!
//! One folder per world:
//! - `world-<n>` is a whole copy.
//! - `since-<n>` is everything accepted after it, one checked line each.
//!
//! The copy before the newest stays with its journal, so a copy that went
//! bad can be worked out again.
//!
//! Beside the folder:
//! - `<name>.lock` is held by the one game that may write here. It is not
//!   inside, so it stays held while the folder itself is moved.
//! - `<name>.aside-<n>` are the last few worlds that were started over.
//! - `<name>.damaged-<n>` are worlds that couldn't be read when they were.
//!   Those are never cleared away.

use super::provider::Providers;
use super::world::{Logged, Saved, World, mark_of};
use crate::files;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};

const HEADER: &str = "blockloom living world 1";
/// Worlds that were started over and are still kept.
const ASIDE: usize = 3;
/// Lines the disk wouldn't take that are held on to. Past this only a whole
/// copy will do.
const OWED: usize = 20_000;

/// Why a kept world can't be used. Nothing was changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trouble {
    /// Another game has it open.
    Taken,
    /// Another tab of this browser took it over.
    Elsewhere,
    /// What is there is damaged or can't be continued: what is wrong.
    Broken(String),
    /// The disk said no.
    Disk(String),
}

impl std::fmt::Display for Trouble {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Trouble::Taken => write!(
                f,
                "Another running game has this living world open: close that one first"
            ),
            Trouble::Elsewhere => write!(
                f,
                "Another tab opened this save's living world, so it isn't saved from here any more: close one of them and start the game again"
            ),
            Trouble::Broken(why) => write!(
                f,
                "This save's living world can't be opened: {why}. It was left as it is: set it aside to start a new one"
            ),
            Trouble::Disk(why) => write!(f, "The living world can't be saved: {why}"),
        }
    }
}

/// An open world folder. Only one exists per folder at a time.
#[derive(Debug)]
pub struct Store {
    dir: PathBuf,
    /// Held for as long as this is.
    _lock: File,
    number: u64,
    /// None while nothing can be added to: before the first copy, and when
    /// the last write left it in a state nobody knows.
    journal: Option<File>,
    lines: u64,
    size: u64,
    /// Lines the disk turned down. They go first next time.
    owed: Vec<Logged>,
    /// What is in the folder is another world, which goes aside the moment
    /// this one is first kept.
    over: bool,
}

/// A world out of a folder.
pub struct Opened {
    pub world: World,
    /// Something was wrong and could be put right exactly: what.
    pub repaired: Option<String>,
}

impl Store {
    fn locked(dir: &Path) -> Result<Self, Trouble> {
        if let Some(parent) = dir.parent() {
            std::fs::create_dir_all(parent).map_err(|e| disk(parent, e))?;
        }
        Ok(Self {
            _lock: lock(dir)?,
            dir: dir.to_path_buf(),
            number: 0,
            journal: None,
            lines: 0,
            size: 0,
            owed: Vec::new(),
            over: false,
        })
    }

    /// Opens a folder and the world in it, if there is one.
    pub fn open(dir: &Path, providers: &Providers) -> Result<(Self, Option<Opened>), Trouble> {
        let mut store = Self::locked(dir)?;
        files::sweep_temp_files(dir);
        let copies = numbered(dir, "world-")?;
        let Some(&newest) = copies.last() else {
            for number in numbered(dir, "since-")? {
                if !Journal::read(&dir.join(format!("since-{number}")))?
                    .lines
                    .is_empty()
                {
                    return Err(Trouble::Broken(
                        "its journal is there and the world it belongs to is missing".to_string(),
                    ));
                }
            }
            return Ok((store, None));
        };
        let path = store.since_path(newest);
        let since = Journal::read(&path)?;
        let mut repaired = None;
        let opened =
            read_copy(&store.copy_path(newest)).and_then(|saved| World::open(saved, providers));
        let mut world = match opened {
            Ok(world) => world,
            Err(why) => {
                // The copy before it and all that came between come to the
                // same world.
                let mut world = store
                    .work_out(copies.iter().rev().nth(1).copied(), &since, providers)
                    .map_err(|second| Trouble::Broken(format!("{why}, and {second}")))?;
                repaired = Some((why, world.save()));
                world
            }
        };
        world.replay(&since.lines).map_err(Trouble::Broken)?;
        let repaired = match repaired {
            // It goes back where it was, so it can be fallen back on again.
            Some((why, saved)) => {
                files::write_atomic(&store.copy_path(newest), copy_bytes(&saved)?)
                    .map_err(Trouble::Disk)?;
                Some(format!(
                    "The newest copy couldn't be used ({why}). It was worked out again from the one before"
                ))
            }
            None => since.torn.then(|| {
                "The game stopped in the middle of saving. What wasn't saved yet didn't happen"
                    .to_string()
            }),
        };
        // Go on right after the last whole line.
        let mut file = OpenOptions::new()
            .write(true)
            .open(&path)
            .map_err(|e| disk(&path, e))?;
        if since.torn {
            file.set_len(since.size)
                .and_then(|()| file.sync_all())
                .map_err(|e| disk(&path, e))?;
        }
        file.seek(SeekFrom::End(0)).map_err(|e| disk(&path, e))?;
        store.number = newest;
        store.journal = Some(file);
        store.lines = since.lines.len() as u64;
        store.size = since.size;
        Ok((store, Some(Opened { world, repaired })))
    }

    /// Takes a folder for a new world, whatever is in it. That stays as it
    /// is until the new one is first kept, and is put aside then.
    pub fn start_over(dir: &Path) -> Result<Self, Trouble> {
        let mut store = Self::locked(dir)?;
        store.over = exists(dir);
        Ok(store)
    }

    fn work_out(
        &self,
        before: Option<u64>,
        since: &Journal,
        providers: &Providers,
    ) -> Result<World, String> {
        let before = before.ok_or("there is no older copy")?;
        let follows = since
            .follows
            .ok_or("the older copy doesn't lead up to it")?;
        let saved = read_copy(&self.copy_path(before))?;
        let between = Journal::read(&self.since_path(before)).map_err(|e| e.to_string())?;
        if between.torn || between.lines.len() as u64 != follows {
            return Err("part of the journal between them is missing".to_string());
        }
        let mut world = World::open(saved, providers)?;
        world.replay(&between.lines)?;
        Ok(world)
    }

    /// Writes down what the world accepted. Once this answers, a crash
    /// can't lose it. When it can't, the lines are kept for the next write,
    /// unless [`Store::needs_copy`].
    pub fn append(&mut self, lines: Vec<Logged>) -> Result<(), Trouble> {
        if self.needs_copy() {
            // The next copy holds all of it.
            return Err(Trouble::Disk("no whole copy could be kept yet".to_string()));
        }
        self.owed.extend(lines);
        let result = self.write_owed();
        if self.owed.len() > OWED {
            self.journal = None;
        }
        if self.journal.is_none() {
            self.owed = Vec::new();
        }
        result
    }

    /// Nothing can be added until a whole copy is kept.
    pub fn needs_copy(&self) -> bool {
        self.journal.is_none() || self.over
    }

    fn write_owed(&mut self) -> Result<(), Trouble> {
        if self.owed.is_empty() {
            return Ok(());
        }
        let mut text = String::new();
        for (i, line) in self.owed.iter().enumerate() {
            let json = serde_json::to_string(line)
                .map_err(|e| Trouble::Disk(format!("a line couldn't be written: {e}")))?;
            text.push_str(&framed(self.lines + 1 + i as u64, &json));
        }
        let path = self.since_path(self.number);
        let Some(journal) = &mut self.journal else {
            return Err(Trouble::Disk("no copy was kept yet".to_string()));
        };
        let wrote = journal
            .write_all(text.as_bytes())
            .and_then(|()| journal.sync_data());
        if let Err(e) = wrote {
            // Half a line must not end up in the middle.
            let back = journal
                .set_len(self.size)
                .and_then(|()| journal.seek(SeekFrom::End(0)));
            if back.is_err() {
                self.journal = None;
            }
            return Err(disk(&path, e));
        }
        self.size += text.len() as u64;
        self.lines += self.owed.len() as u64;
        self.owed.clear();
        Ok(())
    }

    /// Keeps a whole new copy with a new journal after it. `lines` are what
    /// led up to it since the last call. The copy before stays until the
    /// next one. When it can't, the old journal goes on.
    pub fn keep(&mut self, lines: Vec<Logged>, saved: &Saved) -> Result<(), Trouble> {
        self.keep_copy(Some(lines), saved)
    }

    fn keep_copy(&mut self, lines: Option<Vec<Logged>>, saved: &Saved) -> Result<(), Trouble> {
        saved.check_participant().map_err(Trouble::Broken)?;
        let lines = if saved.participant.is_some() {
            None
        } else {
            lines
        };
        if lines.is_none() {
            // No complete history. Keep the last good journal intact,
            // including if this copy fails and must be tried again.
            self.journal = None;
            self.owed.clear();
        }
        let over = self.over;
        if over {
            put_aside(&self.dir)?;
            self.over = false;
        }
        std::fs::create_dir_all(&self.dir).map_err(|e| disk(&self.dir, e))?;
        // The old journal ends with exactly what the copy has to come to. A
        // save deleted under the run has none any more.
        if self.journal.is_some() && !self.since_path(self.number).exists() {
            self.journal = None;
        }
        let mut follows = None;
        if self.journal.is_some()
            && let Some(lines) = lines
        {
            self.owed.extend(lines);
            self.owed.push(mark_of(&saved.state));
            if self.write_owed().is_ok() {
                follows = Some(self.lines);
            }
        }
        let next = self.number + 1;
        // The copy's own name is what makes it count, so its journal is
        // ready first.
        let path = self.since_path(next);
        let header = framed(0, &serde_json::to_string(&follows).unwrap_or_default());
        let journal = File::create(&path)
            .and_then(|mut file| {
                file.write_all(header.as_bytes())?;
                file.sync_all()?;
                Ok(file)
            })
            .map_err(|e| disk(&path, e))?;
        if let Err(why) = files::write_atomic(&self.copy_path(next), copy_bytes(saved)?) {
            // Windows deletes no file that is still open.
            {
                let _closed = journal;
            }
            let _ = std::fs::remove_file(&path);
            return Err(Trouble::Disk(why));
        }
        self.number = next;
        self.journal = Some(journal);
        self.lines = 0;
        self.size = header.len() as u64;
        self.owed.clear();
        // What nothing needs any more. Failing only leaves a file behind.
        for kind in ["world-", "since-"] {
            for old in numbered(&self.dir, kind).unwrap_or_default() {
                if old + 1 < next {
                    let _ = std::fs::remove_file(self.dir.join(format!("{kind}{old}")));
                }
            }
        }
        if over {
            clear_aside(&self.dir);
        }
        Ok(())
    }

    /// Lines written since the last whole copy.
    pub fn lines(&self) -> u64 {
        self.lines
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn copy_path(&self, number: u64) -> PathBuf {
        self.dir.join(format!("world-{number}"))
    }

    fn since_path(&self, number: u64) -> PathBuf {
        self.dir.join(format!("since-{number}"))
    }
}

/// A name beside the folder: `game.living.lock`.
fn beside(dir: &Path, what: &str) -> PathBuf {
    let name = dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    dir.with_file_name(format!("{name}.{what}"))
}

/// Moves a world out of the way in one go, so a new one can start.
/// Everything in it is kept, under a name this answers.
fn put_aside(dir: &Path) -> Result<PathBuf, Trouble> {
    if !dir.is_dir() {
        return Ok(dir.to_path_buf());
    }
    let kind = if readable(dir) { "aside-" } else { "damaged-" };
    let next = beside_numbers(dir, kind)?.last().map_or(1, |last| last + 1);
    let free = beside(dir, &format!("{kind}{next}"));
    std::fs::rename(dir, &free).map_err(|e| disk(dir, e))?;
    Ok(free)
}

/// Whether the newest copy and what came after it are whole.
fn readable(dir: &Path) -> bool {
    numbered(dir, "world-").is_ok_and(|copies| {
        copies.last().is_some_and(|newest| {
            read_copy(&dir.join(format!("world-{newest}"))).is_ok()
                && Journal::read(&dir.join(format!("since-{newest}"))).is_ok()
        })
    })
}

fn beside_numbers(dir: &Path, kind: &str) -> Result<Vec<u64>, Trouble> {
    let name = beside(dir, kind);
    let name = name.file_name().unwrap_or_default().to_string_lossy();
    numbered(dir.parent().unwrap_or(dir), &name)
}

/// Lets go of the oldest worlds that were started over. The numbers only go
/// up, so the oldest is the lowest however an earlier try ended.
fn clear_aside(dir: &Path) {
    let numbers = beside_numbers(dir, "aside-").unwrap_or_default();
    for old in &numbers[..numbers.len().saturating_sub(ASIDE)] {
        let _ = std::fs::remove_dir_all(beside(dir, &format!("aside-{old}")));
    }
}

/// Deletes a save's living world and every one put aside from it. Answers
/// whether there was one.
pub fn delete(dir: &Path) -> Result<bool, String> {
    let there = dir.is_dir();
    let mut all = vec![dir.to_path_buf()];
    for kind in ["aside-", "damaged-"] {
        for n in beside_numbers(dir, kind).map_err(|e| e.to_string())? {
            all.push(beside(dir, &format!("{kind}{n}")));
        }
    }
    for path in all.iter().filter(|path| path.is_dir()) {
        std::fs::remove_dir_all(path).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(there)
}

/// Whether there is a world in this folder at all.
pub fn exists(dir: &Path) -> bool {
    ["world-", "since-"]
        .iter()
        .any(|kind| numbered(dir, kind).is_ok_and(|list| !list.is_empty()))
}

fn lock(dir: &Path) -> Result<File, Trouble> {
    let path = beside(dir, "lock");
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .map_err(|e| disk(&path, e))?;
    // One that is just closing gets a moment to finish.
    for _ in 0..25 {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(std::fs::TryLockError::WouldBlock) => {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(std::fs::TryLockError::Error(e)) => return Err(disk(&path, e)),
        }
    }
    Err(Trouble::Taken)
}

fn disk(path: &Path, e: std::io::Error) -> Trouble {
    Trouble::Disk(format!("{}: {e}", path.display()))
}

/// The numbers of the files called `<kind><number>`, in order.
fn numbered(dir: &Path, kind: &str) -> Result<Vec<u64>, Trouble> {
    let mut found: Vec<u64> = match std::fs::read_dir(dir) {
        Ok(entries) => entries
            .flatten()
            .filter_map(|e| e.file_name().to_str()?.strip_prefix(kind)?.parse().ok())
            .collect(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(disk(dir, e)),
    };
    found.sort_unstable();
    Ok(found)
}

/// One journal line: its checksum, its number and what it says.
pub(super) fn framed(number: u64, json: &str) -> String {
    let said = format!("{number} {json}");
    format!("{:08x} {said}\n", crc32fast::hash(said.as_bytes()))
}

fn unframed(line: &str) -> Option<(u64, &str)> {
    let (sum, said) = line.split_once(' ')?;
    if sum.len() != 8 || u32::from_str_radix(sum, 16).ok()? != crc32fast::hash(said.as_bytes()) {
        return None;
    }
    let (number, json) = said.split_once(' ')?;
    Some((number.parse().ok()?, json))
}

#[derive(Debug, Default)]
pub(super) struct Journal {
    /// What it follows: how many lines the journal before this one ended
    /// with.
    pub follows: Option<u64>,
    pub lines: Vec<Logged>,
    /// Bytes that hold whole lines.
    size: u64,
    /// There was half a line after them.
    pub torn: bool,
}

impl Journal {
    fn read(path: &Path) -> Result<Self, Trouble> {
        let bytes = std::fs::read(path).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                Trouble::Broken("the journal that goes with it is missing".to_string())
            } else {
                disk(path, e)
            }
        })?;
        Self::parse(&bytes)
    }

    pub(super) fn parse(bytes: &[u8]) -> Result<Self, Trouble> {
        let mut journal = Self::default();
        let mut next = 0;
        let mut rest = bytes;
        while !rest.is_empty() {
            let end = rest.iter().position(|b| *b == b'\n');
            let line = end
                .and_then(|end| std::str::from_utf8(&rest[..end]).ok())
                .and_then(unframed);
            let Some((number, json)) = line else {
                // Only the last write can have been cut short. Anything
                // whole after it means the file itself went bad.
                let whole = rest
                    .split(|b| *b == b'\n')
                    .skip(1)
                    .filter_map(|line| std::str::from_utf8(line).ok())
                    .any(|line| unframed(line).is_some());
                if whole || next == 0 {
                    return Err(Trouble::Broken(format!(
                        "line {next} of its journal is damaged"
                    )));
                }
                journal.torn = true;
                break;
            };
            if number != next {
                return Err(Trouble::Broken(format!(
                    "line {next} of its journal is missing"
                )));
            }
            let odd =
                |e| Trouble::Broken(format!("line {next} of its journal makes no sense: {e}"));
            if number == 0 {
                journal.follows = serde_json::from_str(json).map_err(odd)?;
            } else {
                journal.lines.push(serde_json::from_str(json).map_err(odd)?);
            }
            let used = end.expect("it was whole") + 1;
            journal.size += used as u64;
            rest = &rest[used..];
            next += 1;
        }
        Ok(journal)
    }
}

/// A whole copy as one checked, packed block of bytes.
pub fn copy_bytes(saved: &Saved) -> Result<Vec<u8>, Trouble> {
    saved.check_participant().map_err(Trouble::Broken)?;
    let odd = |e: String| Trouble::Disk(format!("the world couldn't be written: {e}"));
    let mut packed = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    serde_json::to_writer(std::io::BufWriter::new(&mut packed), saved)
        .map_err(|e| odd(e.to_string()))?;
    let packed = packed.finish().map_err(|e| odd(e.to_string()))?;
    let mut bytes = format!("{HEADER} {:08x}\n", crc32fast::hash(&packed)).into_bytes();
    bytes.extend(packed);
    Ok(bytes)
}

/// Reads what [`copy_bytes`] made.
pub fn copy_from(bytes: &[u8]) -> Result<Saved, String> {
    let end = bytes
        .iter()
        .take(HEADER.len() + 16)
        .position(|b| *b == b'\n')
        .ok_or("it isn't a living world")?;
    let sum = std::str::from_utf8(&bytes[..end])
        .ok()
        .and_then(|head| head.strip_prefix(HEADER))
        .and_then(|sum| u32::from_str_radix(sum.trim(), 16).ok())
        .ok_or("it isn't a living world this version can read")?;
    let packed = &bytes[end + 1..];
    if crc32fast::hash(packed) != sum {
        return Err("the file is damaged".to_string());
    }
    let mut json = Vec::new();
    flate2::read::ZlibDecoder::new(packed)
        .read_to_end(&mut json)
        .map_err(|e| format!("the file is damaged: {e}"))?;
    serde_json::from_slice(&json).map_err(|e| format!("the file makes no sense: {e}"))
}

fn read_copy(path: &Path) -> Result<Saved, String> {
    copy_from(&std::fs::read(path).map_err(|e| e.to_string())?)
}

// ── Off the game's thread ───────────────────────────────────────────────

enum Job {
    Append(u64, Vec<Logged>),
    Keep(u64, Option<Vec<Logged>>, Box<Saved>),
}

#[derive(Debug, Default)]
struct Written {
    /// Everything up to here is safe.
    ticket: u64,
    /// Everything up to here was tried.
    tried: u64,
    trouble: Option<Trouble>,
    needs_copy: bool,
}

/// Does the writing on its own thread, in order, and says how far it is.
/// Dropping it finishes what it was given.
pub struct Keeper {
    jobs: Option<mpsc::Sender<Job>>,
    given: u64,
    /// The last whole copy given, and the lines given after it.
    copy: u64,
    lines: u64,
    written: Arc<Mutex<Written>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Keeper {
    pub fn new(mut store: Store) -> Result<Self, Trouble> {
        let lines = store.lines();
        let written = Arc::new(Mutex::new(Written {
            needs_copy: store.needs_copy(),
            ..Default::default()
        }));
        let (jobs, todo) = mpsc::channel::<Job>();
        let said = written.clone();
        let thread = std::thread::Builder::new()
            .name("living world".to_string())
            .spawn(move || {
                let mut next = None;
                while let Some(job) = next.take().or_else(|| todo.recv().ok()) {
                    let (ticket, result) = match job {
                        Job::Append(mut ticket, mut lines) => {
                            // What came in meanwhile goes in the same write.
                            while let Ok(job) = todo.try_recv() {
                                match job {
                                    Job::Append(later, more) => {
                                        ticket = later;
                                        lines.extend(more);
                                    }
                                    keep => {
                                        next = Some(keep);
                                        break;
                                    }
                                }
                            }
                            (ticket, store.append(lines))
                        }
                        Job::Keep(ticket, lines, saved) => (ticket, store.keep_copy(lines, &saved)),
                    };
                    let mut said = said.lock().unwrap_or_else(|e| e.into_inner());
                    said.tried = ticket;
                    said.needs_copy = store.needs_copy();
                    match result {
                        Ok(()) => {
                            said.ticket = ticket;
                            said.trouble = None;
                        }
                        // Why no copy could be kept says more than that
                        // there is none.
                        Err(_) if said.needs_copy && said.trouble.is_some() => {}
                        Err(trouble) => said.trouble = Some(trouble),
                    }
                }
            })
            .map_err(|e| Trouble::Disk(e.to_string()))?;
        Ok(Self {
            jobs: Some(jobs),
            given: 0,
            copy: 0,
            lines,
            written,
            thread: Some(thread),
        })
    }

    fn give(&mut self, job: impl FnOnce(u64) -> Job) -> u64 {
        self.given += 1;
        if let Some(jobs) = &self.jobs {
            let _ = jobs.send(job(self.given));
        }
        self.given
    }

    /// Answers a ticket: once [`Keeper::written`] reaches it, it is safe.
    pub fn append(&mut self, lines: Vec<Logged>) -> u64 {
        self.lines += lines.len() as u64;
        self.give(|ticket| Job::Append(ticket, lines))
    }

    pub fn keep(&mut self, lines: Vec<Logged>, saved: Saved) -> u64 {
        self.enqueue_copy(Some(lines), saved)
    }

    /// Start a new journal without claiming the last one can recover this copy.
    pub fn keep_independent(&mut self, saved: Saved) -> u64 {
        self.enqueue_copy(None, saved)
    }

    fn enqueue_copy(&mut self, lines: Option<Vec<Logged>>, saved: Saved) -> u64 {
        self.lines = 0;
        self.copy = self.give(|ticket| Job::Keep(ticket, lines, Box::new(saved)));
        self.copy
    }

    fn look<T>(&self, read: impl FnOnce(&Written) -> T) -> T {
        read(&self.written.lock().unwrap_or_else(|e| e.into_inner()))
    }

    pub fn written(&self) -> u64 {
        self.look(|w| w.ticket)
    }

    pub fn given(&self) -> u64 {
        self.given
    }

    /// Lines given since the last whole copy, written yet or not.
    pub fn lines(&self) -> u64 {
        self.lines
    }

    /// It still has something to do.
    pub fn busy(&self) -> bool {
        self.look(|w| w.tried) < self.given
    }

    /// A whole copy is on its way to the disk.
    pub fn copying(&self) -> bool {
        self.look(|w| w.tried) < self.copy
    }

    /// Only a whole copy will do, and none is on its way.
    pub fn needs_copy(&self) -> bool {
        self.look(|w| w.needs_copy && w.tried >= self.copy)
    }

    /// What is keeping it from writing, until a write works again.
    pub fn trouble(&self) -> Option<Trouble> {
        self.look(|w| w.trouble.clone())
    }

    /// Waits for everything given so far.
    pub fn finish(mut self) -> Result<(), Trouble> {
        self.close();
        match self.trouble() {
            Some(trouble) => Err(trouble),
            None => Ok(()),
        }
    }

    fn close(&mut self) {
        self.jobs = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for Keeper {
    fn drop(&mut self) {
        self.close();
    }
}

impl std::fmt::Debug for Keeper {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Keeper")
            .field("given", &self.given)
            .finish()
    }
}

/// The folder that holds a save's living world.
pub fn dir_for(slot_path: &Path) -> PathBuf {
    slot_path.with_extension("living")
}
