//! What is solid, still and worth walking on. [`Solids`] follows every 3D
//! collider from tick to tick and says which places changed; a [`Walkable`]
//! answers `blockloom_core::nav::ground` from the colliders themselves.
//!
//! Scenery is ground from the start. Anything that has ever moved is ground
//! only once it has lain still a while: a door that has closed, a bridge that
//! has come down, a crate that has stopped rolling. Characters never are.

use crate::controller::ControllerCapsule;
use crate::engine::Engine;
use crate::queries::Lookups;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy_rapier3d::prelude as rp;
use bevy_rapier3d::rapier::geometry::{Collider, ColliderHandle};
use bevy_rapier3d::rapier::math::Pose;
use bevy_rapier3d::rapier::parry::bounding_volume::{Aabb, BoundingVolume};
use bevy_rapier3d::rapier::parry::query::{self, Ray, RayCast};
use bevy_rapier3d::rapier::parry::shape::{Capsule, Shape, SharedShape, TypedShape};
use bevy_rapier3d::rapier::pipeline::QueryPipeline;
use blockloom_core::nav::ground::{Body, Face, Survey};
use blockloom_core::nav::search::Zone;
use blockloom_core::physics::{ColliderFilter, LayerSettings, pair_collides};
use blockloom_core::scene::Mode;
use std::collections::BTreeMap;

/// Ticks something that moved lies still before it is ground again.
const SETTLED: u16 = 10;
/// The same for a deck, which is walked on only while it rests.
const DOCKED: u16 = 3;
/// How far a thing shifts before it counts as moved, in metres and radians.
const SHIFT: f32 = 1e-3;
const TILT: f32 = 2e-3;
/// Above and below everything.
const FAR: f32 = 1e6;

/// What the tracker needs of the world.
#[derive(SystemParam)]
pub(crate) struct Colliders<'w, 's> {
    pub context: rp::ReadRapierContext<'w, 's>,
    lookups: Lookups<'w, 's>,
    capsules: Query<'w, 's, (), With<ControllerCapsule>>,
}

impl Colliders<'_, '_> {
    /// The layers `actor` collides as, and with.
    pub fn layers_of(&self, actor: &str) -> Layers {
        Layers {
            own: self.lookups.filter_of(actor),
            settings: self.lookups.settings().cloned(),
        }
    }
}

#[derive(Clone)]
struct Slot {
    generation: u32,
    seen: u64,
    /// Where it was when it last moved.
    pose: Pose,
    /// Its shape's address, only ever compared.
    shape: usize,
    lo: Vec3,
    hi: Vec3,
    /// Ticks since it moved, up to [`SETTLED`].
    still: u16,
    /// It was scenery when it was first seen and has not moved since.
    rooted: bool,
    dynamic: bool,
    /// Switched on and no trigger.
    on: bool,
    /// Nothing to do with routes: off, a character, a doorway's copy.
    ignored: bool,
    /// Which deck it is part of, or 0.
    deck: u16,
    filter: Option<ColliderFilter>,
    /// It was ground at the end of the last tick.
    ground: bool,
}

impl Slot {
    fn solid(&self) -> bool {
        !self.ignored
            && (self.rooted || self.still >= if self.deck != 0 { DOCKED } else { SETTLED })
    }
}

/// Somewhere that is not what it was a tick ago.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Change {
    pub lo: [f32; 2],
    pub hi: [f32; 2],
    /// Only a deck came or went, so ways over the floor beside it still hold.
    pub deck: bool,
}

/// One moving deck as physics has it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct DeckBox {
    pub lo: Vec3,
    pub hi: Vec3,
    pub resting: bool,
}

/// Every collider of the 3D world, by its place in Rapier's arena.
#[derive(Default)]
pub(crate) struct Solids {
    slots: Vec<Option<Slot>>,
    tick: u64,
    /// Decks by id, from 1.
    decks: BTreeMap<String, u16>,
    pub boxes: BTreeMap<u16, DeckBox>,
    pub changes: Vec<Change>,
    /// Kinematic things on the move, other than decks.
    pub moving: Vec<Zone>,
    /// The voxel world loads its ground as it goes, so a place with nothing
    /// in it may only not be here yet.
    pub streamed: bool,
}

