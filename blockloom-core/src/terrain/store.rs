//! The terrain store: grids kept as content-addressed tiles under
//! `terrain/` in the project folder.
//!
//! A grid (heights, painted weights, holes, a density map) is cut into
//! [`TILE`]-square tiles, each deflated and named by its own hash, and a
//! manifest listing them is named by its hash too. An older name in the undo
//! history still points at older tiles. Web projects embed grids inline until
//! the first desktop edit of each grid saves it to the store.

use blockloom_schema_derive::Schema;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// The store's folder inside a project.
pub const DIR: &str = "terrain";
/// What a mesh of solid ground is saved as.
const MESH: &str = "glb";
/// Samples per tile side.
pub const TILE: u32 = 64;
const INLINE_PREFIX: &str = "grid1:";
pub const INLINE_SIDE: u32 = 129;

/// What one sample of a grid holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Schema)]
pub enum GridKind {
    /// A height, 0-1 as a little-endian u16.
    Height16,
    /// Four layer weights.
    Rgba8,
    /// One byte: holes, densities.
    Mask8,
}

impl GridKind {
    pub fn stride(self) -> usize {
        match self {
            GridKind::Height16 => 2,
            GridKind::Rgba8 => 4,
            GridKind::Mask8 => 1,
        }
    }
}

/// A whole grid in memory, row-major.
#[derive(Debug, Clone, PartialEq)]
pub struct Grid {
    pub kind: GridKind,
    pub side: u32,
    pub bytes: Vec<u8>,
}

impl Grid {
    /// Web grids have a fixed side, so each kind has a unique byte length.
    pub fn from_inline(source: &str) -> Option<Self> {
        fn digit(b: u8) -> Option<u8> {
            match b {
                b'0'..=b'9' => Some(b - b'0'),
                b'a'..=b'f' => Some(b - b'a' + 10),
                _ => None,
            }
        }
        let hex = source.strip_prefix(INLINE_PREFIX)?.as_bytes();
        let samples = (INLINE_SIDE * INLINE_SIDE) as usize;
        let kind = [GridKind::Mask8, GridKind::Height16, GridKind::Rgba8]
            .into_iter()
            .find(|kind| hex.len() == 2 * samples * kind.stride())?;
        let mut grid = Self::new(kind, INLINE_SIDE);
        for (byte, &[hi, lo]) in grid.bytes.iter_mut().zip(hex.as_chunks::<2>().0) {
            *byte = (digit(hi)? << 4) | digit(lo)?;
        }
        Some(grid)
    }

    pub fn new(kind: GridKind, side: u32) -> Self {
        Self {
            kind,
            side,
            bytes: vec![0; side as usize * side as usize * kind.stride()],
        }
    }

    pub fn from_heights(field: &super::Heightfield) -> Self {
        let mut bytes = Vec::with_capacity(field.samples.len() * 2);
        for sample in &field.samples {
            let value = (sample.clamp(0.0, 1.0) * u16::MAX as f32).round() as u16;
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        Self {
            kind: GridKind::Height16,
            side: field.side,
            bytes,
        }
    }

    pub fn to_heights(&self) -> Option<super::Heightfield> {
        (self.kind == GridKind::Height16).then(|| super::Heightfield {
            side: self.side,
            samples: self
                .bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| u16::from_le_bytes(*pair) as f32 / u16::MAX as f32)
                .collect(),
        })
    }

    pub fn from_weights(side: u32, weights: &[[u8; 4]]) -> Self {
        Self {
            kind: GridKind::Rgba8,
            side,
            bytes: weights.iter().flatten().copied().collect(),
        }
    }

    pub fn to_weights(&self) -> Option<Vec<[u8; 4]>> {
        (self.kind == GridKind::Rgba8).then(|| self.bytes.as_chunks::<4>().0.to_vec())
    }

    /// One byte per sample; only for [`GridKind::Mask8`].
    pub fn mask(&self) -> Option<&[u8]> {
        (self.kind == GridKind::Mask8).then_some(self.bytes.as_slice())
    }

    pub fn mask_mut(&mut self) -> Option<&mut [u8]> {
        (self.kind == GridKind::Mask8).then_some(self.bytes.as_mut_slice())
    }

