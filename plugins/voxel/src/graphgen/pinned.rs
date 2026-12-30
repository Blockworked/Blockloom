//! Worlds that were already made must come out the same for good: their ids,
//! pages, far columns, ground and what stands on it, from `tests/worlds`.
//! Run with `PIN=1` to write the file again, which only a deliberate change
//! of `EVALUATOR` calls for.

use super::prefab::{Prefab, Prefabs};
use super::{Graph, parse_with, tests::blocks};
use std::fmt::Write;
use std::sync::Arc;

const PINS: &str = include_str!("../../tests/worlds/pins.txt");
const SEEDS: [i64; 3] = [1, 482_113, -7_452_109_133];

fn worlds() -> Vec<(&'static str, &'static str)> {
    macro_rules! list {
        ($($name:literal)*) => {
            vec![$(($name, include_str!(concat!("../../tests/worlds/", $name, ".blockgen")))),*]
        };
    }
    let mut out = list!("cut-land" "domains" "dungeon" "every-density" "flat-tree" "hills-and-props"
        "island-over-land" "overlays" "plains" "rolling-hills" "stacked-floors" "towers");
    out.push((
        "survival",
        include_str!("../../samples/mini-survival/assets/worlds/survival.blockgen"),
    ));
    out.push((
        "grove",
        include_str!("../../samples/signed-dock/grove.blockgen"),
    ));
    out.push((
        "columns",
        include_str!("../../samples/shape-games/quarry/assets/worlds/columns.blockgen"),
    ));
    out
}

fn prefabs() -> Prefabs {
    let of = |cells| Arc::new(Prefab::of(cells).unwrap());
    let hut = (0..4)
        .flat_map(|y| [([0, y, 0], 9), ([2, y, 1], 9), ([1, y, 3], 5)])
        .collect();
    let shed = (0..3).map(|x| ([x, x, 0], 4)).collect();
    Prefabs::from([
        ("hut.blockworld".into(), of(hut)),
        ("shed.blockworld".into(), of(shed)),
    ])
}

struct Hash(u64);

impl Hash {
    fn add(&mut self, v: i64) {
        for b in v.to_le_bytes() {
            self.0 = (self.0 ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }

    fn of(all: impl IntoIterator<Item = i64>) -> u64 {
        let mut h = Hash(0xcbf2_9ce4_8422_2325);
        all.into_iter().for_each(|v| h.add(v));
        h.0
    }
}

fn pages(g: &Graph, seed: u32) -> u64 {
    let mut all = Vec::new();
    for page in [
        [0, 0, 0],
        [-1, 0, -1],
        [2, 1, -3],
        [-5, -2, 1],
        [1, -3, 0],
        [0, 3, 0],
        [-4, 2, 2],
    ] {
        let p = g.page(seed, page).unwrap();
        all.extend(p.blocks.iter().map(|b| i64::from(*b)));
        for c in &p.chests {
            all.extend(c.cell.map(i64::from));
            all.extend([c.plan as i64, i64::from(c.index)]);
        }
    }
    Hash::of(all)
}

fn far(g: &Graph, seed: u32) -> u64 {
    let columns = g.columns(seed, [-64, -64], 16, 8, [-40, 140]);
    Hash::of(columns.iter().flat_map(|c| {
        let runs = c.runs.iter();
        runs.flat_map(|r| [r.lo, r.hi, i32::from(r.id)])
            .chain([-1, i32::from(c.foliage)])
            .map(i64::from)
    }))
}

fn ground(g: &Graph, seed: u32) -> u64 {
    let mut all = Vec::new();
    for z in (-80..80).step_by(9) {
        for x in (-80..80).step_by(9) {
            match g.ground(x, z, [-60, 200]) {
                None => all.push(-1),
                Some(at) => {
                    all.extend([at.top, i32::from(at.block), i32::from(at.over), at.deep]);
                }
            }
        }
    }
    for s in g.stands(seed, [-40, -40], [40, 40], [-60, 200]) {
        all.push(s.rule as i32);
        all.extend(s.at);
        all.extend([i32::from(s.on), i32::from(s.foot), s.tall]);
    }
    for p in g.placed([-200, -200], [200, 200], [-60, 200]) {
        all.extend([
            p.rule as i32,
            p.at[0] as i32,
            p.at[1] as i32,
            p.at[2] as i32,
        ]);
        all.push(i32::from(p.turn));
    }
    Hash::of(all.into_iter().map(i64::from))
}

#[test]
fn worlds_that_were_already_made_stay_as_they_are() {
    // Longer names than the tests' own blocks: a sample's go by length.
    let block = |n: &str| blocks(n).or(Ok(n.len() as crate::grid::Block));
    let prefabs = prefabs();
    let mut out = String::new();
    for (name, text) in worlds() {
        for seed in SEEDS {
            let g =
                parse_with(text, seed, &block, &prefabs).unwrap_or_else(|e| panic!("{name}: {e}"));
            let s = seed as u32;
            writeln!(
                out,
                "{name} {seed} id {:016x} pages {:016x} far {:016x} ground {:016x}",
                g.generator_id(),
                pages(&g, s),
                far(&g, s),
                ground(&g, s)
            )
            .unwrap();
        }
    }
    if std::env::var("PIN").is_ok() {
        let at = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/worlds/pins.txt");
        std::fs::write(at, &out).unwrap();
        return;
    }
    for (new, old) in out.lines().zip(PINS.lines()) {
        assert_eq!(new, old);
    }
    assert_eq!(out.lines().count(), PINS.lines().count());
}