fn corners(aabb: &Aabb) -> (Vec3, Vec3) {
    let clip = |v: Vec3| v.clamp(Vec3::splat(-FAR), Vec3::splat(FAR));
    (clip(aabb.mins), clip(aabb.maxs))
}

fn moved(a: &Pose, b: &Pose) -> bool {
    (a.translation - b.translation).length_squared() > SHIFT * SHIFT
        || a.rotation.dot(b.rotation).abs() < (TILT * 0.5).cos()
}

/// An actor and everyone it hangs off, nearest first.
pub(crate) fn above<'a>(engine: &'a Engine, id: &'a str) -> impl Iterator<Item = &'a str> {
    let parent = |id: &&'a str| engine.actor(id)?.components.parent();
    std::iter::successors(Some(id), parent).take(16)
}

impl Solids {
    pub fn deck(&self, id: &str) -> Option<u16> {
        self.decks.get(id).copied()
    }

    /// Reads the world again after a physics step. `decks` are the bodies
    /// that carry characters, by id.
    pub fn follow<'a>(
        &mut self,
        world: &Colliders,
        engine: &Engine,
        decks: impl Iterator<Item = &'a str>,
    ) {
        self.changes.clear();
        self.moving.clear();
        self.boxes.clear();
        let decks: BTreeMap<String, u16> = decks
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .take(usize::from(u16::MAX) - 1)
            .zip(1u16..)
            .map(|(id, n)| (id.to_owned(), n))
            .collect();
        if decks != self.decks {
            self.decks = decks;
            // Whose every collider is gets asked again.
            for slot in std::mem::take(&mut self.slots).into_iter().flatten() {
                if slot.ground {
                    self.changes.push(Change::over(slot.lo, slot.hi, false));
                }
            }
        }
        let Ok(context) = world.context.single() else {
            return;
        };
        self.tick += 1;
        for (handle, collider) in context.colliders.colliders.iter() {
            self.look(world, engine, &context, handle, collider);
        }
        for at in 0..self.slots.len() {
            let Some(slot) = &mut self.slots[at] else {
                continue;
            };
            if slot.seen != self.tick {
                if slot.ground {
                    self.changes
                        .push(Change::over(slot.lo, slot.hi, slot.deck != 0));
                }
                self.slots[at] = None;
                continue;
            }
            if slot.ignored {
                continue;
            }
            let solid = slot.solid();
            if solid != slot.ground {
                slot.ground = solid;
                self.changes
                    .push(Change::over(slot.lo, slot.hi, slot.deck != 0));
            }
            if slot.deck != 0 {
                let whole = self.boxes.entry(slot.deck).or_insert(DeckBox {
                    lo: slot.lo,
                    hi: slot.hi,
                    resting: true,
                });
                whole.lo = whole.lo.min(slot.lo);
                whole.hi = whole.hi.max(slot.hi);
                whole.resting &= solid;
            } else if !solid && !slot.dynamic {
                self.moving.push(Zone {
                    lo: slot.lo.to_array(),
                    hi: slot.hi.to_array(),
                });
            }
        }
    }

    fn look(
        &mut self,
        world: &Colliders,
        engine: &Engine,
        context: &rp::RapierContext,
        handle: ColliderHandle,
        collider: &Collider,
    ) {
        let (index, generation) = handle.into_raw_parts();
        let index = index as usize;
        if self.slots.len() <= index {
            self.slots.resize(index + 1, None);
        }
        let shape = collider.shape() as *const dyn Shape as *const () as usize;
        let on = collider.is_enabled() && !collider.is_sensor();
        let known = self.slots[index]
            .as_ref()
            .is_some_and(|slot| slot.generation == generation && slot.on == on);
        if !known {
            if let Some(old) = self.slots[index].take().filter(|slot| slot.ground) {
                self.changes
                    .push(Change::over(old.lo, old.hi, old.deck != 0));
            }
            let slot = self.meet(world, engine, context, generation, collider, shape, on);
            self.slots[index] = Some(slot);
            return;
        }
        let slot = self.slots[index].as_mut().expect("just looked");
        slot.seen = self.tick;
        if slot.ignored {
            return;
        }
        let pose = collider.position();
        if slot.shape != shape || moved(&slot.pose, pose) {
            let (lo, hi) = corners(&collider.compute_aabb());
            if slot.ground {
                slot.ground = false;
                self.changes
                    .push(Change::over(slot.lo, slot.hi, slot.deck != 0));
            }
            if slot.shape == shape {
                slot.rooted = false;
                slot.still = 0;
            }
            (slot.pose, slot.shape, slot.lo, slot.hi) = (*pose, shape, lo, hi);
        } else if !slot.rooted {
            slot.still = (slot.still + 1).min(SETTLED);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn meet(
        &self,
        world: &Colliders,
        engine: &Engine,
        context: &rp::RapierContext,
        generation: u32,
        collider: &Collider,
        shape: usize,
        on: bool,
    ) -> Slot {
        let entity = Entity::from_bits(collider.user_data as u64);
        let body = collider
            .parent()
            .and_then(|handle| context.rigidbody_set.bodies.get(handle));
        let (lo, hi) = corners(&collider.compute_aabb());
        let mut slot = Slot {
            generation,
            seen: self.tick,
            pose: *collider.position(),
            shape,
            lo,
            hi,
            still: 0,
            rooted: body.is_none_or(|body| body.is_fixed()),
            dynamic: body.is_some_and(|body| body.is_dynamic()),
            on,
            ignored: !on,
            deck: 0,
            filter: None,
            ground: false,
        };
        if slot.ignored || world.capsules.contains(entity) || world.lookups.proxies.contains(entity)
        {
            slot.ignored = true;
            return slot;
        }
        let ident = world.lookups.ident(entity, false, body.is_some());
        let owner = ident.body.as_deref().unwrap_or(&ident.actor);
        // Whatever hangs off a deck, such as its rail, is part of it.
        slot.deck = self
            .deck(owner)
            .or_else(|| above(engine, &ident.actor).find_map(|id| self.deck(id)))
            .unwrap_or(0);
        slot.filter = ident.filter;
        slot.ignored = [owner, ident.actor.as_str()].iter().any(|id| {
            engine.actor(id).is_some_and(|a| {
                a.components.character_controller().is_some()
                    || a.components.brain().is_some()
                    || a.components.pathfinder().is_some()
            })
        });
        // A deck is only ever ground at rest, however it is moved.
        slot.rooted &= slot.deck == 0;
        slot
    }

    fn at(&self, handle: ColliderHandle) -> Option<&Slot> {
        let (index, generation) = handle.into_raw_parts();
        self.slots
            .get(index as usize)?
            .as_ref()
            .filter(|slot| slot.generation == generation)
    }
}

impl Change {
    fn over(lo: Vec3, hi: Vec3, deck: bool) -> Self {
        Self {
            lo: [lo.x, lo.z],
            hi: [hi.x, hi.z],
            deck,
        }
    }
}

/// How one kind of body's layers meet the others.
#[derive(Clone, PartialEq)]
pub(crate) struct Layers {
    pub own: ColliderFilter,
    pub settings: Option<LayerSettings>,
}

impl Layers {
    fn meets(&self, other: Option<ColliderFilter>) -> bool {
        match (other, &self.settings) {
            (Some(other), Some(settings)) => {
                pair_collides(&self.own, &other, settings, Mode::ThreeD)
            }
            _ => true,
        }
    }
}

struct Near {
    pose: Pose,
    shape: SharedShape,
    aabb: Aabb,
    deck: u16,
}

/// The still world as one kind of body meets it.
pub(crate) struct Walkable<'a, 'q> {
    pub solids: &'a Solids,
    pub pipeline: &'a QueryPipeline<'q>,
    pub layers: &'a Layers,
    near: Vec<Near>,
}

impl<'a, 'q> Walkable<'a, 'q> {
    pub fn new(solids: &'a Solids, pipeline: &'a QueryPipeline<'q>, layers: &'a Layers) -> Self {
        Self {
            solids,
            pipeline,
            layers,
            near: Vec::new(),
        }
    }

    fn touching(&self, aabb: Aabb) -> impl Iterator<Item = (&'a Collider, &'a Slot)> + '_ {
        let solids = self.solids;
        self.pipeline
            .intersect_aabb_conservative(aabb)
            .filter_map(move |(handle, collider)| {
                let slot = solids.at(handle)?;
                (slot.ground && self.layers.meets(slot.filter)).then_some((collider, slot))
            })
    }
}