    /// The same grid at another side, nearest-sample for masks and weights.
    pub fn resample(&self, side: u32) -> Grid {
        if side == self.side {
            return self.clone();
        }
        if let Some(field) = self.to_heights() {
            return Grid::from_heights(&field.resample(side));
        }
        let stride = self.kind.stride();
        let scale = (self.side - 1) as f32 / (side - 1).max(1) as f32;
        let mut out = Grid::new(self.kind, side);
        for j in 0..side {
            for i in 0..side {
                let si = ((i as f32 * scale).round() as u32).min(self.side - 1);
                let sj = ((j as f32 * scale).round() as u32).min(self.side - 1);
                let from = (sj * self.side + si) as usize * stride;
                let to = (j * side + i) as usize * stride;
                out.bytes[to..to + stride].copy_from_slice(&self.bytes[from..from + stride]);
            }
        }
        out
    }

    fn tiles_per_side(&self) -> u32 {
        self.side.div_ceil(TILE)
    }

    /// The raw bytes of tile `(tx, tz)`, rows cut at the grid's edge.
    fn tile_bytes(&self, tx: u32, tz: u32) -> Vec<u8> {
        let stride = self.kind.stride();
        let (x0, z0) = (tx * TILE, tz * TILE);
        let (x1, z1) = ((x0 + TILE).min(self.side), (z0 + TILE).min(self.side));
        let mut out = Vec::with_capacity(((x1 - x0) * (z1 - z0)) as usize * stride);
        for z in z0..z1 {
            let from = (z * self.side + x0) as usize * stride;
            let to = (z * self.side + x1) as usize * stride;
            out.extend_from_slice(&self.bytes[from..to]);
        }
        out
    }

    fn put_tile(&mut self, tx: u32, tz: u32, bytes: &[u8]) -> Result<(), String> {
        let stride = self.kind.stride();
        let (x0, z0) = (tx * TILE, tz * TILE);
        let (x1, z1) = ((x0 + TILE).min(self.side), (z0 + TILE).min(self.side));
        let row = (x1 - x0) as usize * stride;
        if bytes.len() != row * (z1 - z0) as usize {
            return Err(format!("terrain tile {tx},{tz} is the wrong size"));
        }
        for (k, z) in (z0..z1).enumerate() {
            let to = (z * self.side + x0) as usize * stride;
            self.bytes[to..to + row].copy_from_slice(&bytes[k * row..(k + 1) * row]);
        }
        Ok(())
    }
}

/// A grid's table of tiles. Named by its own hash in the store.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
pub struct Manifest {
    pub kind: GridKind,
    pub side: u32,
    pub tile: u32,
    /// Tile names, row-major.
    pub tiles: Vec<String>,
}

/// A stable 96-bit name for some bytes: FNV-1a and CRC32 side by side.
pub fn hash_name(bytes: &[u8]) -> String {
    let mut fnv: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        fnv ^= *byte as u64;
        fnv = fnv.wrapping_mul(0x0000_0100_0000_01b3);
    }
    let mut crc = crc32fast::Hasher::new();
    crc.update(bytes);
    format!("{fnv:016x}{:08x}", crc.finalize())
}

pub fn dir(project: &Path) -> PathBuf {
    project.join(DIR)
}

fn file(project: &Path, name: &str, extension: &str) -> Result<PathBuf, String> {
    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("\"{name}\" isn't a terrain store name"));
    }
    Ok(dir(project).join(format!("{name}.{extension}")))
}

/// Heights store as row deltas, which deflate far better than levels.
fn encode(kind: GridKind, raw: &[u8]) -> Vec<u8> {
    let mut data = raw.to_vec();
    if kind == GridKind::Height16 {
        let mut previous = 0u16;
        for pair in data.as_chunks_mut::<2>().0 {
            let value = u16::from_le_bytes(*pair);
            *pair = value.wrapping_sub(previous).to_le_bytes();
            previous = value;
        }
    }
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    let _ = encoder.write_all(&data);
    encoder.finish().unwrap_or_default()
}

fn decode(kind: GridKind, packed: &[u8]) -> Result<Vec<u8>, String> {
    let mut data = Vec::new();
    flate2::read::ZlibDecoder::new(packed)
        .read_to_end(&mut data)
        .map_err(|e| format!("terrain tile won't inflate: {e}"))?;
    if kind == GridKind::Height16 {
        let mut previous = 0u16;
        for pair in data.as_chunks_mut::<2>().0 {
            let value = u16::from_le_bytes(*pair).wrapping_add(previous);
            *pair = value.to_le_bytes();
            previous = value;
        }
    }
    Ok(data)
}

