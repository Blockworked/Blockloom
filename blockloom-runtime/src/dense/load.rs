//! Reads detail packs away from the frame: opens one and checks its head,
//! reads a page, checks it and lays it out the way a mesh wants it.

use bevy::asset::RenderAssetUsages;
use bevy::mesh::{Indices, Mesh, PrimitiveTopology};
use blockloom_geometry::budget::Read;
use blockloom_geometry::mesh::{Arrays, Cluster};
use blockloom_geometry::pack::{self, Head};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// A pack that is open. It is read through the same file for as long as
/// anything uses it, whatever is put in its place meanwhile.
pub struct Pack {
    pub head: Arc<Head>,
    /// How many times over the coarse side of each group was simplified.
    pub levels: Vec<u8>,
    bytes: Bytes,
}

enum Bytes {
    #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
    File(Mutex<std::fs::File>),
    /// Where there is no disk, the game's files are in memory already.
    #[cfg_attr(
        not(any(target_arch = "wasm32", target_os = "android")),
        allow(dead_code)
    )]
    Held(Vec<u8>),
}

impl Pack {
    pub fn open(path: &Path) -> Result<Self, String> {
        let bytes = Bytes::open(path)?;
        let all = bytes.len()?;
        let start = bytes.at(0, pack::START as u64, all)?;
        let end = pack::read_start(&start)?;
        let head = pack::read_head(&bytes.at(0, end, all)?, all)?;
        // Groups are listed finest first.
        let mut levels = vec![1u8; head.graph.groups.len()];
        for g in 0..levels.len() {
            let (from, to) = head.graph.groups[g].fine;
            let under = (head.graph.clusters[from as usize..to as usize].iter())
                .filter_map(|row| levels.get(row.maker as usize))
                .max();
            levels[g] = under.map_or(1, |level| level.saturating_add(1));
        }
        Ok(Self {
            head: Arc::new(head),
            levels,
            bytes,
        })
    }

    /// Bytes of the file that are in memory for as long as it is open.
    pub fn whole(&self) -> u64 {
        match &self.bytes {
            Bytes::Held(bytes) => bytes.len() as u64,
            #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
            Bytes::File(_) => 0,
        }
    }

    /// Nought for the finest.
    pub fn level(&self, cluster: u32) -> u32 {
        let maker = self.head.graph.clusters[cluster as usize].maker;
        (self.levels.get(maker as usize)).map_or(0, |level| u32::from(*level))
    }

    /// Reads and checks a page.
    pub fn clusters(&self, page: u32) -> Result<Vec<Cluster>, String> {
        let row = (self.head.pages.get(page as usize)).ok_or("there is no such page")?;
        let bytes = self.bytes.at(row.at, row.stored as u64, u64::MAX)?;
        pack::read_page(&self.head, page, &bytes)
    }

    fn page(&self, page: u32) -> Result<Vec<Mesh>, String> {
        let clusters = self.clusters(page)?;
        let first = self.head.clusters_of(page).start as u32;
        let about = &self.head.about;
        Ok((self.head.pieces(page).iter())
            .map(|piece| {
                let parts: Vec<_> = (piece.clusters.iter())
                    .map(|cluster| &clusters[(cluster - first) as usize])
                    .collect();
                let has = about.materials[piece.material as usize].has;
                mesh_of(Arrays::of(&parts, has, &about.lattice))
            })
            .collect())
    }
}

impl Bytes {
    #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
    fn open(path: &Path) -> Result<Self, String> {
        let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(Self::File(Mutex::new(file)))
    }

    #[cfg(any(target_arch = "wasm32", target_os = "android"))]
    fn open(path: &Path) -> Result<Self, String> {
        blockloom_core::vfs::read(path)
            .map(Self::Held)
            .map_err(|e| format!("{}: {e}", path.display()))
    }

    fn len(&self) -> Result<u64, String> {
        match self {
            #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
            Self::File(file) => {
                let file = file.lock().unwrap();
                file.metadata().map(|m| m.len()).map_err(|e| e.to_string())
            }
            Self::Held(bytes) => Ok(bytes.len() as u64),
        }
    }

    fn at(&self, from: u64, count: u64, most: u64) -> Result<Vec<u8>, String> {
        if count > most {
            return Err("it is cut short".into());
        }
        match self {
            #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
            Self::File(file) => {
                use std::io::{Read, Seek, SeekFrom};
                let mut file = file.lock().unwrap();
                let mut out = vec![0; count as usize];
                file.seek(SeekFrom::Start(from))
                    .and_then(|_| file.read_exact(&mut out))
                    .map_err(|e| e.to_string())?;
                Ok(out)
            }
            Self::Held(bytes) => bytes
                .get(from as usize..(from + count) as usize)
                .map(<[u8]>::to_vec)
                .ok_or_else(|| "it is cut short".into()),
        }
    }
}