impl Walkable<'_, '_> {
    /// Whether any of a body with its feet at `feet` is over or beside the
    /// parts of `deck`, so it isn't clear of it yet.
    pub fn over(&self, deck: u16, feet: Vec3, body: &Body) -> bool {
        let at = |y: f32| Vec3::new(feet.x, feet.y + y, feet.z);
        let capsule = Capsule::new(
            at(-body.step),
            at((body.height - body.radius).max(0.0)),
            body.radius,
        );
        self.pipeline
            .intersect_aabb_conservative(capsule.local_aabb())
            .any(|(handle, collider)| {
                self.solids
                    .at(handle)
                    .is_some_and(|slot| slot.deck == deck && !slot.ignored)
                    && touches(collider.shape(), collider.position(), &capsule)
            })
    }
}

/// The body standing at `feet`, off the floor by what it steps over.
fn upright(feet: [f32; 3], body: &Body, extra: f32) -> Capsule {
    let radius = body.radius + extra;
    // Clear of the steepest floor it walks on, too.
    let slope = body.slope.clamp(0.0, 75.0).to_radians();
    let lift = body.step.max(radius * (slope.cos().recip() - 1.0) + 0.01);
    let low = feet[1] + lift + radius;
    let high = (feet[1] + body.height - radius).max(low);
    let at = |y| Vec3::new(feet[0], y, feet[2]);
    Capsule::new(at(low), at(high), radius)
}

