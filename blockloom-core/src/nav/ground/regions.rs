//! Each tile's floors sorted into regions, for looking far without looking at
//! every column. A region is floor of one tile where every place can be walked
//! to from every other, and its exits are every move out of it. So there is a
//! way over the ground exactly when there is one over the regions.

use super::*;
use crate::nav::search::Zone;

/// What no walker on this ground may cross on its own.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Closed {
    /// Moving decks, by owner number.
    pub decks: Vec<u16>,
    pub shut: Vec<Zone>,
}

/// One region: its tile, and its number there.
pub type Region = (TileKey, u16);

/// From one region of a tile into another, by a drop or not.
type Between = (u16, Region, bool);

/// A way out of a region into the next.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Exit {
    pub from: u16,
    pub to: Region,
    /// Where it lets in.
    pub at: [f32; 3],
    pub drop: bool,
}

/// What sorting a tile takes, in places a search looks at.
const SORT_WORK: usize = 75;

const NONE: u16 = u16::MAX;

#[derive(Debug, Default)]
pub(super) struct Patch {
    /// The region of each of the tile's spots.
    of: Vec<u16>,
    /// Moves out of a region, by spot.
    over: Vec<(u32, Node, bool)>,
    exits: Option<Vec<Exit>>,
    /// Regions beside ground that isn't loaded.
    lost: Vec<u16>,
}

impl Patch {
    fn bytes(&self) -> usize {
        size_of::<(TileKey, Patch)>()
            + self.of.capacity() * 2
            + self.over.capacity() * size_of::<(u32, Node, bool)>()
            + self.exits.as_ref().map_or(0, Vec::capacity) * size_of::<Exit>()
    }
}

/// Numbers the groups of `to` where each can reach all the others (Tarjan's
/// way, without calling itself). `to` holds each one's moves, from `start`.
fn groups(stands: &[bool], start: &[u32], to: &[u16]) -> Vec<u16> {
    let n = stands.len();
    let mut group = vec![NONE; n];
    let (mut met, mut low) = (vec![0u16; n], vec![0u16; n]);
    let (mut open, mut calls): (Vec<u16>, Vec<(u16, u32)>) = (Vec::new(), Vec::new());
    let (mut clock, mut count) = (0, 0);
    for first in (0..n).filter(|i| stands[*i]) {
        if met[first] != 0 {
            continue;
        }
        calls.push((first as u16, start[first]));
        while let Some((at, next)) = calls.last_mut() {
            let i = *at as usize;
            if met[i] == 0 {
                clock += 1;
                (met[i], low[i]) = (clock, clock);
                open.push(*at);
            }
            if *next < start[i + 1] {
                let j = to[*next as usize] as usize;
                *next += 1;
                if met[j] == 0 {
                    calls.push((j as u16, start[j]));
                } else if group[j] == NONE {
                    low[i] = low[i].min(met[j]);
                }
                continue;
            }
            calls.pop();
            if let Some((over, _)) = calls.last() {
                low[*over as usize] = low[*over as usize].min(low[i]);
            }
            if low[i] == met[i] {
                while let Some(j) = open.pop() {
                    group[j as usize] = count;
                    if j as usize == i {
                        break;
                    }
                }
                count += 1;
            }
        }
    }
    group
}

impl Ground {
    pub fn closed(&self) -> &Closed {
        &self.closed
    }

    /// Says what is closed now. Regions a change reaches are sorted again.
    pub fn close(&mut self, closed: Closed) {
        if self.closed == closed {
            return;
        }
        self.revision += 1;
        let mut gone: Vec<TileKey> = Vec::new();
        if self.closed.decks != closed.decks {
            gone.extend(self.patches.keys());
        } else {
            let changed = |a: &[Zone], b: &[Zone]| -> Vec<Zone> {
                a.iter().filter(|zone| !b.contains(zone)).copied().collect()
            };
            let mut zones = changed(&closed.shut, &self.closed.shut);
            zones.extend(changed(&self.closed.shut, &closed.shut));
            for zone in zones {
                let lo = tile_of(self.column_at(zone.lo[0], zone.lo[2]));
                let hi = tile_of(self.column_at(zone.hi[0], zone.hi[2]));
                let near = |k: &&TileKey| (0..2).all(|a| (lo[a] - 1..=hi[a] + 1).contains(&k[a]));
                gone.extend(self.patches.keys().filter(near));
            }
        }
        for key in gone {
            self.patches.remove(&key);
            self.shuffled.insert(key, self.revision);
        }
        self.closed = closed;
    }

