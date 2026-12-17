//! Moisture (`blockloom_core::material_flow`) in the world. Each fixed tick,
//! before the schedulers, every actor with a Moisture component becomes a
//! node; two nodes whose shapes come within the contact margin share an edge;
//! water moves along the edges from wet to dry; and the result is published
//! for the blocks as `MoistureSense`. A node that sprouts fires
//! `Event::Sprouted` the same tick, and `set moisture of` lands here after
//! the blocks have run.
//!
//! A node's shape is its solid colliders, measured exactly, so a strip
//! turned at an angle touches what it touches and not what its bounds reach.
//! An actor with no solid collider stands in as a box the size of its look.
//! Nodes and edges are ordered by a key taken from the actor id, so the
//! result does not depend on the order bodies were spawned or listed in.

use crate::engine::{ActorId, Dimension, Engine, PendingEffects};
use crate::physics_install::PlannedCollider;
use bevy::prelude::*;
use blockloom_core::material_flow::{
    ContactRules, EdgeSet, Flow, MoistureReading, MoistureSense, Node,
};
use blockloom_core::scene::Mode;
use blockloom_core::sense;
use blockloom_core::vm::{Effect, Event};

pub fn register(app: &mut App) {
    app.init_resource::<MoistureWorld>().add_systems(
        FixedUpdate,
        (
            (
                wick_2d.run_if(|d: Res<Dimension>| d.0 == Mode::TwoD),
                wick_3d.run_if(|d: Res<Dimension>| d.0 == Mode::ThreeD),
            )
                .in_set(crate::world::SimulationSet)
                .before(crate::world::step_vm),
            apply_moisture_effects
                .in_set(crate::world::SimulationSet)
                .after(crate::world::apply_common)
                .before(crate::world::clear_effects),
        ),
    );
}

/// `set moisture of`: the actor's moisture as a share of its capacity. One
/// that is not a node is passed over.
fn apply_moisture_effects(
    effects: Res<PendingEffects>,
    engine: NonSend<Engine>,
    mut world: ResMut<MoistureWorld>,
) {
    if !engine.running {
        return;
    }
    for effect in &effects.0 {
        if let Effect::SetMoisture { actor, value } = effect {
            world.set(actor, *value);
        }
    }
}

