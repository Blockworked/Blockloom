//! An example taken from the project's own world as it is built, edits by
//! hand included: the ground somebody would walk on, what stands on it and
//! which stamps were set down where.

use super::evidence::{Evidence, Shown, Stamped};
use super::land::{Land, MAX_SIDE, Mark, Spot, WATER};
use super::placing;
use crate::World;
use crate::graphgen::prefab::Prefab;
use crate::grid::Block;
use crate::registry::Layer;
use crate::worldgen::seed32;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// Tags a creator marks growing things with.
const GROWING: [&str; 9] = [
    "leaves",
    "log",
    "logs",
    "wood",
    "plant",
    "plants",
    "flower",
    "crop",
    "decoration",
];
/// Cells looked at under and over the ground for stamps.
const ROOM: i32 = 40;
/// How far down the layers under the ground are read.
const DEEP: i32 = 14;

/// The part of the world to look at, and how.
pub struct Wish {
    /// First and last column.
    pub area: [[i32; 2]; 2],
    pub every: i32,
    /// Blocks that stand on the land rather than being part of it; empty
    /// to have them worked out.
    pub things: Vec<String>,
    pub stamps: Vec<(String, Arc<Prefab>)>,
    pub note: String,
}

/// What a column shows somebody looking down, props looked through.
#[derive(Clone, Copy, Default)]
struct Column {
    top: Option<i32>,
    block: Block,
    /// The top of the water over it.
    water: Option<i32>,
}

struct Cells {
    lo: [i32; 3],
    size: [usize; 3],
    blocks: Vec<Block>,
}

impl Cells {
    fn read(world: &World, lo: [i32; 3], hi: [i32; 3]) -> Cells {
        let size = [0, 1, 2].map(|a| (hi[a] - lo[a] + 1).max(0) as usize);
        let mut blocks = Vec::with_capacity(size.iter().product());
        for z in lo[2]..=hi[2] {
            for x in lo[0]..=hi[0] {
                for y in lo[1]..=hi[1] {
                    blocks.push(world.grid.get([x, y, z]));
                }
            }
        }
        Cells { lo, size, blocks }
    }

    fn get(&self, c: [i32; 3]) -> Block {
        let at = [0, 1, 2].map(|a| (c[a] - self.lo[a]) as usize);
        if (0..3).any(|a| c[a] < self.lo[a] || at[a] >= self.size[a]) {
            return 0;
        }
        self.blocks[(at[2] * self.size[0] + at[0]) * self.size[1] + at[1]]
    }
}

/// The commonest of `seen`, the first in order where several tie.
fn commonest<T: Ord + Clone>(seen: impl Iterator<Item = T>) -> Option<T> {
    let mut count: BTreeMap<T, usize> = BTreeMap::new();
    for v in seen {
        *count.entry(v).or_default() += 1;
    }
    let most = count.values().copied().max()?;
    count.into_iter().find(|(_, n)| *n == most).map(|(v, _)| v)
}