/// Each tile's name and raw bytes, and the manifest naming them.
fn manifest_of(grid: &Grid) -> (Manifest, Vec<Vec<u8>>) {
    let per_side = grid.tiles_per_side();
    let mut tiles = Vec::with_capacity((per_side * per_side) as usize);
    let mut raws = Vec::with_capacity(tiles.capacity());
    for tz in 0..per_side {
        for tx in 0..per_side {
            let raw = grid.tile_bytes(tx, tz);
            // The kind is part of the name: equal bytes of different kinds
            // encode differently.
            let mut keyed = vec![grid.kind.stride() as u8];
            keyed.extend_from_slice(&raw);
            tiles.push(hash_name(&keyed));
            raws.push(raw);
        }
    }
    let manifest = Manifest {
        kind: grid.kind,
        side: grid.side,
        tile: TILE,
        tiles,
    };
    (manifest, raws)
}

fn manifest_name(manifest: &Manifest) -> Result<(String, Vec<u8>), String> {
    let json = serde_json::to_vec(manifest).map_err(|e| e.to_string())?;
    Ok((hash_name(&json), json))
}

/// The name [`save`] would give a grid, without writing anything. The
/// runtime uses it to recognise a document edit it has already drawn.
pub fn name_of(grid: &Grid) -> String {
    manifest_name(&manifest_of(grid).0)
        .map(|(name, _)| name)
        .unwrap_or_default()
}

/// What [`save`] writes for a grid, by path in the project.
pub fn files(grid: &Grid) -> Result<Vec<(String, Vec<u8>)>, String> {
    let (manifest, raws) = manifest_of(grid);
    let mut out: std::collections::BTreeMap<String, Vec<u8>> = manifest
        .tiles
        .iter()
        .zip(&raws)
        .map(|(name, raw)| (format!("{DIR}/{name}.tile"), encode(grid.kind, raw)))
        .collect();
    let (name, json) = manifest_name(&manifest)?;
    out.insert(format!("{DIR}/{name}.json"), json);
    Ok(out.into_iter().collect())
}

/// Writes a grid into the project's store, skipping tiles already there,
/// and answers the manifest's name.
pub fn save(project: &Path, grid: &Grid) -> Result<String, String> {
    let folder = dir(project);
    std::fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let (manifest, raws) = manifest_of(grid);
    for (name, raw) in manifest.tiles.iter().zip(&raws) {
        let path = file(project, name, "tile")?;
        if !path.exists() {
            write_atomic(&path, &encode(grid.kind, raw))?;
        }
    }
    let (name, json) = manifest_name(&manifest)?;
    let path = file(project, &name, "json")?;
    if !path.exists() {
        write_atomic(&path, &json)?;
    }
    Ok(name)
}

/// One place something stands on a terrain, east and south of its actor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spot {
    pub at: [f32; 2],
    pub scale: f32,
    /// How far it is turned, 0 to 1 of a full turn.
    pub turn: f32,
}

/// A list of places as one file, four little-endian floats each.
pub fn spots_bytes(spots: &[Spot]) -> Vec<u8> {
    spots
        .iter()
        .flat_map(|s| [s.at[0], s.at[1], s.scale, s.turn])
        .flat_map(f32::to_le_bytes)
        .collect()
}

/// Where a list of places called `name` is kept, by path in the project.
pub fn spots_path(name: &str) -> String {
    format!("{DIR}/{name}.spots")
}

/// The path of a mesh of solid ground kept by its content.
pub fn mesh_path(name: &str) -> String {
    format!("{DIR}/{name}.{MESH}")
}

/// The content name of a mesh of solid ground, from its path.
pub fn mesh_name(path: &str) -> Option<&str> {
    path.strip_prefix(DIR)?
        .strip_prefix('/')?
        .strip_suffix(MESH)?
        .strip_suffix('.')
}

pub fn load_spots(project: &Path, name: &str) -> Result<Vec<Spot>, String> {
    let path = file(project, name, "spots")?;
    let bytes = crate::vfs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let (whole, rest) = bytes.as_chunks::<16>();
    if !rest.is_empty() || hash_name(&bytes) != name {
        return Err(format!("{} is damaged", path.display()));
    }
    Ok(whole
        .iter()
        .map(|b| {
            let read = |k: usize| f32::from_le_bytes([b[k], b[k + 1], b[k + 2], b[k + 3]]);
            Spot {
                at: [read(0), read(4)],
                scale: read(8),
                turn: read(12),
            }
        })
        .collect())
}