/// The same attributes, in the same form, as a model loaded whole.
pub fn mesh_of(arrays: Arrays) -> Mesh {
    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        // Once the card has it, the copy here goes.
        RenderAssetUsages::RENDER_WORLD,
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, arrays.positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, arrays.normals);
    if !arrays.tangents.is_empty() {
        mesh.insert_attribute(Mesh::ATTRIBUTE_TANGENT, arrays.tangents);
    }
    if !arrays.uvs.is_empty() {
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, arrays.uvs);
    }
    if !arrays.uvs1.is_empty() {
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_1, arrays.uvs1);
    }
    if !arrays.colors.is_empty() {
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, arrays.colors);
    }
    mesh.insert_indices(Indices::U16(arrays.indices));
    mesh
}

pub enum Ask {
    Open(PathBuf),
    Page(Read, Arc<Pack>),
}

pub enum Answer {
    Opened(PathBuf, Result<Arc<Pack>, String>),
    Page(Read, Result<Vec<Mesh>, String>),
}

/// Things going wrong on purpose, for trials and tests.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Faults {
    /// Added to every read.
    pub slow: std::time::Duration,
    /// One page in this many comes back damaged. Nought for never.
    pub broken: u32,
}

fn answer(ask: Ask, faults: Faults) -> Answer {
    match ask {
        Ask::Open(path) => {
            let pack = Pack::open(&path).map(Arc::new);
            Answer::Opened(path, pack)
        }
        Ask::Page(read, pack) => {
            if !faults.slow.is_zero() {
                std::thread::sleep(faults.slow);
            }
            let broken = faults.broken > 0 && read.key.0.is_multiple_of(faults.broken as u64);
            let page = match broken {
                true => Err("it is damaged on purpose".into()),
                false => pack.page(read.page),
            };
            Answer::Page(read, page)
        }
    }
}

/// Threads that read. The browser has none to give, so a few pages a frame are
/// read in place there.
pub struct Loader {
    #[cfg(not(target_arch = "wasm32"))]
    asks: std::sync::mpsc::Sender<Ask>,
    #[cfg(not(target_arch = "wasm32"))]
    answers: Mutex<std::sync::mpsc::Receiver<Answer>>,
    #[cfg(target_arch = "wasm32")]
    asks: Mutex<std::collections::VecDeque<Ask>>,
    pub faults: Arc<Mutex<Faults>>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Default for Loader {
    fn default() -> Self {
        let (asks, taken) = std::sync::mpsc::channel::<Ask>();
        let (given, answers) = std::sync::mpsc::channel();
        let taken = Arc::new(Mutex::new(taken));
        let faults = Arc::new(Mutex::new(Faults::default()));
        for n in 0..2 {
            let (taken, given, faults) = (taken.clone(), given.clone(), faults.clone());
            let _ = std::thread::Builder::new()
                .name(format!("detail-read-{n}"))
                .spawn(move || {
                    loop {
                        let ask = taken.lock().unwrap().recv();
                        let Ok(ask) = ask else { return };
                        let now = *faults.lock().unwrap();
                        if given.send(answer(ask, now)).is_err() {
                            return;
                        }
                    }
                });
        }
        Self {
            asks,
            answers: Mutex::new(answers),
            faults,
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Loader {
    pub fn ask(&self, ask: Ask) {
        let _ = self.asks.send(ask);
    }

    pub fn answers(&self) -> Vec<Answer> {
        self.answers.lock().unwrap().try_iter().collect()
    }
}

#[cfg(target_arch = "wasm32")]
impl Default for Loader {
    fn default() -> Self {
        Self {
            asks: Mutex::default(),
            faults: Arc::default(),
        }
    }
}

#[cfg(target_arch = "wasm32")]
impl Loader {
    pub fn ask(&self, ask: Ask) {
        self.asks.lock().unwrap().push_back(ask);
    }

    pub fn answers(&self) -> Vec<Answer> {
        const A_FRAME: usize = 4;
        let mut asks = self.asks.lock().unwrap();
        let count = asks.len().min(A_FRAME);
        let faults = *self.faults.lock().unwrap();
        asks.drain(..count).map(|ask| answer(ask, faults)).collect()
    }
}