/// FNV-1a of an actor id: a node's stable key, so hysteresis and edge order
/// survive bodies coming and going.
pub(crate) fn key_of(id: &str) -> u64 {
    id.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// The run's moisture: one node per Moisture actor, in key order.
#[derive(Resource, Default)]
pub struct MoistureWorld {
    ids: Vec<String>,
    keys: Vec<u64>,
    flow: Flow,
    edges: EdgeSet,
    /// Reused each tick.
    candidates: Vec<(u32, u32, f32)>,
}

impl MoistureWorld {
    /// Forgets the run.
    pub fn clear(&mut self) {
        self.ids.clear();
        self.keys.clear();
        self.flow.reset(std::iter::empty());
        self.edges.clear();
    }

    /// Sets `actor`'s moisture to `share` of its capacity, counted as
    /// supplied. Nothing when it is not a node.
    pub fn set(&mut self, actor: &str, share: f32) {
        if let Some(i) = self.position(key_of(actor), actor) {
            let capacity = self.flow.nodes[i].material.capacity;
            let share = if share.is_finite() { share } else { 0.0 };
            self.flow
                .set_moisture(i, f64::from(share.clamp(0.0, 1.0)) * capacity);
        }
    }

    /// The node for `actor`, if it is one.
    #[cfg(test)]
    pub fn node(&self, actor: &str) -> Option<&Node> {
        let key = key_of(actor);
        self.position(key, actor).map(|i| &self.flow.nodes[i])
    }

    /// The edges this tick, as actor id pairs.
    #[cfg(test)]
    pub fn touching(&self) -> impl Iterator<Item = (&str, &str)> {
        self.edges.edges.iter().map(|e| {
            (
                self.ids[e.a as usize].as_str(),
                self.ids[e.b as usize].as_str(),
            )
        })
    }

    /// Water unaccounted for since the node set last changed.
    #[cfg(test)]
    pub fn imbalance(&self) -> f64 {
        self.flow.imbalance()
    }

    fn position(&self, key: u64, id: &str) -> Option<usize> {
        let start = self.keys.partition_point(|k| *k < key);
        (start..self.keys.len())
            .take_while(|i| self.keys[*i] == key)
            .find(|i| self.ids[*i] == id)
    }

    /// Makes the node set match `found` (sorted by key then id), keeping
    /// the water of bodies that stay. Allocates only when the set changes.
    fn sync(&mut self, engine: &Engine, found: &[(u64, &str)], dt: f64) {
        let same = found.len() == self.ids.len()
            && found
                .iter()
                .zip(&self.ids)
                .all(|((_, id), have)| *id == have.as_str());
        if !same {
            let nodes: Vec<Node> = found
                .iter()
                .map(|(key, id)| {
                    // `found` holds only actors with a spec.
                    let spec = engine
                        .actor(id)
                        .and_then(|a| a.components.moisture())
                        .cloned()
                        .unwrap_or_default();
                    let material = spec.material(dt);
                    match self.position(*key, id) {
                        Some(i) => Node {
                            material,
                            ..self.flow.nodes[i]
                        },
                        None => Node::new(material, spec.start_moisture(&material)),
                    }
                })
                .collect();
            self.ids = found.iter().map(|(_, id)| id.to_string()).collect();
            self.keys = found.iter().map(|(key, _)| *key).collect();
            self.flow.reset(nodes);
            self.edges.clear();
            return;
        }
        // Specs can change mid-run (the inspector, a script), so materials
        // are read again each tick; a smaller capacity spills the excess.
        for (node, id) in self.flow.nodes.iter_mut().zip(&self.ids) {
            if let Some(spec) = engine.actor(id).and_then(|a| a.components.moisture()) {
                node.material = spec.material(dt);
                if node.moisture > node.material.capacity {
                    self.flow.evaporated += node.moisture - node.material.capacity;
                    node.moisture = node.material.capacity;
                }
            }
        }
    }

    fn publish(&self) {
        let bodies = self
            .ids
            .iter()
            .zip(&self.flow.nodes)
            .map(|(id, node)| {
                (
                    id.clone(),
                    MoistureReading {
                        head: node.head() as f32,
                        sprouted: node.sprouted,
                    },
                )
            })
            .collect();
        sense::publish_moisture(MoistureSense { bodies });
    }
}

/// The Moisture actors this tick, sorted by key then id.
fn moisture_actors<'a>(
    engine: &Engine,
    actors: impl Iterator<Item = &'a ActorId>,
) -> Vec<(u64, &'a str)> {
    let mut found: Vec<(u64, &str)> = actors
        .filter(|id| {
            engine.has_component(&id.0, "Moisture")
                && engine
                    .actor(&id.0)
                    .and_then(|a| a.components.moisture())
                    .is_some()
        })
        .map(|id| (key_of(&id.0), id.0.as_str()))
        .collect();
    found.sort_unstable();
    found.dedup();
    found
}

/// Candidate pairs by sweeping bounds along x: every pair whose bounds come
/// within `reach` on every axis, with its exact gap from `gap`.
fn sweep<const D: usize>(
    bounds: &mut [(usize, [f32; D], [f32; D])],
    reach: f32,
    mut gap: impl FnMut(usize, usize) -> Option<f32>,
    owner: impl Fn(usize) -> u32,
    out: &mut Vec<(u32, u32, f32)>,
) {
    bounds.sort_unstable_by(|a, b| a.1[0].total_cmp(&b.1[0]).then(a.0.cmp(&b.0)));
    for i in 0..bounds.len() {
        let (pi, lo, hi) = bounds[i];
        for &(pj, lo2, hi2) in &bounds[i + 1..] {
            if lo2[0] > hi[0] + reach {
                break;
            }
            let (a, b) = (owner(pi), owner(pj));
            if a == b || (1..D).any(|k| lo2[k] > hi[k] + reach || lo[k] > hi2[k] + reach) {
                continue;
            }
            if let Some(g) = gap(pi, pj) {
                out.push((a.min(b), a.max(b), g));
            }
        }
    }
}

/// Keeps the closest gap per node pair: bodies with several colliders
/// produce one candidate each part pair.
fn closest(candidates: &mut Vec<(u32, u32, f32)>) {
    candidates.sort_unstable_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)).then(a.2.total_cmp(&b.2)));
    candidates.dedup_by(|later, first| (later.0, later.1) == (first.0, first.1));
}

