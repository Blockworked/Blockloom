//! Where baked corridors are kept: three files per bake, named by its key,
//! inside the project. The shelf is a cache. A missing or damaged file is
//! baked again from the source in the receipt and has to come out the same.

use super::{Baked, Corridor};
use crate::physics::cook::{CookStats, Cooked, content_key, load::load_mesh};
use blockloom_corridor::compile::TroubleKind;
use blockloom_corridor::{
    COMPILER_VERSION, Inputs, METRIC_VERSION, Source, Track, Trouble, compile, glb,
};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, Weak};

pub const SHELF: &str = ".blockloom/cooked/corridors";

/// Who is asking for a baked file.
pub use crate::physics::cook::Source as From;

/// Which of a bake's files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Piece {
    /// What is drawn, a `.glb`.
    Picture,
    /// What is collided with, as cooked triangles.
    Solid,
    /// What distances are measured on.
    Track,
}

impl Piece {
    const ALL: [Self; 3] = [Self::Picture, Self::Solid, Self::Track];

    fn extension(self) -> &'static str {
        match self {
            Self::Picture => "glb",
            Self::Solid => "cook",
            Self::Track => "track",
        }
    }

    fn sum(self, baked: &Baked) -> &str {
        match self {
            Self::Picture => &baked.picture,
            Self::Solid => &baked.solid,
            Self::Track => &baked.track,
        }
    }
}

/// A key as [`content_key`] writes it. Keys become file names, and a document
/// can come from anyone.
fn is_key(key: &str) -> bool {
    key.len() == 32 && key.bytes().all(|b| b.is_ascii_hexdigit())
}

/// A bake's file, from the project's folder.
pub fn path(baked: &Baked, piece: Piece) -> Option<String> {
    let there = is_key(&baked.key) && !piece.sum(baked).is_empty();
    there.then(|| format!("{SHELF}/{}.{}", baked.key, piece.extension()))
}

fn sum(bytes: &[u8]) -> String {
    content_key(&[bytes])
}

/// Reads the files a source names.
pub fn inputs(dir: &Path, source: &Source) -> Result<Inputs, Trouble> {
    let (images, models) = source.files();
    let read = |path: &str, kind: TroubleKind| {
        let full = crate::assets::resolve(dir, path).ok_or_else(|| {
            Trouble::new(
                kind,
                format!("\"{path}\" isn't a file in this project: pick one from its assets"),
            )
        })?;
        crate::vfs::read(&full).map_err(|_| {
            Trouble::new(
                kind,
                format!("\"{path}\" can't be read: put it back or pick another"),
            )
        })
    };
    let mut out = Inputs::default();
    for path in images {
        out.images
            .insert(path.to_owned(), read(path, TroubleKind::Profile)?);
    }
    for path in models {
        let glb = read(path, TroubleKind::Attachment)?;
        let raw = load_mesh(path, &glb, &|_| None).map_err(|why| {
            Trouble::new(
                TroubleKind::Attachment,
                format!("\"{path}\" has no usable shape: {why}"),
            )
        })?;
        out.models.insert(
            path.to_owned(),
            blockloom_corridor::compile::Model {
                glb,
                positions: raw.positions,
                indices: raw.indices,
            },
        );
    }
    Ok(out)
}

/// Names a bake by everything that goes into it.
pub fn key(source: &Source, inputs: &Inputs) -> String {
    let text = serde_json::to_vec(source).unwrap_or_default();
    let versions = [COMPILER_VERSION, METRIC_VERSION].map(u32::to_le_bytes);
    let mut parts: Vec<&[u8]> = vec![b"corridor", &versions[0], &versions[1], &text];
    for (path, bytes) in &inputs.images {
        parts.extend([path.as_bytes(), bytes]);
    }
    for (path, model) in &inputs.models {
        parts.extend([path.as_bytes(), &model.glb]);
    }
    content_key(&parts)
}

/// The three files and their receipt, on no shelf yet.
fn make(source: &Source, inputs: &Inputs, key: String) -> Result<(Baked, [Vec<u8>; 3]), Trouble> {
    let bake = compile(source, inputs)?;
    let picture = glb::write(&bake, &source.profile, inputs, &key)?;
    let triangles = bake.solid.indices.len() / 3;
    let stats = CookStats {
        input_vertices: bake.solid.positions.len(),
        input_triangles: triangles,
        vertices: bake.solid.positions.len(),
        triangles,
        bytes: bake.solid.positions.len() * 12 + bake.solid.indices.len() * 4,
        ..Default::default()
    };
    let solid = if triangles == 0 {
        Vec::new()
    } else {
        Cooked::Triangles {
            vertices: bake.solid.positions,
            indices: bake.solid.indices,
            stats,
        }
        .to_bytes()
    };
    let track = bake.track.to_bytes();
    let baked = Baked {
        key,
        source_key: String::new(),
        picture: sum(&picture),
        solid: if solid.is_empty() {
            String::new()
        } else {
            sum(&solid)
        },
        track: sum(&track),
        stats: bake.stats,
        source: None,
    };
    Ok((baked, [picture, solid, track]))
}

fn put(dir: &Path, baked: &Baked, files: &[Vec<u8>; 3]) -> Result<(), String> {
    for (piece, bytes) in Piece::ALL.into_iter().zip(files) {
        if let Some(path) = path(baked, piece) {
            crate::files::replace_file(&dir.join(path), bytes)?;
        }
    }
    Ok(())
}

/// Bakes `source` and answers its receipt with what to put on the shelf, by
/// path in the project.
pub fn baked(source: &Source, inputs: &Inputs) -> Result<Made, Trouble> {
    let (baked, files) = make(source, inputs, key(source, inputs))?;
    let files = Piece::ALL
        .into_iter()
        .zip(files)
        .filter_map(|(piece, bytes)| Some((path(&baked, piece)?, bytes)))
        .collect();
    Ok((baked, files))
}