/// The places a scatter layer is given, if it is given any.
pub fn spots_for(project: Option<&Path>, name: &str) -> Option<Vec<Spot>> {
    if name.is_empty() {
        return None;
    }
    Some(
        load_spots(project?, name)
            .map_err(|e| tracing::warn!("terrain places: {e}"))
            .unwrap_or_default(),
    )
}

/// Writes files a growth or a sample answered with into the project's store.
pub fn put(project: &Path, files: &[(String, Vec<u8>)]) -> Result<(), String> {
    for (path, bytes) in files {
        let full = project.join(path);
        if !full.exists() {
            if let Some(folder) = full.parent() {
                std::fs::create_dir_all(folder)
                    .map_err(|e| format!("{}: {e}", folder.display()))?;
            }
            write_atomic(&full, bytes)?;
        }
    }
    Ok(())
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    crate::files::write_atomic(path, bytes)
}

pub fn read_manifest(project: &Path, name: &str) -> Result<Manifest, String> {
    let path = file(project, name, "json")?;
    let bytes = crate::vfs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display()))
}

/// Reads a grid back out of the store.
pub fn load(project: &Path, name: &str) -> Result<Grid, String> {
    let manifest = read_manifest(project, name)?;
    read_tiles(project, name, &manifest)
}

fn read_tiles(project: &Path, name: &str, manifest: &Manifest) -> Result<Grid, String> {
    if manifest.tile != TILE {
        return Err(format!("terrain grid {name} uses {} tiles", manifest.tile));
    }
    let mut grid = Grid::new(manifest.kind, manifest.side);
    let per_side = grid.tiles_per_side();
    if manifest.tiles.len() != (per_side * per_side) as usize {
        return Err(format!("terrain grid {name} is missing tiles"));
    }
    for tz in 0..per_side {
        for tx in 0..per_side {
            let tile = &manifest.tiles[(tz * per_side + tx) as usize];
            let path = file(project, tile, "tile")?;
            let packed = crate::vfs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            grid.put_tile(tx, tz, &decode(manifest.kind, &packed)?)?;
        }
    }
    Ok(grid)
}

/// Deletes every tile and manifest no name in `keep` reaches. `keep` should
/// hold every manifest the open document and its undo history name.
pub fn prune(project: &Path, keep: &HashSet<String>) -> Result<usize, String> {
    let folder = dir(project);
    let Ok(entries) = std::fs::read_dir(&folder) else {
        return Ok(0);
    };
    let mut live: HashSet<String> = HashSet::new();
    for name in keep {
        live.insert(format!("{name}.spots"));
        live.insert(format!("{name}.{MESH}"));
        if let Ok(manifest) = read_manifest(project, name) {
            live.insert(format!("{name}.json"));
            live.extend(manifest.tiles.iter().map(|tile| format!("{tile}.tile")));
        }
    }
    let mut removed = 0;
    for entry in entries.flatten() {
        let file_name = entry.file_name().to_string_lossy().to_string();
        let ours = file_name.ends_with(".tile")
            || file_name.ends_with(".json")
            || file_name.ends_with(".spots")
            || file_name.ends_with(".glb")
            || file_name.ends_with(".part");
        if ours && !live.contains(&file_name) && std::fs::remove_file(entry.path()).is_ok() {
            removed += 1;
        }
    }
    Ok(removed)
}

/// Every store name a terrain spec points at.
pub fn names(spec: &super::TerrainSpec) -> impl Iterator<Item = &str> {
    [
        spec.heights.as_str(),
        spec.splat.as_str(),
        spec.holes.as_str(),
    ]
    .into_iter()
    .chain(spec.grass.iter().map(|g| g.density_map.as_str()))
    .chain(
        spec.scatter
            .iter()
            .flat_map(|s| [s.density_map.as_str(), s.placed.as_str()]),
    )
    .chain(spec.ecology.masks.iter().map(|m| m.map.as_str()))
    .filter(|name| !name.is_empty() && !name.starts_with(INLINE_PREFIX))
}

/// The store names every terrain and mesh of solid ground in a project points
/// at, across all scenes: what a game needs.
pub fn project_names(project: &crate::project::Project) -> HashSet<String> {
    let actors = project.scenes.iter().flat_map(|scene| &scene.actors);
    let mut out = HashSet::new();
    for actor in actors {
        if let Some(spec) = actor.components.terrain() {
            out.extend(names(spec).map(str::to_string));
        }
        if let Some(crate::scene::Visual::Model { path, .. }) = actor.visual() {
            out.extend(mesh_name(path).map(str::to_string));
        }
    }
    out
}

