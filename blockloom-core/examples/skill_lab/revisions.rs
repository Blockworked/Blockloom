//! Append-only generations. The active pointer changes only after validation.
use crate::{Result, graph, model::*, runner};
use blockloom_core::{
    files::write_atomic,
    pack::{GamePack, prepare_for_export},
    project::{read_project_dir, save_project},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Head {
    pub number: u32,
    pub active: u32,
    pub digest: String,
}

pub fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub fn file_hash(path: &Path) -> Result<String> {
    use std::io::Read;
    let mut file = fs::File::open(path)?;
    let mut sha = Sha256::new();
    let mut chunk = [0; 65536];
    loop {
        let n = file.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        sha.update(&chunk[..n]);
    }
    Ok(format!("{:x}", sha.finalize()))
}

fn tree(path: &Path) -> Result<String> {
    let mut parts = vec![];
    let mut paths = fs::read_dir(path)?.collect::<std::io::Result<Vec<_>>>()?;
    paths.sort_by_key(|e| e.file_name());
    for entry in paths {
        let t = entry.file_type()?;
        let digest = if t.is_dir() {
            tree(&entry.path())?
        } else if t.is_file() {
            file_hash(&entry.path())?
        } else {
            return Err("Unexpected link: use an intact generation".into());
        };
        parts.push((
            entry
                .file_name()
                .into_string()
                .map_err(|_| "Invalid filename: use UTF-8")?,
            digest,
        ))
    }
    Ok(hash(&serde_json::to_vec(&parts)?))
}

fn generation(root: &Path, i: u32) -> PathBuf {
    root.join(format!("v{i}"))
}
pub fn current(root: &Path) -> Result<Option<Head>> {
    let file = root.join("active.json");
    if !file.try_exists()? {
        return Ok(None);
    }
    let head: Head = serde_json::from_slice(&fs::read(file)?)?;
    if tree(&generation(root, head.active))? != head.digest {
        return Err("Accepted files changed: preserve edits and start a new review folder".into());
    }
    Ok(Some(head))
}

fn next(root: &Path, base: &Option<Head>) -> Result<u32> {
    if &current(root)? != base {
        return Err("Active generation changed: review again".into());
    }
    base.as_ref()
        .map_or(0, |b| b.number)
        .checked_add(1)
        .ok_or_else(|| "Revision limit: start a new review folder".into())
}
fn publish(root: &Path, h: &Head) -> Result<()> {
    write_atomic(&root.join("active.json"), serde_json::to_vec_pretty(h)?)?;
    println!(
        "Active project {}  Game pack {}",
        generation(root, h.active).join("project").display(),
        generation(root, h.active).join("game.pack").display()
    );
    Ok(())
}
pub fn lock(root: &Path) -> Result<fs::File> {
    let f = fs::File::open(root.join("workshop.json"))?;
    f.try_lock()?;
    Ok(f)
}
pub fn rollback(root: &Path, base: &Option<Head>, index: u32) -> Result<()> {
    let _lock = lock(root)?;
    let number = next(root, base)?;
    let saved: Head =
        serde_json::from_slice(&fs::read(root.join(format!("receipt-{index}.json")))?)?;
    if saved.number != index
        || index >= number
        || tree(&generation(root, saved.active))? != saved.digest
    {
        return Err("Invalid historical revision: select an intact receipt".into());
    }
    record(root, Head { number, ..saved })
}
fn record(root: &Path, h: Head) -> Result<()> {
    let path = root.join(format!("receipt-{}.json", h.number));
    if path.try_exists()? {
        return Err("Revision exists: recover the interrupted review in a fresh folder".into());
    }
    write_atomic(&path, serde_json::to_vec_pretty(&h)?)?;
    publish(root, &h)
}

pub fn accept(
    root: &Path,
    base: &Option<Head>,
    player: &Path,
    w: &Workshop,
    p: Policy,
    evidence: &[u8],
) -> Result<()> {
    let _lock = lock(root)?;
    let number = next(root, base)?;
    let stage = tempfile::tempdir_in(root)?;
    let path = stage.path();
    let project = path.join("project");
    let game = path.join("game.pack");
    let c = Case {
        family: w.play.clone(),
        signal: w.signal,
        fault: Fault::Clear,
    };
    let doc = graph::build(w, &c, p);
    save_project(&doc, &project)?;
    let cold = read_project_dir(&project)?;
    GamePack::new(prepare_for_export(&cold, true)).write(&game)?;
    let packed = GamePack::read(&game)?;
    if !packed.plugins.is_empty() || packed.project.actors.len() != doc.actors.len() {
        return Err("Unexpected export: inspect the pack".into());
    }
    let mut parity = vec![];
    for signal in 0..=4 {
        let case = Case {
            signal,
            ..c.clone()
        };
        let expected = runner::episode(player, w, &case, p)?;
        let source = graph::build(w, &case, p);
        for saved in [&cold, &packed.project] {
            let mut copy = saved.clone();
            for g in &mut copy.globals {
                if matches!(g.name.as_str(), "mark" | "phase" | "recipient") {
                    g.value = source
                        .globals
                        .iter()
                        .find(|v| v.name == g.name)
                        .unwrap()
                        .value
                        .clone();
                }
            }
            if runner::run(player, &copy)? != expected {
                return Err(format!("Signal {signal} changed: inspect the exported policy").into());
            }
        }
        parity.push(expected);
    }
    write_atomic(&path.join("review.json"), evidence)?;
    write_atomic(
        &path.join("parity.json"),
        serde_json::to_vec_pretty(&(w, p, parity))?,
    )?;
    let digest = tree(path)?;
    let dest = generation(root, number);
    if next(root, base)? != number || &read(root)? != w || dest.try_exists()? {
        return Err("Stale review: reload the workshop and inspect the active files".into());
    }
    fs::rename(path, &dest)?;
    record(
        root,
        Head {
            number,
            active: number,
            digest,
        },
    )
}

pub fn read(root: &Path) -> Result<Workshop> {
    let w: Workshop = serde_json::from_slice(&fs::read(root.join("workshop.json"))?)?;
    w.validate()?;
    Ok(w)
}
