//! A single replace commits the selection, full independent copies and retry receipt.

use super::{Book, Phase, Result, Snapshot};
use serde::{Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

pub(super) const LIMIT: u64 = 8 * 1024 * 1024;
// Departure can add 425 bytes. Landing, re-ACK and spend can add another 315.
pub(super) const TRIP: u64 = 512;
pub(super) const STEP: u64 = 128;
const INVALID: &str = "Invalid checkpoint file: restore a verified copy";
const STALE: &str = "Checkpoint file changed: close and reopen the family";

pub(super) struct Store {
    path: PathBuf,
    family: String,
    lock: File,
}

impl Drop for Store {
    fn drop(&mut self) {
        // A concurrent fork can briefly retain this open file description until exec.
        let _ = self.lock.unlock();
    }
}

pub(super) fn permitted(current: &dyn Fn() -> bool) -> Result<()> {
    if current() {
        Ok(())
    } else {
        Err("Checkpoint permission changed: reopen the current room".into())
    }
}

fn io(error: impl std::fmt::Display) -> String {
    format!("Checkpoint storage error ({error}): check the profile and free space")
}

pub(super) fn copy<T: Serialize + DeserializeOwned>(value: &T) -> Result<T> {
    serde_json::from_slice(&serde_json::to_vec(value).map_err(io)?).map_err(io)
}

pub(super) fn encode<S: Snapshot>(book: &Book<S>) -> Result<Vec<u8>> {
    let mut bytes = vec![0; 32];
    serde_json::to_writer(&mut bytes, book).map_err(io)?;
    if bytes.len() as u64 > LIMIT {
        return Err(
            "Checkpoint family exceeds 8 MiB: keep the current save and start a smaller family"
                .into(),
        );
    }
    let hash = Sha256::digest(&bytes[32..]);
    bytes[..32].copy_from_slice(&hash);
    Ok(bytes)
}

fn decode<S: Snapshot>(bytes: &[u8]) -> Result<Book<S>> {
    let (hash, json) = bytes.split_at_checked(32).ok_or(INVALID)?;
    if Sha256::digest(json)[..] != *hash {
        return Err(INVALID.into());
    }
    let book: Book<S> = serde_json::from_slice(json).map_err(io)?;
    book.validate()?;
    // No dropped keys, defaulted fields or noncanonical provider values.
    if encode(&book)? != bytes {
        return Err(INVALID.into());
    }
    Ok(book)
}

fn regular(path: &Path) -> Result<File> {
    if !path.symlink_metadata().map_err(io)?.is_file() {
        return Err(INVALID.into());
    }
    File::open(path).map_err(io)
}

fn sync_directory(dir: &Path) -> Result<()> {
    #[cfg(unix)]
    File::open(dir).and_then(|f| f.sync_all()).map_err(io)?;
    #[cfg(not(unix))]
    let _ = dir;
    Ok(())
}

// Save one visit per pending head and the maximum growth of all remaining steps.
pub(super) fn reserve<S: Snapshot>(book: &Book<S>) -> Result<u64> {
    let mut reserve = book
        .branches
        .iter()
        .filter_map(|b| b.head())
        .map(|cut| u64::from(cut.state.pending_steps()))
        .filter(|steps| *steps > 0)
        .map(|steps| TRIP + STEP * steps)
        .sum::<u64>();
    if book.custody.phase() != Phase::Transit {
        reserve += 2 * TRIP;
    } else {
        // A settled depot can use the destination's own visit. Recount every cancelled trip.
        let to = book.custody.destination().ok_or(INVALID)?;
        if book.live(book.selected)?.state.pending_steps() != 0
            || book.live(to.branch)?.state.pending_steps() == 0
        {
            reserve += TRIP;
        }
    }
    Ok(reserve.max(TRIP))
}

fn admit<S: Snapshot>(old: Option<&Book<S>>, book: &Book<S>, bytes: u64) -> Result<()> {
    // The hard codec limit applies even to recovery of a trip admitted by an older writer.
    if bytes + reserve(book)? <= LIMIT {
        return Ok(());
    }
    if let Some(old) = old {
        if old.custody.bound()
            && (!old.custody.controlled() || book.custody.resolves_at(book.ticket.revision))
        {
            return Ok(());
        }
        if !book.custody.bound() && old.branches == book.branches {
            return Ok(());
        }
        if old.selected == book.selected && old.custody == book.custody {
            let before = old.live(old.selected)?;
            let after = book.live(book.selected)?;
            let steps = before
                .state
                .pending_steps()
                .saturating_sub(after.state.pending_steps());
            if steps > 0 {
                let size = |head| serde_json::to_vec(head).map(|v| v.len() as u64).map_err(io);
                if size(after)? <= size(before)? + STEP * u64::from(steps) {
                    return Ok(());
                }
                return Err("Delivery exceeds its reserve: restore the matching provider".into());
            }
        }
    }
    if book.custody.phase() == Phase::Transit {
        let next = if book.live(book.selected)?.state.pending_steps() > 0 {
            "finish deliveries here and try again"
        } else {
            "keep the courier here or start a new family"
        };
        return Err(format!("Not enough space for another trip: {next}"));
    }
    Err("Checkpoint reserve reached: finish pending deliveries or start a new family".into())
}

impl Store {
    pub(super) fn create<S: Snapshot>(
        dir: &Path,
        book: &Book<S>,
        current: &dyn Fn() -> bool,
    ) -> Result<Self> {
        book.validate()?;
        let parent = dir
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        fs::create_dir_all(parent).map_err(io)?;
        fs::create_dir(dir)
            .map_err(|e| format!("Cannot create family ({e}): reopen it or use a new directory"))?;
        let mut lock = File::create_new(dir.join("family")).map_err(io)?;
        lock.write_all(book.ticket.family.as_bytes()).map_err(io)?;
        lock.sync_all().map_err(io)?;
        let store = Self::open(dir)?;
        store.write(book, None, current)?;
        sync_directory(parent)?;
        Ok(store)
    }

    pub(super) fn open(dir: &Path) -> Result<Self> {
        if !dir.symlink_metadata().map_err(io)?.is_dir() {
            return Err(INVALID.into());
        }
        let path = dir.join("family");
        let lock = regular(&path)?;
        lock.try_lock()
            .map_err(|e| format!("Checkpoint family busy ({e}): close the other player"))?;
        let mut family = String::new();
        (&lock).take(37).read_to_string(&mut family).map_err(io)?;
        if family.len() != 36 {
            return Err(INVALID.into());
        }
        Ok(Self {
            path: dir.join("heads"),
            family,
            lock,
        })
    }

    fn check_lock(&self) -> Result<()> {
        let dir = self.path.parent().unwrap();
        if !dir.symlink_metadata().map_err(io)?.is_dir() {
            return Err(STALE.into());
        }
        let lock = regular(&dir.join("family"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let held = self.lock.metadata().map_err(io)?;
            let current = lock.metadata().map_err(io)?;
            if held.dev() != current.dev() || held.ino() != current.ino() {
                return Err(STALE.into());
            }
        }
        let mut family = String::new();
        lock.take(37).read_to_string(&mut family).map_err(io)?;
        if family != self.family {
            return Err(STALE.into());
        }
        Ok(())
    }

    fn bytes(&self) -> Result<Vec<u8>> {
        self.check_lock()?;
        let mut bytes = Vec::new();
        regular(&self.path)?
            .take(LIMIT + 1)
            .read_to_end(&mut bytes)
            .map_err(io)?;
        if bytes.len() as u64 > LIMIT {
            return Err(INVALID.into());
        }
        Ok(bytes)
    }

    pub(super) fn read<S: Snapshot>(&self) -> Result<Book<S>> {
        let book = decode(&self.bytes()?)?;
        if book.ticket.family != self.family {
            return Err(INVALID.into());
        }
        Ok(book)
    }

    pub(super) fn current<S: Snapshot>(&self, expected: &Book<S>) -> Result<Book<S>> {
        let bytes = self.bytes()?;
        let book = decode(&bytes)?;
        if encode(expected)? != bytes || expected.ticket.family != self.family {
            return Err(STALE.into());
        }
        Ok(book)
    }

    pub(super) fn publish<S: Snapshot>(
        &self,
        old: &Book<S>,
        book: &Book<S>,
        current: &dyn Fn() -> bool,
    ) -> Result<()> {
        self.write(book, Some(old), current)
    }

    fn write<S: Snapshot>(
        &self,
        book: &Book<S>,
        old: Option<&Book<S>>,
        current: &dyn Fn() -> bool,
    ) -> Result<()> {
        book.validate()?;
        let bytes = encode(book)?;
        admit(old, book, bytes.len() as u64)?;
        let checked = decode::<S>(&bytes)?;
        if checked != *book {
            return Err("Lossy checkpoint codec: use an exact snapshot representation".into());
        }
        let dir = self.path.parent().unwrap();
        let mut temp = tempfile::NamedTempFile::new_in(dir).map_err(io)?;
        let (a, b) = bytes.split_at(bytes.len() / 2);
        temp.write_all(a).map_err(io)?;
        #[cfg(test)]
        boundary("partial")?;
        temp.write_all(b).map_err(io)?;
        temp.as_file().sync_all().map_err(io)?;
        #[cfg(test)]
        boundary("synced")?;
        if let Some(old) = old {
            if self.bytes()? != encode(old)? {
                return Err(STALE.into());
            }
            permitted(current)?;
            temp.persist(&self.path).map_err(io)?;
        } else {
            self.check_lock()?;
            permitted(current)?;
            temp.persist_noclobber(&self.path).map_err(io)?;
        }
        #[cfg(test)]
        boundary("published")?;
        sync_directory(dir)
            .map_err(|e| format!("Checkpoint outcome uncertain ({e}): reopen before continuing"))?;
        #[cfg(test)]
        boundary("durable")?;
        Ok(())
    }
}

#[cfg(test)]
thread_local! {
    pub(super) static FAULT: std::cell::Cell<&'static str> = const { std::cell::Cell::new("") };
}

#[cfg(test)]
fn boundary(phase: &str) -> Result<()> {
    if FAULT.get() == phase {
        std::process::exit(73);
    }
    if phase == "published" && FAULT.get() == "late" {
        return Err(io("lost reply after publication"));
    }
    if phase == "synced" && FAULT.get() == "fail" {
        return Err(io("simulated publication failure"));
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn a_lingering_descriptor_does_not_keep_the_writer_lease() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("family"), uuid::Uuid::new_v4().to_string()).unwrap();
    let first = Store::open(tmp.path()).unwrap();
    let inherited = first.lock.try_clone().unwrap();
    assert!(Store::open(tmp.path()).is_err());
    drop(first);
    let next = Store::open(tmp.path()).unwrap();
    drop(inherited);
    assert!(Store::open(tmp.path()).is_err());
    drop(next);
}