/// [`project_names`], and the grids an editor tells your brush strokes by.
pub fn kept_names(project: &crate::project::Project) -> HashSet<String> {
    let actors = project.scenes.iter().flat_map(|scene| &scene.actors);
    let grown = actors
        .filter_map(|actor| actor.components.worldgen()?.grown.as_deref())
        .flat_map(|g| [&g.heights, &g.splat])
        .filter(|name| !name.is_empty());
    let mut out = project_names(project);
    out.extend(grown.cloned());
    out
}

fn referenced_grid(project: Option<&Path>, name: &str) -> Option<Grid> {
    if name.is_empty() {
        return None;
    }
    if name.starts_with(INLINE_PREFIX) {
        return Grid::from_inline(name);
    }
    load(project?, name)
        .map_err(|e| tracing::warn!("terrain grid: {e}"))
        .ok()
}

/// A terrain's heights at its own resolution: the stored grid resampled if
/// the resolution moved since, or flat.
pub fn heights_for(project: Option<&Path>, spec: &super::TerrainSpec) -> super::Heightfield {
    let side = spec.resolution;
    referenced_grid(project, &spec.heights)
        .and_then(|grid| grid.to_heights())
        .map(|field| field.resample(side))
        .unwrap_or_else(|| super::Heightfield::flat(side, 0.0))
}

/// An optional grid at a terrain's resolution, if it names one that loads.
pub fn grid_for(project: Option<&Path>, name: &str, side: u32) -> Option<Grid> {
    referenced_grid(project, name).map(|grid| grid.resample(side))
}

/// Check every named support before Play or Build. A missing hole mask must never
/// silently turn an opening into a solid floor.
pub fn check_supports(project: &crate::project::Project, dir: Option<&Path>) -> Result<(), String> {
    let Some(spec) = project
        .living
        .materials
        .as_ref()
        .filter(|_| project.living.enabled)
    else {
        return Ok(());
    };
    for id in &spec.terrain_supports {
        let Some(actor) = project.scenes.iter().find_map(|s| s.actor(id)) else {
            return Err(format!(
                "Missing terrain support {id}: select a terrain actor"
            ));
        };
        let Some(terrain) = actor.components.terrain() else {
            return Err(format!("Missing support on {}: add a terrain", actor.name));
        };
        support_grids(dir, terrain)
            .map_err(|error| format!("{} needs its terrain grids: {error}", actor.name))?;
    }
    Ok(())
}