impl Survey for Walkable<'_, '_> {
    fn open(&mut self, lo: [f32; 2], hi: [f32; 2], room: f32) -> bool {
        let aabb = Aabb::new(
            Vec3::new(lo[0] - room, -FAR, lo[1] - room),
            Vec3::new(hi[0] + room, FAR, hi[1] + room),
        );
        let near: Vec<Near> = self
            .touching(aabb)
            .map(|(collider, slot)| Near {
                pose: *collider.position(),
                shape: collider.shared_shape().clone(),
                aabb: collider.compute_aabb(),
                deck: slot.deck,
            })
            .collect();
        self.near = near;
        !(self.near.is_empty() && self.solids.streamed)
    }

    fn column(&mut self, x: f32, z: f32, out: &mut Vec<Face>) {
        for near in &self.near {
            if x < near.aabb.mins.x
                || x > near.aabb.maxs.x
                || z < near.aabb.mins.z
                || z > near.aabb.maxs.z
            {
                continue;
            }
            faces(&*near.shape.0, &near.pose, &near.aabb, x, z, near.deck, out);
        }
    }

    fn fits(&mut self, feet: [f32; 3], body: &Body, extra: f32) -> bool {
        let capsule = upright(feet, body, extra);
        let aabb = capsule.local_aabb();
        !self.near.iter().any(|near| {
            near.aabb.intersects(&aabb) && touches(&*near.shape.0, &near.pose, &capsule)
        })
    }

    fn weight(&self) -> usize {
        // Measured, in microseconds: a mesh is asked for a ray and a touch in
        // every column, and a box is next to nothing.
        let one = |near: &Near| match near.shape.as_typed_shape() {
            TypedShape::Cuboid(_) if near.pose.rotation == Quat::IDENTITY => 2,
            TypedShape::TriMesh(_) | TypedShape::Compound(_) => 250,
            _ => 60,
        };
        15 + self.near.iter().map(one).sum::<usize>()
    }

    fn free(&mut self, feet: [f32; 3], body: &Body) -> bool {
        let capsule = upright(feet, body, 0.0);
        !self
            .touching(capsule.local_aabb())
            .any(|(collider, _)| touches(collider.shape(), collider.position(), &capsule))
    }
}

