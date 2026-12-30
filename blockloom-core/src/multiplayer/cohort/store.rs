//! One writer, one bounded replay file. An incomplete record stops recovery.
use super::*;
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::{Path, PathBuf},
};

const MAX_FILE: u64 = 1024 * 1024;
const MAX_RECORD: usize = 4000;
const BAD: &str = "Incomplete match save: restore the intact session directory";
const FILE: &str = "match.tape";
const HEAD: &str = "match.head";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Header {
    base: Checkpoint,
    anchor: Hash,
    term: u64,
    binding: Hash,
}

impl Header {
    fn new(base: Checkpoint, term: u64) -> Self {
        let anchor = base.anchor();
        Self {
            base,
            anchor,
            term,
            binding: hash(b"host", &[&anchor, &term.to_le_bytes()]),
        }
    }
}

pub fn executable() -> Result<Hash, String> {
    let mut file = File::open("/proc/self/exe").map_err(|e| e.to_string())?;
    let mut h = Sha256::new();
    let mut buf = [0; 65536];
    loop {
        let n = file.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            return Ok(h.finalize().into());
        }
        h.update(&buf[..n]);
    }
}

fn read(dir: &Path, arena: Arena, manifest: Hash) -> Result<Authority, String> {
    let mut bytes = Vec::new();
    File::open(dir.join(FILE))
        .and_then(|file| file.take(MAX_FILE + 1).read_to_end(&mut bytes))
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_FILE
        || bytes.pop() != Some(b'\n')
        || bytes
            .split(|&b| b == b'\n')
            .any(|line| line.len() > MAX_RECORD)
    {
        return Err(BAD.into());
    }
    let mut head = Vec::new();
    File::open(dir.join(HEAD))
        .and_then(|file| file.take(33).read_to_end(&mut head))
        .map_err(|_| BAD)?;
    let mut lines = bytes.split(|&b| b == b'\n');
    let header: Header = serde_json::from_slice(lines.next().unwrap()).map_err(|_| BAD)?;
    if Header::new(header.base, header.term).binding != header.binding {
        return Err(BAD.into());
    }
    let tail = lines
        .take(2 * WINDOW + 1)
        .map(serde_json::from_slice)
        .collect::<Result<Vec<Receipt>, _>>()
        .map_err(|_| BAD)?;
    let mut host = Authority::restore(arena, manifest, header.base, header.anchor, tail)?;
    if host.sealed().lease.term > header.term || host.sealed().anchor().as_slice() != head {
        return Err(BAD.into());
    }
    host.lease = Lease {
        term: header.term,
        generation: 0,
    }
    .next_host()?;
    Ok(host)
}

fn line(value: &impl Serialize) -> Result<Vec<u8>, String> {
    let mut bytes = serde_json::to_vec(value).map_err(|e| e.to_string())?;
    if bytes.len() > MAX_RECORD {
        return Err("Match record exceeds its budget: stop and check the arena schema".into());
    }
    bytes.push(b'\n');
    Ok(bytes)
}

pub struct MatchStore {
    _owner: File,
    host: Authority,
    path: PathBuf,
    count: usize,
    faulted: bool,
}

impl MatchStore {
    pub fn open(dir: &Path, arena: Arena, manifest: Hash) -> Result<Self, String> {
        let new = match fs::DirBuilder::new().mode(0o700).create(dir) {
            Ok(()) => true,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => false,
            Err(e) => return Err(e.to_string()),
        };
        let meta = dir.symlink_metadata().map_err(|e| e.to_string())?;
        if !meta.is_dir() || meta.permissions().mode() & 0o077 != 0 {
            return Err("Session directory is shared: use a new private directory".into());
        }
        let owner = File::open(dir).map_err(|e| e.to_string())?;
        owner
            .try_lock()
            .map_err(|_| "Match already running: close the other host")?;
        let path = dir.join(FILE);
        let host = if new {
            let cp = Checkpoint::new(&arena, manifest, *uuid::Uuid::new_v4().as_bytes())?;
            Authority::restore(arena, manifest, cp, cp.anchor(), [])?
        } else {
            read(dir, arena, manifest)?
        };
        let mut store = Self {
            _owner: owner,
            host,
            path,
            count: 0,
            faulted: false,
        };
        store.compact()?;
        if new {
            crate::files::write_atomic(&dir.join(HEAD), store.host.sealed().anchor())?;
        }
        Ok(store)
    }

    fn compact(&mut self) -> Result<(), String> {
        let (base, tail) = self.host.history();
        let mut bytes = line(&Header::new(base, self.host.lease().term))?;
        for r in tail {
            bytes.extend(line(r)?);
        }
        crate::files::write_atomic(&self.path, bytes)?;
        self.count = tail.len();
        Ok(())
    }

    pub fn host(&self) -> &Authority {
        &self.host
    }
    pub fn submit(&mut self, seat: usize, c: Command) -> Admission {
        self.host.submit(seat, c)
    }
    pub fn fence(&mut self) -> Result<(), String> {
        self.host.fence()
    }

    pub fn seal(&mut self) -> Result<&Receipt, String> {
        if self.faulted {
            return Err(BAD.into());
        }
        self.faulted = true;
        if self.count == 2 * WINDOW {
            self.compact()?;
        }
        let row = self.host.seal(|row| {
            let bytes = line(row)?;
            let mut file = OpenOptions::new()
                .append(true)
                .open(&self.path)
                .map_err(|e| e.to_string())?;
            file.write_all(&bytes)
                .and_then(|_| file.sync_data())
                .map_err(|e| format!("Match write failed ({e}): check storage before reopening"))?;
            // A complete trailing row can be lost just as easily as a partial write.
            crate::files::write_atomic(&self.path.with_file_name(HEAD), row.anchor())
        })?;
        self.count += 1;
        self.faulted = false;
        Ok(row)
    }
}

/// Read-only continuation check. Stop the host for a stable cut.
pub fn verify(dir: &Path, arena: Arena, manifest: Hash) -> Result<Checkpoint, String> {
    Ok(read(dir, arena, manifest)?.sealed())
}