    pub(super) fn unpatch(&mut self, [x, z]: TileKey) {
        for dx in -1..=1 {
            for dz in -1..=1 {
                self.patches.remove(&[x + dx, z + dz]);
            }
        }
    }

    pub(super) fn patch_bytes(&self) -> usize {
        self.patches.values().map(Patch::bytes).sum()
    }

    fn allowed(&self, node: Node, spot: &Spot) -> bool {
        if !spot.fits() || spot.owner != 0 && self.closed.decks.contains(&spot.owner) {
            return false;
        }
        let [x, z] = self.middle(node.column);
        !self
            .closed
            .shut
            .iter()
            .any(|zone| zone.holds([x, spot.y, z]))
    }

    fn index(&self, node: Node) -> Option<usize> {
        let tile = self.tiles.get(&tile_of(node.column)).filter(|t| t.known)?;
        let [x, z] = node.column.map(|v| v.rem_euclid(TILE) as usize);
        Some(tile.start[z * TILE as usize + x] as usize + node.floor as usize)
    }

    /// Sorts a tile's floors into regions if they aren't. `false` when its
    /// ground isn't loaded.
    fn sort(&mut self, key: TileKey, survey: &mut impl Survey) -> bool {
        if !self.load(key, survey) {
            return false;
        }
        if self.patches.contains_key(&key) {
            return true;
        }
        if self.patches.len() >= self.keep.max(16) * 2 {
            self.patches.clear();
        }
        self.sorted += 1;
        self.work += SORT_WORK;
        let first = key.map(|v| v * TILE);
        // A copy to read from, since asking the map for each is most of the
        // work.
        let tile = &self.tiles[&key];
        let (begins, spots) = (tile.start.clone(), tile.spots.clone());
        let of_column = |[x, z]: [i32; 2]| {
            let i = (z * TILE + x) as usize;
            begins[i] as usize..begins[i + 1] as usize
        };
        let mut nodes: Vec<Node> = Vec::with_capacity(spots.len());
        for i in 0..TILE * TILE {
            let at = [i % TILE, i / TILE];
            let column = [first[0] + at[0], first[1] + at[1]];
            let floors = of_column(at).len() as u16;
            nodes.extend((0..floors).map(|floor| Node { column, floor }));
        }
        // Numbers have to fit; nothing real comes near.
        nodes.truncate(NONE as usize - 1);
        let stands: Vec<bool> = nodes
            .iter()
            .zip(&spots)
            .map(|(node, spot)| self.allowed(*node, spot))
            .collect();
        let mut over: Vec<(u32, Node, bool)> = Vec::new();
        let mut inside: Vec<(u32, u16, Node)> = Vec::new();
        let mut lost: Vec<u16> = Vec::new();
        let mut start = vec![0u32; nodes.len() + 1];
        let mut next: Vec<(Node, Spot, bool)> = Vec::new();
        for (i, node) in nodes.iter().enumerate() {
            start[i] = inside.len() as u32;
            if !stands[i] {
                continue;
            }
            // Most steps are to the floor beside it in the same tile.
            let here = [node.column[0] - first[0], node.column[1] - first[1]];
            let mut left = [[0; 2]; 8];
            let mut ways = 0;
            for d in AROUND {
                let at = [here[0] + d[0], here[1] + d[1]];
                if at.iter().all(|v| (0..TILE).contains(v)) {
                    let apart = self.apart(d);
                    let floors = of_column(at);
                    if let Some(floor) = spots[floors.clone()]
                        .iter()
                        .position(|s| self.steps(&spots[i], s, apart))
                    {
                        let j = floors.start + floor;
                        if j < nodes.len() && stands[j] {
                            inside.push((i as u32, j as u16, nodes[j]));
                        }
                        continue;
                    }
                }
                left[ways] = d;
                ways += 1;
            }
            next.clear();
            let mut beside = false;
            self.moves_to(
                *node,
                left[..ways].iter().copied(),
                survey,
                |to, spot, how, _| next.push((to, spot, how == Move::Drop)),
                |_| beside = true,
            );
            if beside {
                lost.push(i as u16);
            }
            for (to, spot, drop) in &next {
                if !self.allowed(*to, spot) {
                    continue;
                }
                if *drop || tile_of(to.column) != key {
                    over.push((i as u32, *to, *drop));
                } else {
                    let at = [to.column[0] - first[0], to.column[1] - first[1]];
                    let j = of_column(at).start + to.floor as usize;
                    if j < nodes.len() {
                        inside.push((i as u32, j as u16, *to));
                    }
                }
            }
        }
        start[nodes.len()] = inside.len() as u32;
        let to: Vec<u16> = inside.iter().map(|(_, j, _)| *j).collect();
        let of = groups(&stands, &start, &to);
        // Some hops go one way only.
        over.extend(
            inside
                .iter()
                .filter(|(i, j, _)| of[*i as usize] != of[*j as usize])
                .map(|(i, _, to)| (*i, *to, false)),
        );
        let mut lost: Vec<u16> = lost.into_iter().map(|i| of[i as usize]).collect();
        lost.sort_unstable();
        lost.dedup();
        self.patches.insert(
            key,
            Patch {
                of,
                over,
                exits: None,
                lost,
            },
        );
        true
    }