/// A named grid that bears weight must load and match its stored content.
pub fn support_grids(
    project: Option<&Path>,
    spec: &super::TerrainSpec,
) -> Result<(super::Heightfield, Option<Grid>), String> {
    let side = spec.resolution;
    if !(super::MIN_RESOLUTION..=super::MAX_RESOLUTION).contains(&side)
        || super::snap_resolution(side) != side
    {
        return Err("Invalid terrain resolution: choose a supported grid size".into());
    }
    let checked = |name: &str, kind: GridKind| -> Result<Grid, String> {
        let invalid =
            || "Invalid terrain support grid: restore the matching heights and holes".to_string();
        let grid = if name.starts_with(INLINE_PREFIX) {
            Grid::from_inline(name).ok_or_else(invalid)?
        } else {
            let dir = project.ok_or_else(|| {
                "Terrain support needs its grids: open the project folder".to_string()
            })?;
            let manifest = read_manifest(dir, name)?;
            if !(2..=super::MAX_RESOLUTION).contains(&manifest.side) || manifest.kind != kind {
                return Err(invalid());
            }
            let grid = read_tiles(dir, name, &manifest)?;
            if name_of(&grid) != name {
                return Err(invalid());
            }
            grid
        };
        if grid.kind != kind {
            return Err(invalid());
        }
        Ok(grid)
    };
    let field = if spec.heights.is_empty() {
        super::Heightfield::flat(side, 0.)
    } else {
        checked(&spec.heights, GridKind::Height16)?
            .to_heights()
            .unwrap()
            .resample(side)
    };
    let holes = if spec.holes.is_empty() {
        None
    } else {
        Some(checked(&spec.holes, GridKind::Mask8)?.resample(side))
    };
    Ok((field, holes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terrain::Heightfield;

    fn temp() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("blockloom-terrain-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn browser_grids_are_editable_before_a_project_has_a_folder() {
        use crate::terrain::{TerrainSpec, sculpt::Editable};
        let samples = (INLINE_SIDE * INLINE_SIDE) as usize;
        let mut spec = TerrainSpec {
            resolution: INLINE_SIDE,
            heights: format!("grid1:3412{}", "0000".repeat(samples - 1)),
            splat: format!("grid1:11ab34ff{}", "00000000".repeat(samples - 1)),
            holes: format!("grid1:00ff{}", "00".repeat(samples - 2)),
            ..Default::default()
        };
        let edit = Editable::load(None, &spec);
        assert_eq!(edit.heights.at(0, 0), 0x1234 as f32 / 65535.);
        assert_eq!(edit.heights.at(1, 0), 0.);
        assert_eq!(
            edit.splat.unwrap().to_weights().unwrap()[0],
            [17, 171, 52, 255]
        );
        assert_eq!(&edit.holes.unwrap().mask().unwrap()[..2], &[0, 255]);
        assert_eq!(names(&spec).count(), 0);

        let project = temp();
        spec.heights = save(&project, &Grid::from_heights(&edit.heights)).unwrap();
        assert_eq!(
            names(&spec).collect::<Vec<_>>(),
            vec![spec.heights.as_str()]
        );
        spec.resolution = 257;
        let mixed = Editable::load(Some(&project), &spec);
        assert_eq!(mixed.heights.at(0, 0), edit.heights.at(0, 0));
        assert_eq!(mixed.holes.unwrap().mask().unwrap()[2], 255);
        std::fs::remove_dir_all(project).unwrap();
    }

    #[test]
    fn inline_grids_require_canonical_hex_and_exact_lengths() {
        let bytes = (INLINE_SIDE * INLINE_SIDE) as usize;
        let rest = "00".repeat(bytes - 1);
        for prefix in [
            "",
            "grid1:",
            "grid1:+0",
            "grid1:é",
            "grid1:AA",
            "grid1:000",
            "grid2:00",
        ] {
            assert!(Grid::from_inline(&format!("{prefix}{rest}")).is_none());
        }
        let oversized = format!("grid1:{}", "ff".repeat(bytes * 4 + 1));
        assert!(grid_for(None, &oversized, INLINE_SIDE).is_none());
    }

    #[test]
    fn a_grid_round_trips_through_the_store() {
        let project = temp();
        let mut field = Heightfield::flat(129, 0.25);
        for (k, sample) in field.samples.iter_mut().enumerate() {
            *sample = (k % 97) as f32 / 96.0;
        }
        let grid = Grid::from_heights(&field);
        let name = save(&project, &grid).unwrap();
        let back = load(&project, &name).unwrap();
        assert_eq!(back, grid);
        let heights = back.to_heights().unwrap();
        assert!((heights.at(5, 0) - field.at(5, 0)).abs() < 1e-4);
        // Saving the same grid again writes nothing new, and the name is
        // known without saving.
        assert_eq!(save(&project, &grid).unwrap(), name);
        assert_eq!(name_of(&grid), name);
        std::fs::remove_dir_all(project).ok();
    }

    #[test]
    fn a_small_edit_writes_only_its_tiles_and_prune_keeps_what_is_named() {
        let project = temp();
        let mut grid = Grid::new(GridKind::Mask8, 257);
        let first = save(&project, &grid).unwrap();
        let count = || std::fs::read_dir(dir(&project)).unwrap().count();
        // Every tile of an empty grid is the same, bar the short edge ones.
        let before = count();
        grid.mask_mut().unwrap()[10] = 200;
        let second = save(&project, &grid).unwrap();
        assert_ne!(first, second);
        assert_eq!(count(), before + 2, "one new tile and one manifest");
        let keep: HashSet<String> = [second.clone()].into();
        assert!(prune(&project, &keep).unwrap() >= 1);
        assert!(load(&project, &first).is_err());
        assert_eq!(load(&project, &second).unwrap(), grid);
        std::fs::remove_dir_all(project).ok();
    }

    #[test]
    fn grids_resample_by_kind() {
        let mut grid = Grid::new(GridKind::Rgba8, 129);
        let at = (64 * 129 + 64) * 4;
        grid.bytes[at..at + 4].copy_from_slice(&[1, 2, 3, 4]);
        let big = grid.resample(257);
        let at = (128 * 257 + 128) * 4;
        assert_eq!(&big.bytes[at..at + 4], &[1, 2, 3, 4]);
    }

    #[test]
    fn names_must_be_hex() {
        assert!(load(Path::new("/tmp"), "../etc/passwd").is_err());
        assert!(load(Path::new("/tmp"), "").is_err());
    }
}
