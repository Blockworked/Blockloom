//! World generation for any kind of world. A `.blockgen` graph says what a
//! place holds from nothing but its coordinates, the world's seed and the
//! graph: seeded noise, climate and biome charts, planned regions, named
//! surfaces, caves, rivers and corridors, props and structures by stable
//! rules. Whoever asks decides what that becomes. A cube world stores the
//! cells, a height map takes the ground and its covers, a mesh takes the
//! surface and a flat world takes one plane.
//!
//! [`graph`] compiles and evaluates, [`source`] and [`catalog`] are what an
//! editor changes one with, and [`fit`] turns references into one. No
//! engine, no files and wasm-safe, so an editor, a game and a browser all
//! read the same world.

pub mod catalog;
pub mod edit;
/// Editor tools: a game never fits anything, so it doesn't build them.
#[cfg(all(feature = "fit", not(target_arch = "wasm32")))]
pub mod fit;
pub mod graph;
pub mod source;

/// What a material name resolved to: a block of a cube world, a layer of a
/// height map or a tile. 0 is nothing there.
pub type Matter = u16;

/// How far across the cube of cells one [`graph::Page`] covers.
pub const SIDE: i32 = 32;

/// A world's 64-bit seed as the 32 bits its rolls use.
pub fn seed32(seed: i64) -> u32 {
    (seed as u64 ^ (seed as u64 >> 32)) as u32
}

/// A document with every object's keys in order. Whether a map keeps the order
/// of its file is up to the build it is in, and an answer must not be.
pub fn sorted(v: serde_json::Value) -> serde_json::Value {
    use serde_json::Value;
    match v {
        Value::Object(map) => {
            let mut all: Vec<(String, Value)> = map.into_iter().collect();
            all.sort_by(|a, b| a.0.cmp(&b.0));
            Value::Object(all.into_iter().map(|(k, v)| (k, sorted(v))).collect())
        }
        Value::Array(list) => Value::Array(list.into_iter().map(sorted).collect()),
        other => other,
    }
}

/// FNV-1a, for ids that have to stay the same for good.
pub fn revision(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// A local cell offset turned `quarters` quarter turns of positive yaw.
pub fn turn_cell(d: [i32; 3], quarters: i32) -> [i32; 3] {
    let mut d = d;
    for _ in 0..quarters.rem_euclid(4) {
        d = [d[2], d[1], -d[0]];
    }
    d
}
