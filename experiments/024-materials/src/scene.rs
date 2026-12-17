//! The study's puzzle: a basin, a cloth strip, soil and a seed, plus the
//! controls that should keep the seed dry.

use crate::contacts::{ContactRules, Contacts};
use crate::geometry::Obb;
use crate::grid::Grid;
use crate::sparse::{Flow, Material};
use glam::Vec2;

pub const DT: f64 = 1.0 / 60.0;
/// The seed must sprout by this tick: 60 simulated seconds.
pub const DEADLINE: u32 = 3_600;
pub const WORLD: Vec2 = Vec2::new(16.0, 8.0);
pub const CLOTH_SEGMENTS: usize = 8;

pub const RESERVOIR: Material = Material {
    reservoir: true,
    ..Material::new(1.0, 1.0)
};
pub const CLOTH: Material = Material::new(1.0, 1.0);
pub const HYDROPHOBIC: Material = Material::new(1.0, 0.0);
pub const SOIL: Material = Material::new(1.0, 1.0);
pub const SEED: Material = Material {
    threshold: 0.5,
    dwell: 120,
    ..Material::new(1.0, 1.0)
};

#[derive(Debug, Clone)]
pub struct Body {
    pub name: String,
    pub id: u32,
    pub shape: Obb,
    pub material: Material,
}

#[derive(Debug, Clone, Default)]
pub struct Scene {
    pub bodies: Vec<Body>,
}

/// What a control changes about the canonical scene.
#[derive(Debug, Clone, Copy, Default)]
pub struct Variant {
    pub hydrophobic: bool,
    /// Gap opened in the middle of the strip, in units.
    pub split: f32,
    /// Degrees the whole scene is turned about the world centre.
    pub rotate: f32,
    /// Lift the strip clear at this tick.
    pub lift_at: Option<u32>,
    pub evaporation: f64,
}

impl Scene {
    /// Basin on the left, soil on the right, eight 1 x 0.5 cloth segments
    /// on top: the first rests on the basin, the last on the soil beside the
    /// seed. Nothing else touches.
    pub fn puzzle(v: Variant) -> Self {
        let mut bodies = Vec::new();
        let mut add = |name: String, min: Vec2, max: Vec2, material: Material| {
            let id = bodies.len() as u32;
            bodies.push(Body {
                name,
                id,
                shape: Obb::from_corners(min, max),
                material: Material {
                    evaporation: if material.reservoir {
                        0.0
                    } else {
                        v.evaporation
                    },
                    ..material
                },
            });
        };
        add(
            "basin".into(),
            Vec2::new(0.5, 1.0),
            Vec2::new(2.5, 3.0),
            RESERVOIR,
        );
        let cloth = if v.hydrophobic { HYDROPHOBIC } else { CLOTH };
        for i in 0..CLOTH_SEGMENTS {
            let shift = if i >= CLOTH_SEGMENTS / 2 {
                v.split
            } else {
                0.0
            };
            let x = 2.0 + i as f32 + shift;
            add(
                format!("cloth{i}"),
                Vec2::new(x, 3.0),
                Vec2::new(x + 1.0, 3.5),
                cloth,
            );
        }
        let end = 2.0 + CLOTH_SEGMENTS as f32 + v.split;
        add(
            "soil".into(),
            Vec2::new(end - 0.5, 1.0),
            Vec2::new(end + 3.5, 3.0),
            SOIL,
        );
        add(
            "seed".into(),
            Vec2::new(end, 3.0),
            Vec2::new(end + 0.5, 3.5),
            SEED,
        );
        let mut scene = Self { bodies };
        if v.rotate != 0.0 {
            scene.rotate(v.rotate.to_radians());
        }
        scene
    }

    pub fn rotate(&mut self, angle: f32) {
        let pivot = WORLD * 0.5;
        for b in &mut self.bodies {
            b.shape = b.shape.rotated_about(pivot, angle);
        }
    }

    pub fn index(&self, name: &str) -> usize {
        self.bodies.iter().position(|b| b.name == name).unwrap()
    }

    pub fn shapes(&self) -> Vec<Obb> {
        self.bodies.iter().map(|b| b.shape).collect()
    }