macro_rules! wick {
    ($name:ident, $rp:ident, $mode:expr, $dims:literal, $pose:expr, $cuboid:expr, $bounds:expr) => {
        /// Builds the contact graph and moves one tick of water along it.
        #[allow(clippy::type_complexity)]
        pub fn $name(
            mut engine: NonSendMut<Engine>,
            time: Res<Time<Fixed>>,
            mut world: ResMut<MoistureWorld>,
            actors: Query<(&ActorId, &GlobalTransform)>,
            colliders: Query<(
                &$rp::prelude::Collider,
                &GlobalTransform,
                &PlannedCollider,
                Has<$rp::prelude::ColliderDisabled>,
            )>,
        ) {
            use $rp::parry::query::distance;
            use $rp::parry::shape::SharedShape;
            if !engine.running {
                if !world.ids.is_empty() {
                    world.clear();
                    world.publish();
                }
                return;
            }
            if engine.paused {
                return;
            }
            let dt = f64::from(time.delta_secs());
            let found = moisture_actors(&engine, actors.iter().map(|(id, _)| id));
            world.sync(&engine, &found, dt);
            if world.ids.is_empty() {
                return;
            }
            // Every shape that stands for a node: its solid colliders, or a
            // box the size of its look when it has none.
            let mut parts: Vec<(u32, _, SharedShape)> = Vec::new();
            for (collider, at, planned, disabled) in &colliders {
                if planned.trigger || disabled {
                    continue;
                }
                let key = key_of(&planned.actor);
                if let Some(node) = world.position(key, &planned.actor) {
                    parts.push((node as u32, ($pose)(at), collider.raw.clone()));
                }
            }
            parts.sort_by_key(|p| p.0);
            for (id, at) in &actors {
                let Some(node) = world.position(key_of(&id.0), &id.0) else {
                    continue;
                };
                if parts.binary_search_by_key(&(node as u32), |p| p.0).is_ok() {
                    continue;
                }
                let Some(actor) = engine.actor(&id.0) else {
                    continue;
                };
                let (scale, _, _) = at.to_scale_rotation_translation();
                let half = crate::water::half_extents(actor, scale);
                parts.push((node as u32, ($pose)(at), SharedShape::new(($cuboid)(half))));
            }
            let mut bounds: Vec<(usize, [f32; $dims], [f32; $dims])> = parts
                .iter()
                .enumerate()
                .map(|(i, (_, pose, shape))| {
                    let aabb = shape.compute_aabb(pose);
                    (i, ($bounds)(aabb.mins), ($bounds)(aabb.maxs))
                })
                .collect();
            let rules = ContactRules::for_mode($mode);
            let world = &mut *world;
            world.candidates.clear();
            sweep(
                &mut bounds,
                rules.reach(),
                |a, b| {
                    let (_, pa, sa) = &parts[a];
                    let (_, pb, sb) = &parts[b];
                    distance(pa, &**sa, pb, &**sb).ok().map(|d| d.distance)
                },
                |i| parts[i].0,
                &mut world.candidates,
            );
            closest(&mut world.candidates);
            world
                .edges
                .rebuild(world.candidates.iter().copied(), &world.keys, rules);
            world.flow.step(&world.edges.edges, dt);
            world.publish();
            for &node in &world.flow.sprouted_now {
                let actor = world.ids[node as usize].clone();
                let name = engine
                    .actor(&actor)
                    .map(|a| a.name.clone())
                    .unwrap_or_default();
                engine.fire(Event::Sprouted { actor, name });
            }
        }
    };
}

wick!(
    wick_3d,
    bevy_rapier3d,
    Mode::ThreeD,
    3,
    |at: &GlobalTransform| {
        let (_, rotation, translation) = at.to_scale_rotation_translation();
        bevy_rapier3d::rapier::math::Pose::from_parts(translation, rotation)
    },
    |half: Vec3| bevy_rapier3d::parry::shape::Cuboid::new(half.max(Vec3::splat(1.0e-3))),
    |v: Vec3| v.to_array()
);