fn touches(shape: &dyn Shape, pose: &Pose, capsule: &Capsule) -> bool {
    // Most of a level is upright boxes, and those need no search.
    if let TypedShape::Cuboid(cuboid) = shape.as_typed_shape()
        && (pose.rotation * Vec3::Y).y.abs() > 1.0 - 1e-6
    {
        let half = cuboid.half_extents;
        let back = pose.rotation.inverse();
        let a = back * (capsule.segment.a - pose.translation);
        let b = back * (capsule.segment.b - pose.translation);
        let over = (a.y.min(b.y) - half.y).max(-half.y - a.y.max(b.y));
        let off = Vec3::new(a.x.abs() - half.x, over, a.z.abs() - half.z).max(Vec3::ZERO);
        return off.length_squared() <= capsule.radius * capsule.radius;
    }
    // Parry has no answer for a whole Terrain, only for its triangles.
    if let TypedShape::HeightField(field) = shape.as_typed_shape() {
        let part = capsule.transform_by(&pose.inverse());
        let mut found = false;
        field.map_elements_in_local_aabb(&part.local_aabb(), &mut |_, triangle| {
            found = found || touches(triangle, &Pose::IDENTITY, &part);
        });
        return found;
    }
    // A pair parry can't answer for is taken for solid.
    query::intersection_test(pose, shape, &Pose::IDENTITY, capsule)
        .map_or(true, |found| found.intersecting)
}

