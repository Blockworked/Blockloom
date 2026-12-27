//! Authoritative cells, including autotile neighbours, in independently updated pages.
use super::{Engine, Level, Tilemap};
use blockloom_net::game::{Region, Snapshot};
use std::collections::BTreeMap;
use std::sync::Arc;

pub(crate) const PREFIX: &str = "@tiles/";
const CELLS: usize = 512;

impl Level {
    pub(crate) fn share_tiles(
        &self,
        sent: &mut BTreeMap<String, u64>,
        regions: &mut BTreeMap<String, Region>,
    ) {
        for (id, revision) in &self.revisions {
            if sent.get(id) == Some(revision) {
                continue;
            }
            let Some(map) = self.maps.get(id) else {
                continue;
            };
            for (page, cells) in map.tiles.chunks(CELLS).enumerate() {
                let key = format!("{PREFIX}{page}/{id}");
                if let Some(old) = regions.get(&key)
                    && old.data.len() == cells.len() * 4
                    && old
                        .data
                        .chunks_exact(4)
                        .zip(cells)
                        .all(|(bytes, cell)| bytes == cell.to_le_bytes())
                {
                    continue;
                }
                let data: Vec<_> = cells.iter().flat_map(|t| t.to_le_bytes()).collect();
                regions.insert(
                    key,
                    Region {
                        revision: *revision,
                        data: data.into(),
                    },
                );
            }
            sent.insert(id.clone(), *revision);
        }
    }
}

#[derive(Default)]
pub(crate) struct Received {
    epoch: u64,
    pages: BTreeMap<String, u64>,
}

impl Received {
    pub(crate) fn apply(&mut self, level: &mut Level, engine: &Engine, snapshot: &Snapshot) {
        if self.epoch != snapshot.epoch {
            self.epoch = snapshot.epoch;
            self.pages.clear();
        }
        for (key, region) in snapshot.regions.range(PREFIX.to_owned()..) {
            let Some(rest) = key.strip_prefix(PREFIX) else {
                break;
            };
            if self.pages.get(key) == Some(&region.revision) {
                continue;
            }
            let Some((page, id)) = rest.split_once('/') else {
                continue;
            };
            let Ok(page) = page.parse::<usize>() else {
                continue;
            };
            if !snapshot.actors.contains_key(id) {
                continue;
            }
            // A clone can arrive one tick before its local map.
            let Some(map) = level.map_mut(engine, id) else {
                continue;
            };
            if let Some(changed) = apply_page(map, page, &region.data) {
                if changed {
                    level.touch(id.to_string());
                }
                self.pages.insert(key.clone(), region.revision);
            }
        }
    }
}

fn apply_page(map: &mut Arc<Tilemap>, page: usize, data: &[u8]) -> Option<bool> {
    let start = page.checked_mul(CELLS)?;
    let size = map.tiles.len().checked_sub(start)?.min(CELLS);
    if size == 0 || data.len() != size * 4 {
        return None;
    }
    let limit = i32::try_from(map.sheet_columns.checked_mul(map.sheet_rows)?).ok()?;
    let values: Vec<_> = data
        .chunks_exact(4)
        .map(|b| i32::from_le_bytes(b.try_into().unwrap()))
        .collect();
    if values.iter().any(|v| !(-1..limit).contains(v)) {
        return None;
    }
    if map.tiles[start..start + size] == values {
        return Some(false);
    }
    Arc::make_mut(map).tiles[start..start + size].copy_from_slice(&values);
    Some(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tile_pages_are_checked_and_only_changed_pages_move_on() {
        let mut map = Tilemap::default();
        map.resize(33, 16);
        map.sheet_columns = 4;
        let mut remote = Arc::new(map.clone());
        let mut level = Level::default();
        map.set_tile(0, 0, 2);
        level.maps.insert("wall".into(), Arc::new(map));
        level.touch("wall".into());
        let mut regions = BTreeMap::new();
        let mut sent = BTreeMap::new();
        level.share_tiles(&mut sent, &mut regions);
        assert_eq!(regions.len(), 2);
        let first = &regions["@tiles/0/wall"];
        assert_eq!(apply_page(&mut remote, 0, &first.data), Some(true));
        assert_eq!(apply_page(&mut remote, 0, &first.data), Some(false));
        assert_eq!(remote.tile_at(0, 0), Some(2));
        let mut bad = first.data.to_vec();
        bad[0] = 1;
        bad[4..8].copy_from_slice(&i32::MAX.to_le_bytes());
        assert!(apply_page(&mut remote, 0, &bad).is_none());
        assert!(apply_page(&mut remote, usize::MAX, &bad).is_none());
        assert_eq!(remote.tile_at(0, 0), Some(2));
        Arc::make_mut(level.maps.get_mut("wall").unwrap()).set_tile(32, 15, 1);
        level.touch("wall".into());
        level.share_tiles(&mut sent, &mut regions);
        assert_eq!(regions["@tiles/0/wall"].revision, 1);
        let last = &regions["@tiles/1/wall"];
        assert_eq!(last.revision, 2);
        assert_eq!(apply_page(&mut remote, 1, &last.data), Some(true));
        assert_eq!(remote.tiles, level.maps["wall"].tiles);
    }
}