wick!(
    wick_2d,
    bevy_rapier2d,
    Mode::TwoD,
    2,
    |at: &GlobalTransform| {
        let (_, rotation, translation) = at.to_scale_rotation_translation();
        let (angle, _, _) = rotation.to_euler(EulerRot::ZYX);
        bevy_rapier2d::rapier::math::Pose::new(translation.truncate(), angle)
    },
    |half: Vec3| bevy_rapier2d::parry::shape::Cuboid::new(half.truncate().max(Vec2::splat(1.0e-3))),
    |v: Vec2| v.to_array()
);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::InsertEngine;
    use blockloom_core::components::ActorComponent;
    use blockloom_core::material_flow::{MoisturePreset, MoistureSpec};
    use blockloom_core::scene::Visual;
    use std::time::Duration;

    /// One body of the study's puzzle: id, preset, centre and size in
    /// units, before the whole layout is scaled and turned.
    type Body = (String, MoisturePreset, Vec2, Vec2);

    /// The study 024 puzzle: a basin, a cloth strip of eight segments,
    /// soil and a seed on it. `gap` opens a split after the fourth segment.
    fn puzzle(gap: f32) -> Vec<Body> {
        let mut bodies = vec![(
            "basin".to_string(),
            MoisturePreset::Basin,
            Vec2::new(1.5, 2.0),
            Vec2::new(2.0, 2.0),
        )];
        let mut x = 2.0;
        for i in 0..8 {
            if i == 4 {
                x += gap;
            }
            bodies.push((
                format!("cloth{i}"),
                MoisturePreset::Cloth,
                Vec2::new(x + 0.5, 3.25),
                Vec2::new(1.0, 0.5),
            ));
            x += 1.0;
        }
        bodies.push((
            "soil".to_string(),
            MoisturePreset::Soil,
            Vec2::new(x + 1.5, 2.0),
            Vec2::new(4.0, 2.0),
        ));
        bodies.push((
            "seed".to_string(),
            MoisturePreset::Seed,
            Vec2::new(x + 0.25, 3.25),
            Vec2::new(0.5, 0.5),
        ));
        bodies
    }

    /// A run with no physics, so every body stands in as its look. 2D is in
    /// pixels at 32 to the unit; 3D in metres. The whole layout turns by
    /// `turn` degrees about the origin, which changes no gap.
    fn app(mode: Mode, bodies: &[Body], turn: f32) -> App {
        let (_tx, rx) = std::sync::mpsc::channel();
        let mut app = App::new();
        let mut engine = Engine::new(rx, mode);
        let template = engine.project.actors[0].clone();
        let unit = if mode == Mode::TwoD { 32.0 } else { 1.0 };
        let spin = Quat::from_rotation_z(turn.to_radians());
        for (id, preset, at, size) in bodies {
            let mut actor = template.clone();
            actor.id = id.clone();
            actor.name = id.clone();
            let size = *size * unit;
            actor.components.set_visual(match mode {
                Mode::TwoD => Visual::Rect {
                    color: "#ffffff".to_string(),
                    size: size.to_array(),
                },
                Mode::ThreeD => Visual::Cuboid {
                    color: "#ffffff".to_string(),
                    size: [size.x, size.y, 1.0],
                },
            });
            actor.components.insert(ActorComponent::Moisture {
                moisture: MoistureSpec::preset(*preset),
            });
            engine.project.actors.push(actor);
            engine
                .attached
                .insert(id.clone(), ["Moisture".to_string()].into());
            let mut pose = Transform::from_translation(spin * (*at * unit).extend(0.0));
            pose.rotation = spin;
            app.world_mut()
                .spawn((ActorId(id.clone()), GlobalTransform::from(pose)));
        }
        engine.running = true;
        let mut fixed = Time::<Fixed>::from_hz(60.0);
        fixed.advance_by(Duration::from_secs_f64(1.0 / 60.0));
        app.insert_engine(engine)
            .insert_resource(Dimension(mode))
            .insert_resource(fixed)
            .init_resource::<PendingEffects>()
            .init_resource::<MoistureWorld>();
        match mode {
            Mode::TwoD => app.add_systems(Update, (wick_2d, apply_moisture_effects).chain()),
            Mode::ThreeD => app.add_systems(Update, (wick_3d, apply_moisture_effects).chain()),
        };
        app
    }

    /// Runs up to a minute and returns the tick the seed sprouted on.
    fn sprout_tick(app: &mut App) -> Option<u32> {
        for tick in 1..=3600 {
            app.update();
            let world = app.world().resource::<MoistureWorld>();
            assert!(world.imbalance().abs() < 1.0e-6, "{}", world.imbalance());
            if world.node("seed").is_some_and(|n| n.sprouted) {
                return Some(tick);
            }
        }
        None
    }

    #[test]
    fn keys_are_stable() {
        assert_eq!(key_of("soil"), key_of("soil"));
        assert_ne!(key_of("soil"), key_of("seed"));
    }

    #[test]
    fn the_strip_sprouts_the_seed_in_both_dimensions() {
        let flat = sprout_tick(&mut app(Mode::TwoD, &puzzle(0.0), 0.0));
        let deep = sprout_tick(&mut app(Mode::ThreeD, &puzzle(0.0), 0.0));
        assert!(flat.is_some(), "2D never sprouted");
        assert_eq!(flat, deep);
    }

    #[test]
    fn turning_the_layout_or_reordering_it_changes_nothing() {
        let straight = sprout_tick(&mut app(Mode::TwoD, &puzzle(0.0), 0.0));
        for turn in [15.0, 45.0, 75.0] {
            assert_eq!(
                sprout_tick(&mut app(Mode::TwoD, &puzzle(0.0), turn)),
                straight
            );
        }
        let mut reversed = puzzle(0.0);
        reversed.reverse();
        assert_eq!(sprout_tick(&mut app(Mode::TwoD, &reversed, 0.0)), straight);
    }

    #[test]
    fn a_quarter_unit_split_keeps_the_seed_dry() {
        let mut app = app(Mode::TwoD, &puzzle(0.25), 30.0);
        assert_eq!(sprout_tick(&mut app), None);
        let world = app.world().resource::<MoistureWorld>();
        assert_eq!(world.touching().count(), 10);
        assert_eq!(world.node("seed").unwrap().moisture, 0.0);
        assert!(world.node("cloth3").unwrap().moisture > 0.0);
    }

    #[test]
    fn the_sense_is_published_and_cleared_when_the_run_stops() {
        let mut app = app(Mode::ThreeD, &puzzle(0.0), 0.0);
        for _ in 0..30 {
            app.update();
        }
        let basin = sense::read(|s| s.moisture.bodies.get("basin").copied());
        assert_eq!(basin.map(|b| b.head), Some(1.0));
        let cloth = sense::read(|s| s.moisture.bodies["cloth0"].head);
        assert!(cloth > 0.0 && cloth < 1.0, "{cloth}");
        app.world_mut().non_send_mut::<Engine>().running = false;
        app.update();
        assert!(sense::read(|s| s.moisture.bodies.is_empty()));
        assert!(
            app.world()
                .resource::<MoistureWorld>()
                .node("basin")
                .is_none()
        );
    }

    #[test]
    fn sprouting_fires_once_and_set_moisture_lands() {
        let mut app = app(Mode::TwoD, &puzzle(0.0), 0.0);
        // A guest forwards what it fires, which is what this reads.
        app.world_mut().non_send_mut::<Engine>().authority = false;
        let tick = sprout_tick(&mut app).expect("sprouted");
        for _ in 0..10 {
            app.update();
        }
        let fired: Vec<_> = app
            .world()
            .non_send::<Engine>()
            .forwarded
            .iter()
            .filter_map(|event| match event {
                Event::Sprouted { actor, name } => Some((actor.clone(), name.clone())),
                _ => None,
            })
            .collect();
        assert_eq!(
            fired,
            vec![("seed".to_string(), "seed".to_string())],
            "{tick}"
        );
        app.world_mut()
            .resource_mut::<PendingEffects>()
            .0
            .push(Effect::SetMoisture {
                actor: "cloth7".to_string(),
                value: 0.0,
            });
        app.update();
        let world = app.world().resource::<MoistureWorld>();
        assert!(world.imbalance().abs() < 1.0e-6);
        // The effect lands after the tick's flow, so the strip is dry for
        // one tick and refills from both sides after.
        assert_eq!(world.node("cloth7").unwrap().moisture, 0.0);
    }
}
