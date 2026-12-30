//! What the shared reference tools ask of a cube world: its blocks and how
//! they look, an example of it as it stands, and whether somebody on foot
//! gets from one place to another over its real shapes.

use super::capture;
use crate::graphgen::Graph;
use crate::graphgen::prefab::Prefabs;
use crate::grid::{Block, Grid, SECTION};
use crate::walk::Profile;
use blockloom_worldgen::fit::ask::{Wish, World};
use blockloom_worldgen::fit::evidence::Evidence;
use blockloom_worldgen::fit::land::WATER;
use blockloom_worldgen::fit::search::{Ground, Kinds, Place};
use blockloom_worldgen::fit::want::{Cells, Finished, Found, Miss, Trip, dead_end};
use std::collections::BTreeMap;
use std::sync::Arc;

const ROUTE_BUDGET: usize = 300_000;

pub struct Cubes<'a> {
    pub world: &'a crate::World,
    /// A world with the same blocks and nothing in it.
    pub blank: &'a (dyn Fn() -> Result<Grid, String> + Sync),
}

impl World for Cubes<'_> {
    fn seed(&self) -> i64 {
        self.world.seed
    }

    fn graph_file(&self) -> &str {
        &self.world.settings.worldgen_file
    }

    fn resolve(&self, name: &str) -> Result<Block, String> {
        self.world.registry.state_id(name)
    }

    fn kinds(&self) -> Kinds {
        let (registry, palette) = (&self.world.registry, &self.world.palette);
        let top = registry.ids().into_iter().max().unwrap_or(0) as usize;
        let count = top.max(usize::from(palette.len())) + 1;
        Kinds::cubes(
            (0..count)
                .map(|id| {
                    let id = id as Block;
                    let def = registry.get(id);
                    let name = def
                        .map(|d| d.type_name.clone())
                        .or_else(|| palette.get(id).map(|m| m.name.clone()))
                        .unwrap_or_default();
                    let water = def.is_none() && name == WATER;
                    (name, water || def.is_some_and(|d| d.fluid.is_some()))
                })
                .collect(),
        )
    }

    fn colours(&self) -> BTreeMap<String, [u8; 3]> {
        let mut of = BTreeMap::new();
        for id in 1..self.world.palette.len().max(1) {
            let id = id as Block;
            if let Some(m) = self.world.palette.get(id) {
                let name = self
                    .world
                    .registry
                    .get(id)
                    .map_or_else(|| m.name.clone(), |d| d.type_name.clone());
                of.entry(name)
                    .or_insert_with(|| crate::graph_preview::srgb(m.color));
            }
        }
        of
    }

    fn within(&self) -> [i32; 2] {
        let (lo, hi) = self.world.grid.play_bounds();
        // An endless world is looked at where land can be, not end to end.
        [lo[1].max(-2048), hi[1].min(4096)]
    }

    fn take(&self, wish: &Wish) -> Result<Evidence, String> {
        capture::take(self.world, wish)
    }

    fn compile(&self, text: &str, prefabs: &Prefabs) -> Result<Graph, String> {
        self.world.compile_graph(text, self.world.seed, prefabs)
    }

    fn finish<'a>(
        &'a self,
        _: &str,
        graph: Graph,
        seed: i64,
        place: &'a Place<'a>,
    ) -> Result<Box<dyn Finished + 'a>, String> {
        Ok(Box::new(Cells {
            graph: Arc::new(graph),
            seed,
            place,
            walk: Box::new(|graph, seed, trip| walk(self.blank, Arc::clone(graph), seed, trip)),
        }))
    }
}

/// Walks `trip` over the cells `graph` makes, props and structures too.
pub fn walk(
    blank: &(dyn Fn() -> Result<Grid, String> + Sync),
    graph: Arc<Graph>,
    seed: i64,
    trip: &Trip,
) -> Found {
    let mut grid = blank().map_err(Miss::Untold)?;
    grid.stream("graph", seed);
    grid.set_graph(graph);
    let profile = &Profile {
        height: trip.gait.height,
        step: trip.gait.step,
        drop: trip.gait.drop,
    };
    let [lo, hi] = trip.area;
    let page = |c: i32| c.div_euclid(SECTION);
    let (bottom, top) = grid.play_bounds();
    let y = [
        (trip.heights[0] - 8).clamp(bottom[1], top[1] - 1),
        (trip.heights[1] + 24).clamp(bottom[1], top[1] - 1),
    ];
    for px in page(lo[0].max(bottom[0]))..=page(hi[0].min(top[0] - 1)) {
        for pz in page(lo[1].max(bottom[2]))..=page(hi[1].min(top[2] - 1)) {
            for py in page(y[0])..=page(y[1]) {
                grid.load_page([px, py, pz]);
            }
        }
    }
    // Where somebody put down there would stand: on top of whatever prop
    // or structure took the spot.
    let feet = |p: [i32; 2]| {
        (y[0]..=y[1])
            .rev()
            .map(|y| [p[0], y, p[1]])
            .find(|c| profile.stands(&grid, *c))
    };
    let (Some(a), Some(b)) = (feet(trip.ends[0]), feet(trip.ends[1])) else {
        return Err(Miss::Failed("nobody could stand at one of its ends".into()));
    };
    let way = crate::route::cells(&grid, profile, a, b, ROUTE_BUDGET);
    if way.reached {
        return Ok(());
    }
    if way.expanded >= ROUTE_BUDGET {
        return Err(Miss::Untold("the way was too long to search".into()));
    }
    Err(dead_end(
        way.path.last().copied().unwrap_or(a),
        Ground::CUBES,
    ))
}