    pub fn ids(&self) -> Vec<u32> {
        self.bodies.iter().map(|b| b.id).collect()
    }

    pub fn materials(&self) -> Vec<Material> {
        self.bodies.iter().map(|b| b.material).collect()
    }

    /// Moves the strip up by two units, clear of basin, soil and seed.
    pub fn lift_cloth(&mut self, angle: f32) {
        let up = Vec2::from_angle(angle).rotate(Vec2::new(0.0, 2.0));
        for b in &mut self.bodies {
            if b.name.starts_with("cloth") {
                b.shape = b.shape.translated(up);
            }
        }
    }
}

/// What a run saw.
#[derive(Debug, Clone, Default)]
pub struct Outcome {
    pub sprout_tick: Option<u32>,
    pub max_imbalance: f64,
    /// Seed head every 100 ticks.
    pub seed_trace: Vec<f64>,
    /// Furthest cloth segment past 5% head, per tick. Never shrinks on a
    /// monotonic front.
    pub front_monotonic: bool,
    pub edges: usize,
}

/// Runs the sparse solver to `ticks`.
pub fn run_sparse(v: Variant, rules: ContactRules, ticks: u32) -> Outcome {
    let mut scene = Scene::puzzle(v);
    let seed = scene.index("seed");
    let cloth0 = scene.index("cloth0");
    let mut flow = Flow::new(scene.materials());
    let mut contacts = Contacts::default();
    let (mut shapes, ids) = (scene.shapes(), scene.ids());
    let wicks = vec![true; shapes.len()];
    let mut out = Outcome {
        front_monotonic: true,
        ..Default::default()
    };
    let mut front = 0;
    for tick in 1..=ticks {
        if v.lift_at == Some(tick) {
            scene.lift_cloth(v.rotate.to_radians());
            shapes = scene.shapes();
        }
        contacts.update(&shapes, &ids, &wicks, rules);
        if tick == 1 {
            out.edges = contacts.edges().len();
        }
        flow.step(contacts.edges(), DT);
        if out.sprout_tick.is_none() && flow.sprouted_now.contains(&(seed as u32)) {
            out.sprout_tick = Some(tick);
        }
        if v.lift_at.is_none() {
            let reach = (0..CLOTH_SEGMENTS)
                .filter(|i| flow.nodes[cloth0 + i].head() > 0.05)
                .max()
                .map_or(0, |i| i + 1);
            if reach < front {
                out.front_monotonic = false;
            }
            front = reach;
        }
        if tick % 100 == 0 {
            out.max_imbalance = out.max_imbalance.max(flow.imbalance().abs());
            out.seed_trace.push(flow.nodes[seed].head());
        }
    }
    out
}

/// Runs the grid solver to `ticks` with the same sprout rule on the seed's
/// mean head.
pub fn run_grid(v: Variant, cell: f32, ticks: u32) -> (Outcome, usize) {
    let mut scene = Scene::puzzle(v);
    let seed = scene.index("seed") as u32;
    let margin = Vec2::splat(4.0);
    let mut grid = Grid::rasterise(
        &scene.shapes(),
        &scene.materials(),
        -margin,
        WORLD + margin * 2.0,
        cell,
    );
    let mut out = Outcome::default();
    let mut wet = 0;
    for tick in 1..=ticks {
        if v.lift_at == Some(tick) {
            // A grid has no bodies to lift: rebuild it with the strip moved
            // and carry the moisture across by cell.
            scene.lift_cloth(v.rotate.to_radians());
            let mut lifted = Grid::rasterise(
                &scene.shapes(),
                &scene.materials(),
                -margin,
                WORLD + margin * 2.0,
                cell,
            );
            lifted.carry_from(&grid);
            grid = lifted;
        }
        grid.step(DT);
        if grid.head_of(seed) >= SEED.threshold {
            wet += 1;
            if wet >= SEED.dwell && out.sprout_tick.is_none() {
                out.sprout_tick = Some(tick);
            }
        } else {
            wet = 0;
        }
        if tick % 100 == 0 {
            out.max_imbalance = out.max_imbalance.max(grid.imbalance().abs());
            out.seed_trace.push(grid.head_of(seed));
        }
    }
    let cells = grid.cells();
    (out, cells)
}