/// A bake's receipt and its files.
pub type Made = (Baked, Vec<(String, Vec<u8>)>);

/// Bakes `source` onto the shelf and answers its receipt.
pub fn bake(dir: &Path, source: &Source, inputs: &Inputs, key: String) -> Result<Baked, Trouble> {
    let (baked, files) = make(source, inputs, key)?;
    put(dir, &baked, &files).map_err(|why| {
        Trouble::new(
            TroubleKind::Budget,
            format!("The bake couldn't be saved: {why}"),
        )
    })?;
    Ok(baked)
}

/// A baked file's bytes, checked against the receipt. An editor bakes a
/// missing one again.
pub fn read(dir: &Path, corridor: &Corridor, piece: Piece, from: From) -> Result<Vec<u8>, String> {
    let baked = corridor
        .baked
        .as_ref()
        .ok_or("It has never been baked: fix what stops it and bake it")?;
    let path = path(baked, piece).ok_or("Its bake has no such part: bake it again")?;
    let full = dir.join(&path);
    let found = crate::vfs::read(&full);
    if let Ok(bytes) = &found
        && sum(bytes) == piece.sum(baked)
    {
        return found.map_err(|e| e.to_string());
    }
    if from == From::Shipped {
        return Err(match found {
            Ok(_) => "The build's copy of it is damaged: build the game again".into(),
            Err(_) => "The build doesn't carry it: build the game again".into(),
        });
    }
    let source = corridor.accepted().expect("a baked corridor has a source");
    let inputs = inputs(dir, source).map_err(|t| t.message)?;
    if key(source, &inputs) != baked.key {
        return Err("Its files changed since it was baked: bake it again".into());
    }
    let (again, files) = make(source, &inputs, baked.key.clone()).map_err(|t| t.message)?;
    if (&again.picture, &again.solid, &again.track) != (&baked.picture, &baked.solid, &baked.track)
    {
        return Err("Baking it again gave another shape: bake it by hand".into());
    }
    put(dir, baked, &files)?;
    let [picture, solid, track] = files;
    Ok(match piece {
        Piece::Picture => picture,
        Piece::Solid => solid,
        Piece::Track => track,
    })
}

type Held<T> = OnceLock<Mutex<HashMap<String, Weak<T>>>>;

/// One copy of each bake in memory, for as long as someone uses it.
fn hold<T>(
    held: &Held<T>,
    name: String,
    open: impl FnOnce() -> Result<T, String>,
) -> Result<Arc<T>, String> {
    let held = held.get_or_init(Default::default);
    if let Some(there) = held.lock().unwrap().get(&name).and_then(Weak::upgrade) {
        return Ok(there);
    }
    let made = Arc::new(open()?);
    let mut held = held.lock().unwrap();
    held.retain(|_, one| one.strong_count() > 0);
    held.insert(name, Arc::downgrade(&made));
    Ok(made)
}

/// What a corridor collides as.
pub fn solid(dir: &Path, corridor: &Corridor, from: From) -> Result<Arc<Cooked>, String> {
    static HELD: Held<Cooked> = OnceLock::new();
    let sum = corridor.baked.as_ref().map_or("", |b| b.solid.as_str());
    if corridor.baked.is_some() && sum.is_empty() {
        return Err("Nothing in its profile is solid: turn Solid on for a strip".into());
    }
    hold(&HELD, sum.to_owned(), || {
        Cooked::from_bytes(&read(dir, corridor, Piece::Solid, from)?)
    })
}

/// What a corridor's distances are measured on.
pub fn track(dir: &Path, corridor: &Corridor, from: From) -> Result<Arc<Track>, String> {
    static HELD: Held<Track> = OnceLock::new();
    let sum = corridor.baked.as_ref().map_or("", |b| b.track.as_str());
    hold(&HELD, sum.to_owned(), || {
        Track::from_bytes(&read(dir, corridor, Piece::Track, from)?)
    })
}

/// Makes sure a corridor's picture is on the shelf, and answers its path
/// from the project's folder.
pub fn picture(dir: &Path, corridor: &Corridor, from: From) -> Result<String, String> {
    read(dir, corridor, Piece::Picture, from)?;
    let baked = corridor.baked.as_ref().expect("just read from it");
    Ok(path(baked, Piece::Picture).expect("just read"))
}

/// Everything a build has to carry for `corridor`, on the shelf.
pub fn files(dir: &Path, corridor: &Corridor) -> Result<Vec<String>, String> {
    let Some(baked) = &corridor.baked else {
        return Err("it has never been baked: fix what stops it and bake it".into());
    };
    let mut out = Vec::new();
    for piece in Piece::ALL {
        if let Some(path) = path(baked, piece) {
            read(dir, corridor, piece, From::Cook)?;
            out.push(path);
        }
    }
    Ok(out)
}

/// Clears bakes that none of `used` names. Undo can still get one back: it
/// is baked again from its receipt.
pub fn tidy<'a>(dir: &Path, used: impl IntoIterator<Item = &'a Corridor>) -> usize {
    let used: BTreeSet<&str> = used
        .into_iter()
        .filter_map(|c| c.baked.as_ref())
        .map(|b| b.key.as_str())
        .collect();
    let Ok(there) = std::fs::read_dir(dir.join(SHELF)) else {
        return 0;
    };
    let spare = |path: &PathBuf| {
        path.file_stem()
            .and_then(|s| s.to_str())
            .is_some_and(|key| is_key(key) && !used.contains(key))
    };
    there
        .flatten()
        .map(|entry| entry.path())
        .filter(spare)
        .filter(|path| std::fs::remove_file(path).is_ok())
        .count()
}