/// Every face of `shape` on the vertical line through `x`, `z`.
fn faces(
    shape: &dyn Shape,
    pose: &Pose,
    aabb: &Aabb,
    x: f32,
    z: f32,
    owner: u16,
    out: &mut Vec<Face>,
) {
    // The underside of something with no thickness lies just below its top.
    const THIN: f32 = 1e-3;
    let mut add = |y: f32, level: f32, up: bool| {
        out.push(Face {
            y,
            level: level.abs(),
            up,
            owner,
        });
    };
    let through = |hit: &dyn Fn(f32) -> Option<(f32, f32, bool)>,
                   add: &mut dyn FnMut(f32, f32, bool)| {
        // Down through every triangle. One met from behind with nothing
        // entered before it is a loose sheet, solid either way up.
        let mut inside = 0;
        let mut from = aabb.maxs.y + 0.1;
        for _ in 0..256 {
            let Some((y, level, back)) = hit(from) else {
                return;
            };
            match (back, inside) {
                (false, _) => {
                    add(y, level, true);
                    inside += 1;
                }
                (true, 0) => {
                    add(y, level, true);
                    add(y - THIN, level, false);
                }
                (true, _) => {
                    add(y, level, false);
                    inside -= 1;
                }
            }
            from = y - 1e-4 * y.abs().max(1.0);
        }
    };
    let depth = aabb.maxs.y - aabb.mins.y + 1.0;
    let down = |from: f32| Ray::new(Vec3::new(x, from, z), Vec3::NEG_Y);
    match shape.as_typed_shape() {
        TypedShape::Cuboid(cuboid) if pose.rotation == Quat::IDENTITY => {
            let half = cuboid.half_extents;
            if (x - pose.translation.x).abs() <= half.x && (z - pose.translation.z).abs() <= half.z
            {
                add(pose.translation.y + half.y, 1.0, true);
                add(pose.translation.y - half.y, 1.0, false);
            }
        }
        TypedShape::Compound(compound) => {
            for (part, shape) in compound.shapes() {
                let pose = *pose * *part;
                let aabb = shape.compute_aabb(&pose);
                if (aabb.mins.x..=aabb.maxs.x).contains(&x)
                    && (aabb.mins.z..=aabb.maxs.z).contains(&z)
                {
                    faces(&*shape.0, &pose, &aabb, x, z, owner, out);
                }
            }
        }
        TypedShape::TriMesh(mesh) => {
            through(
                &|from| {
                    let hit = mesh.cast_ray_and_get_normal(pose, &down(from), depth, false)?;
                    let y = from - hit.time_of_impact;
                    Some((y, hit.normal.y, mesh.is_backface(hit.feature)))
                },
                &mut add,
            );
        }
        TypedShape::HeightField(field) => {
            let from = aabb.maxs.y + 0.1;
            if let Some(hit) = field.cast_ray_and_get_normal(pose, &down(from), depth, false) {
                let y = from - hit.time_of_impact;
                add(y, hit.normal.y, true);
                add(y - THIN, hit.normal.y, false);
            }
        }
        TypedShape::HalfSpace(plane) => {
            let normal = pose.rotation * plane.normal;
            if normal.y.abs() > 1e-4 {
                let off = Vec3::new(x, 0.0, z) - pose.translation;
                add(
                    pose.translation.y - (normal.x * off.x + normal.z * off.z) / normal.y,
                    normal.y,
                    normal.y > 0.0,
                );
            }
        }
        _ => {
            let from = aabb.maxs.y + 0.1;
            let Some(top) = shape.cast_ray_and_get_normal(pose, &down(from), depth, true) else {
                return;
            };
            add(from - top.time_of_impact, top.normal.y, true);
            let from = aabb.mins.y - 0.1;
            let up = Ray::new(Vec3::new(x, from, z), Vec3::Y);
            if let Some(under) = shape.cast_ray_and_get_normal(pose, &up, depth, true) {
                add(from + under.time_of_impact, under.normal.y, false);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy_rapier3d::rapier::parry::shape as query_shape;

    #[test]
    fn a_body_stands_on_terrain_and_not_in_it() {
        use bevy_rapier3d::rapier::parry::utils::Array2;
        // A slope of one in four.
        let heights = (0..81).map(|n| (n / 9) as f32 * 0.25).collect();
        let size = Vec3::new(8.0, 1.0, 8.0);
        let field = query_shape::HeightField::new(Array2::new(9, 9, heights), size);
        let pose = Pose::from_parts(Vec3::new(3.0, 1.0, 0.0), Quat::IDENTITY);
        let body = Body {
            radius: 0.35,
            height: 1.7,
            step: 0.3,
            slope: 45.0,
            drop: 1.0,
        };
        let mut found = Vec::new();
        let aabb = Shape::compute_aabb(&field, &pose);
        faces(&field, &pose, &aabb, 4.2, 0.3, 0, &mut found);
        let top = found.iter().find(|f| f.up).unwrap();
        let fits = |y: f32| !touches(&field, &pose, &upright([4.2, y, 0.3], &body, 0.0));
        assert!(fits(top.y) && fits(top.y + 1.0));
        assert!(!fits(top.y - 1.0));
    }

    /// The short way for boxes says what parry says.
    #[test]
    fn an_upright_box_touches_as_parry_has_it() {
        let mut dice = 7u32;
        let mut roll = |lo: f32, hi: f32| {
            dice = dice.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            lo + (hi - lo) * (dice >> 8) as f32 / (1u32 << 24) as f32
        };
        let (mut hits, mut close) = (0, 0);
        for _ in 0..4000 {
            let half = Vec3::new(roll(0.1, 2.0), roll(0.1, 2.0), roll(0.1, 2.0));
            let pose = Pose::from_parts(
                Vec3::new(roll(-1.0, 1.0), roll(-1.0, 1.0), roll(-1.0, 1.0)),
                Quat::from_rotation_y(roll(-3.0, 3.0)),
            );
            let at = Vec3::new(roll(-3.0, 3.0), roll(-3.0, 3.0), roll(-3.0, 3.0));
            let capsule = Capsule::new(at, at + Vec3::Y * roll(0.0, 1.5), roll(0.1, 0.6));
            let cuboid = query_shape::Cuboid::new(half);
            let short = touches(&cuboid, &pose, &capsule);
            let long = query::intersection_test(&pose, &cuboid, &Pose::IDENTITY, &capsule).unwrap();
            let apart = query::distance(&pose, &cuboid, &Pose::IDENTITY, &capsule).unwrap();
            if short != long.intersecting {
                assert!(apart.distance < 1e-3, "{half} {pose:?} {capsule:?}");
                close += 1;
            }
            hits += usize::from(short);
        }
        assert!(hits > 400 && close < 10, "{hits} {close}");
    }
}