/// Takes `wish` from `world`, which must be built already.
pub fn take(world: &World, wish: &Wish) -> Result<Evidence, String> {
    let (bottom, top) = world.grid.play_bounds();
    let lo = [0, 1].map(|a| wish.area[0][a].max(bottom[a * 2]));
    let hi = [0, 1].map(|a| wish.area[1][a].min(top[a * 2] - 1));
    let every = wish.every.clamp(1, 64);
    let size =
        [0, 1].map(|a| (i64::from(hi[a]) - i64::from(lo[a]) + 1).div_euclid(i64::from(every)));
    if size.iter().any(|n| *n < 16 || *n > MAX_SIDE as i64) {
        return Err(format!(
            "that part of the world is {} by {} columns read every {every}: choose 16 to {MAX_SIDE} on each side, inside X {} to {} and Z {} to {}",
            hi[0] - lo[0] + 1,
            hi[1] - lo[1] + 1,
            bottom[0],
            top[0] - 1,
            bottom[2],
            top[2] - 1
        ));
    }
    let size = size.map(|n| n as usize);
    let name = |b: Block| -> String {
        world
            .registry
            .get(b)
            .map(|d| d.type_name.clone())
            .or_else(|| world.palette.get(b).map(|m| m.name.clone()))
            .unwrap_or_else(|| format!("block {b}"))
    };
    let flows = |b: Block| world.registry.get(b).is_some_and(|d| d.fluid.is_some());
    let mut assumed = Vec::new();

    let mut things: BTreeSet<Block> = BTreeSet::new();
    if wish.things.is_empty() {
        let end = hi;
        if let Some(graph) = world.grid.graph() {
            // The graph says itself what it stands on its land.
            let within = [bottom[1], top[1]];
            for s in graph.stands(seed32(world.seed), lo, end, within) {
                things.insert(s.foot);
                things.extend(s.crown.map(|c| c.0));
            }
        }
        for id in world.registry.ids() {
            let Some(d) = world.registry.get(id) else {
                continue;
            };
            let grows = d.tags.iter().any(|t| GROWING.contains(&t.as_str()));
            if d.fluid.is_none() && (!d.collide || d.layer == Layer::Cutout || grows) {
                things.insert(id);
            }
        }
        for word in ["wood", "leaves"] {
            things.extend(world.registry.state_id(word).ok());
        }
        things.remove(&0);
    } else {
        for word in &wish.things {
            let want = world.registry.state_id(word)?;
            let kind = name(want);
            things.extend(
                world
                    .registry
                    .ids()
                    .into_iter()
                    .filter(|b| name(*b) == kind),
            );
            things.insert(want);
        }
    }

    // Tops first, then one block of cells around them for everything else.
    let mut tops = Vec::with_capacity(size[0] * size[1]);
    for z in 0..size[1] as i32 {
        for x in 0..size[0] as i32 {
            tops.push(world.grid.height_at(lo[0] + x * every, lo[1] + z * every));
        }
    }
    let known: Vec<i32> = tops.iter().flatten().copied().collect();
    let (Some(least), Some(most)) = (known.iter().min(), known.iter().max()) else {
        return Err("there is no land in that part of the world".into());
    };
    let least = (least - ROOM).max(bottom[1]);
    let most = (most + 2).min(top[1] - 1);
    let look = |x: i32, z: i32, at: &dyn Fn([i32; 3]) -> Block, from: Option<i32>| -> Column {
        let mut column = Column::default();
        let Some(mut y) = from else { return column };
        while y >= bottom[1] {
            let b = at([x, y, z]);
            if b == 0 || things.contains(&b) {
            } else if flows(b) {
                column.water = column.water.or(Some(y));
            } else {
                column.top = Some(y);
                column.block = b;
                return column;
            }
            y -= 1;
        }
        column.water = None;
        column
    };

    let mut stamps = Vec::new();
    let mut hidden: BTreeSet<[i32; 2]> = BTreeSet::new();
    let dense = every == 1 && (most - least) <= 512;
    let cells = dense.then(|| Cells::read(world, [lo[0], least, lo[1]], [hi[0], most, hi[1]]));
    if !wish.stamps.is_empty() && cells.is_none() {
        return Err("stamps are looked for block by block: read every 1 to find them".into());
    }
    if let Some(cells) = &cells {
        for (path, prefab) in &wish.stamps {
            let found = placing::find(prefab, [lo[0], least, lo[1]], [hi[0], most, hi[1]], &|c| {
                cells.get(c)
            });
            for (at, turn) in found {
                for (c, b) in prefab.turned(turn).unwrap_or_default() {
                    if b != 0 {
                        hidden.insert([at[0] + c[0], at[2] + c[2]]);
                    }
                }
                stamps.push(Stamped {
                    stamp: path.clone(),
                    at,
                    turn,
                });
            }
        }
    }

    let read = |c: [i32; 3]| match &cells {
        Some(cells) if c[1] >= least => cells.get(c),
        _ => world.grid.get(c),
    };
    let mut names: Vec<String> = Vec::new();
    let mut index = |name: String| -> u16 {
        let n = names.iter().position(|n| *n == name).unwrap_or_else(|| {
            names.push(name);
            names.len() - 1
        });
        n as u16
    };
    let mut spots = Vec::with_capacity(tops.len());
    let mut columns = Vec::with_capacity(tops.len());
    let mut wet = Vec::new();
    for (n, from) in tops.iter().enumerate() {
        let (x, z) = ((n % size[0]) as i32 * every, (n / size[0]) as i32 * every);
        let at = [lo[0] + x, lo[1] + z];
        let c = if hidden.contains(&at) {
            Column::default()
        } else {
            look(at[0], at[1], &read, *from)
        };
        if let Some(w) = c.water {
            wet.push(name(read([at[0], w, at[1]])));
        }
        spots.push(match c.top {
            None => Spot::default(),
            Some(top) => Spot {
                height: Some(f64::from(top)),
                cover: Some(index(match c.water {
                    Some(_) => WATER.to_string(),
                    None => name(c.block),
                })),
                water: c.water.map(f64::from),
            },
        });
        columns.push(c);
    }

    // Layers under each kind of ground, and what lies under those.
    let mut layers: BTreeMap<String, Vec<(String, i32)>> = BTreeMap::new();
    let mut rock = Vec::new();
    for (n, c) in columns.iter().enumerate().step_by(7) {
        let (Some(top), None) = (c.top, c.water) else {
            continue;
        };
        let (x, z) = (
            lo[0] + (n % size[0]) as i32 * every,
            lo[1] + (n / size[0]) as i32 * every,
        );
        let under = read([x, top - 1, z]);
        if under == 0 || top - DEEP < bottom[1] {
            continue;
        }
        let run = (1..DEEP)
            .take_while(|d| read([x, top - d, z]) == under)
            .count() as i32;
        layers
            .entry(name(c.block))
            .or_default()
            .push((name(under), run));
        rock.push(name(read([x, top - DEEP, z])));
    }
    let rock = commonest(rock.into_iter().filter(|r| r != "block 0"));
    let soil: BTreeMap<String, (String, i32)> = layers
        .into_iter()
        .filter_map(|(ground, seen)| {
            let (under, n) = commonest(seen.into_iter())?;
            // Straight onto the rock is no layer at all.
            (Some(&under) != rock.as_ref()).then_some((ground, (under, n)))
        })
        .collect();

    // What stands on the ground: a run of cells of one thing that touch at
    // the foot counts once.
    let marks = cells.is_some().then(|| {
        let mut marks: BTreeMap<String, Mark> = BTreeMap::new();
        let mut taken: BTreeSet<[i32; 2]> = BTreeSet::new();
        let ground = |x: i32, z: i32| -> Option<i32> {
            let at = [x - lo[0], z - lo[1]];
            if (0..2).any(|a| at[a] < 0 || at[a] >= size[a] as i32) {
                return None;
            }
            let c = &columns[at[1] as usize * size[0] + at[0] as usize];
            c.top.filter(|_| c.water.is_none())
        };
        let foot = |x: i32, z: i32| -> Option<(i32, Block)> {
            let y = ground(x, z)? + 1;
            let b = read([x, y, z]);
            things.contains(&b).then_some((y, b))
        };
        for z in lo[1]..lo[1] + size[1] as i32 {
            for x in lo[0]..lo[0] + size[0] as i32 {
                let Some((y, b)) = foot(x, z).filter(|_| !taken.contains(&[x, z])) else {
                    continue;
                };
                let mut open = vec![[x, z]];
                taken.insert([x, z]);
                while let Some([x, z]) = open.pop() {
                    for near in [[x + 1, z], [x - 1, z], [x, z + 1], [x, z - 1]] {
                        if foot(near[0], near[1]).is_some_and(|(_, o)| o == b) && taken.insert(near)
                        {
                            open.push(near);
                        }
                    }
                }
                let tall = (0..48).take_while(|d| read([x, y + d, z]) == b).count() as i32;
                let cap = read([x, y + tall, z]);
                let crown = (cap != b && things.contains(&cap)).then(|| {
                    let far = |dx: i32, dz: i32| {
                        (-2..=1)
                            .map(|dy| {
                                (1..=8)
                                    .take_while(|d| {
                                        read([x + dx * d, y + tall + dy, z + dz * d]) == cap
                                    })
                                    .count() as i32
                            })
                            .max()
                            .unwrap_or(0)
                    };
                    // Two crowns may touch: the shortest way out is this one's.
                    let r = [far(1, 0), far(-1, 0), far(0, 1), far(0, -1)];
                    (cap, r.into_iter().min().unwrap_or(1).max(1))
                });
                let mark = marks.entry(name(b)).or_insert_with(|| Mark {
                    tall: (tall, tall),
                    ..Mark::default()
                });
                mark.at.push([x, y, z]);
                mark.tall = (mark.tall.0.min(tall), mark.tall.1.max(tall));
                if let Some((cap, r)) = crown {
                    let old = mark.crown.take().map_or(0, |c| c.1);
                    mark.crown = Some((name(cap), old.max(r)));
                }
            }
        }
        // Low leaves that touch a slope are a tree's, not bushes.
        let crowns: BTreeSet<String> = marks
            .values()
            .filter_map(|m| m.crown.as_ref().map(|c| c.0.clone()))
            .collect();
        marks.retain(|name, _| !crowns.contains(name));
        marks
    });
    if marks.is_none() {
        assumed.push("props were not looked for: read every 1 to count them".into());
    }
    if wish.things.is_empty() {
        let mut seen: Vec<String> = marks
            .iter()
            .flatten()
            .flat_map(|(n, m)| {
                std::iter::once(n.clone()).chain(m.crown.as_ref().map(|c| c.0.clone()))
            })
            .collect();
        seen.sort();
        seen.dedup();
        if !seen.is_empty() {
            assumed.push(format!(
                "what stands on the land and isn't part of it: {}",
                seen.join(", ")
            ));
        }
    }
    if !hidden.is_empty() {
        assumed.push(format!(
            "the ground under {} stamp{} is unknown",
            stamps.len(),
            if stamps.len() == 1 { "" } else { "s" }
        ));
    }
    Ok(Evidence {
        source: "world".into(),
        note: wish.note.clone(),
        assumed,
        shown: Shown::Land(Land {
            origin: lo,
            size,
            scale: every,
            level: true,
            names,
            spots,
            marks,
        }),
        soil,
        rock,
        water: commonest(wet.into_iter()),
        stamps,
    })
}