    /// The region a floor is in. `None` where nobody may stand.
    pub fn region(&mut self, node: Node, survey: &mut impl Survey) -> Option<Region> {
        let key = tile_of(node.column);
        if !self.sort(key, survey) {
            return None;
        }
        let i = self.index(node)?;
        let region = *self.patches.get(&key)?.of.get(i)?;
        (region != NONE).then_some((key, region))
    }

    /// Every way out of `region`, and whether it borders ground that isn't
    /// loaded.
    pub fn exits(
        &mut self,
        (key, region): Region,
        survey: &mut impl Survey,
        out: &mut Vec<Exit>,
    ) -> bool {
        if !self.sort(key, survey) {
            return true;
        }
        if self.patches[&key].exits.is_none() {
            let over = std::mem::take(&mut self.patches.get_mut(&key).expect("sorted").over);
            // Every crossing between the same two regions counts as one, at
            // the place nearest their middle.
            let mut groups: Vec<(Between, Vec<[f32; 3]>)> = Vec::new();
            for (i, to, drop) in over {
                let Some(into) = self.region(to, survey) else {
                    continue;
                };
                let from = self.patches[&key].of[i as usize];
                let Some(spot) = self.spot(to).copied() else {
                    continue;
                };
                let at = self.place(to.column, &spot);
                let group = (from, into, drop);
                match groups.iter_mut().find(|(g, _)| *g == group) {
                    Some((_, all)) => all.push(at),
                    None => groups.push((group, vec![at])),
                }
            }
            let exits = groups
                .into_iter()
                .map(|((from, to, drop), all)| {
                    let n = all.len() as f32;
                    let middle = [0, 1, 2].map(|a| all.iter().map(|at| at[a]).sum::<f32>() / n);
                    let off =
                        |at: &[f32; 3]| (0..3).map(|a| (at[a] - middle[a]).powi(2)).sum::<f32>();
                    let at = all
                        .iter()
                        .copied()
                        .min_by(|a, b| off(a).total_cmp(&off(b)))
                        .expect("a group has one");
                    Exit { from, to, at, drop }
                })
                .collect();
            if let Some(patch) = self.patches.get_mut(&key) {
                patch.exits = Some(exits);
            }
        }
        let Some(patch) = self.patches.get(&key) else {
            return true;
        };
        out.extend(
            patch
                .exits
                .iter()
                .flatten()
                .filter(|exit| exit.from == region),
        );
        patch.lost.contains(&region)
    }

    /// Every floor within `reach` of a place on the plane where `there` holds,
    /// nearest first. `false` when some of the ground isn't loaded.
    pub fn around(
        &mut self,
        at: [f32; 2],
        reach: f32,
        survey: &mut impl Survey,
        there: impl Fn([f32; 3]) -> bool,
        out: &mut Vec<(f32, Node)>,
    ) -> bool {
        let lo = self.column_at(at[0] - reach - self.cell, at[1] - reach - self.cell);
        let hi = self.column_at(at[0] + reach + self.cell, at[1] + reach + self.cell);
        let mut known = true;
        for x in lo[0]..=hi[0] {
            for z in lo[1]..=hi[1] {
                let column = [x, z];
                if !self.load(tile_of(column), survey) {
                    known = false;
                    continue;
                }
                for (floor, spot) in self.floors(column).iter().enumerate() {
                    let place = self.place(column, spot);
                    let off = (place[0] - at[0]).hypot(place[2] - at[1]);
                    if spot.fits() && off <= reach && there(place) {
                        let node = Node {
                            column,
                            floor: floor as u16,
                        };
                        out.push((off, node));
                    }
                }
            }
        }
        out.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        known
    }
}
