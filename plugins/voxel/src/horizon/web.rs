//! Worker setup travels once per world. Each job only adds a tile and its edits.
use super::*;
use blockloom_engine::{bevy::tasks::futures::check_ready, compute};
use blockloom_plugin_sdk::serde_json;
use serde::{Deserialize, Serialize};

const NAME: &str = "com.blockworked.voxel.horizon";

#[derive(Serialize, Deserialize)]
struct Setup {
    seed: i64,
    noise: Vec<String>,
    biomes: Vec<String>,
    features: Vec<String>,
    landmarks: Vec<String>,
    blocks: Vec<String>,
    above: Option<crate::graphgen::Snapshot>,
    packed: bool,
    cutouts: u64,
    size: [i32; 3],
}

impl Setup {
    fn source(self) -> Option<Source> {
        let terrain =
            Worldgen::parse(&self.noise, &self.biomes, &self.features, &self.landmarks).ok()?;
        if !terrain.highlands() {
            return None;
        }
        let registry = crate::registry::Registry::parse(&self.blocks).ok()?;
        let above = match self.above {
            Some(snapshot) => Some(Arc::new(snapshot.restore(self.seed, &registry)?)),
            None => None,
        };
        Some(Source {
            seed: worldgen::seed32(self.seed),
            terrain,
            above,
            packed: self.packed,
            cutouts: self.cutouts,
            size: self.size,
            ids: registry.defs().map(|d| (d.name.clone(), d.id)).collect(),
            // Textures and materials stay on the rendering thread.
            palette: Palette::new(&[], &[]).ok()?,
            pack: default(),
            origin: default(),
            texels: 0,
        })
    }
}

pub(super) fn configure(w: &crate::World, source: &Source) -> bool {
    if compute::capacity() == 0 {
        return false;
    }
    let s = &w.settings;
    let setup = Setup {
        seed: w.seed,
        noise: s.noise.clone(),
        biomes: s.biomes.clone(),
        features: s.features.clone(),
        landmarks: s.landmarks.clone(),
        blocks: s.blocks.clone(),
        above: source.above.as_ref().map(|g| g.snapshot()),
        packed: source.packed,
        cutouts: source.cutouts,
        size: source.size,
    };
    let Ok(bytes) = serde_json::to_vec(&setup) else {
        return false;
    };
    compute::configure(NAME, &bytes);
    true
}

pub(super) fn submit(
    tile: Tile,
    stride: i32,
    sides: Sides,
    edits: &Edits,
) -> Option<compute::Ticket> {
    let input = serde_json::to_vec(&(tile, stride, sides, edits)).ok()?;
    compute::submit(NAME, &input)
}

pub(crate) fn register() {
    compute::register(NAME, run);
}

fn run(config: Option<Vec<u8>>, input: &[u8]) -> Option<Vec<u8>> {
    thread_local! {
        static SOURCE: RefCell<Option<Source>> = const { RefCell::new(None) };
    }
    if let Some(config) = config {
        let setup: Setup = serde_json::from_slice(&config).ok()?;
        SOURCE.set(Some(setup.source()?));
    }
    let (tile, stride, sides, edits): (Tile, i32, Sides, Edits) =
        serde_json::from_slice(input).ok()?;
    SOURCE.with_borrow(|cached| {
        let build = cached.as_ref()?.batches(tile, stride, sides, &edits);
        let pieces = check_ready(&mut std::pin::pin!(build))?;
        Some(super::wire::encode(&pieces))
    })
}
