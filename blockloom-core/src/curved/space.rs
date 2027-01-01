//! A scene that fills space curved in every direction, and everything the
//! engine asks of it.
//!
//! There is one [`Pose`] for each actor. Distances, sight, picking, moving,
//! carrying and the picture are all worked out from it, so none of them can
//! disagree, and nothing here knows a height from a width.

use super::free::MoverSpec;
use super::kernel::Way;
use super::kernel::volume::{Core, Other, Pose, Quat, Ray, Shape, V3, V4, Volume, World, gap};
use super::{Curve, Geometry};
use crate::physics::geometry::Solid3;
use crate::physics::query::{
    QueryFilter, QueryHit, QueryOutcome, QueryRequest, QueryService, QueryShape,
};
use crate::physics::spec::Axis;
use crate::physics::{
    ColliderFilter, ColliderId, LayerSettings, PhysicsPlan, PlannedShape, layer_bit, pair_collides,
};
use crate::project::Actor;
use crate::scene::{Mode, Placement, Visual};
use std::collections::{BTreeMap, HashMap};

use super::motion::{Mover, Prop};

/// How much of a block's corners is rounded off when something moves it
/// through others.
const EASE: f64 = 0.02;
/// How thick a Plane is, as it is drawn.
pub const SHEET: f32 = 0.2;

/// One solid of the scene and whose it is.
#[derive(Debug, Clone)]
pub struct Thing {
    pub id: ColliderId,
    pub actor: String,
    pub body: Option<String>,
    pub filter: ColliderFilter,
    pub trigger: bool,
    pub queryable: bool,
    pub enabled: bool,
    /// A mover's own capsule.
    pub mover: bool,
    /// What lines of sight meet, sharp corners and all.
    pub look: Shape,
    /// Where it is on its actor.
    pub offset: Pose,
}

/// An actor in space.
#[derive(Debug, Clone, PartialEq)]
pub struct Stand {
    pub pose: Pose,
    /// Whose motion it follows, and where it is on them.
    pub parent: Option<(String, Pose)>,
}

/// Space with a scene in it.
#[derive(Debug, Clone)]
pub struct SpaceWorld {
    pub geometry: Geometry,
    /// Only how hard it pulls counts. Down is where the scene's up isn't.
    pub gravity: f64,
    pub timestep: f64,
    pub(super) things: Vec<Thing>,
    pub(super) world: World,
    by_actor: HashMap<String, Vec<usize>>,
    pub(super) stands: HashMap<String, Stand>,
    children: HashMap<String, Vec<String>>,
    pub(super) movers: BTreeMap<String, Mover>,
    pub(super) props: BTreeMap<String, Prop>,
    pub(super) glides: BTreeMap<String, super::motion::Glide>,
    layers: LayerSettings,
    askers: HashMap<String, ColliderFilter>,
}

pub(super) fn wide(v: [f32; 3]) -> V3 {
    v.map(f64::from)
}

fn quat(v: [f32; 4]) -> Quat {
    v.map(f64::from)
}

/// The turn an author's three angles make.
pub fn turn_of(rotation: [f32; 3]) -> Quat {
    let [x, y, z] = rotation.map(|d| f64::from(d).to_radians());
    glam::DQuat::from_euler(glam::EulerRot::XYZ, x, y, z).to_array()
}

/// The angles to type for a turn.
pub fn angles_of(turn: Quat) -> [f32; 3] {
    let (x, y, z) = glam::DQuat::from_array(turn).to_euler(glam::EulerRot::XYZ);
    [x, y, z].map(|a| a.to_degrees() as f32)
}

/// Where a Place puts an actor.
pub fn placed(space: &Volume, place: &Placement) -> Pose {
    space.typed(wide(place.position), turn_of(place.rotation))
}

/// The Place to type for a pose.
pub fn place_for(space: &Volume, pose: &Pose, like: &Placement) -> Placement {
    let (position, turn) = space.type_out(pose);
    Placement {
        position: position.map(|v| v as f32),
        rotation: angles_of(turn),
        ..*like
    }
}

/// The solid one planned collider is, and where it is on its actor.
pub(super) fn solid_of(
    space: &Volume,
    shape: &PlannedShape,
    position: [f32; 3],
    rotation: [f32; 4],
) -> Result<(Shape, Pose), &'static str> {
    const NEEDS: &str = "use a Box, Ball or Capsule collider";
    let PlannedShape::Three(solid) = shape else {
        return Err(NEEDS);
    };
    let at = space.typed(wide(position), quat(rotation));
    Ok(match *solid {
        Solid3::Cuboid { half } => (Shape::block(wide(half)), at),
        Solid3::Ball { radius } => (Shape::ball(radius.into()), at),
        Solid3::Capsule {
            axis,
            half_segment,
            radius,
        } => {
            let h = std::f64::consts::FRAC_1_SQRT_2;
            let lay = match axis {
                Axis::X => [0.0, 0.0, h, h],
                Axis::Y => [0.0, 0.0, 0.0, 1.0],
                Axis::Z => [h, 0.0, 0.0, h],
            };
            let long = 2.0 * (f64::from(half_segment) + f64::from(radius));
            (
                Shape::capsule(radius.into(), long),
                space.times(&at, &Pose::turned(lay)),
            )
        }
    })
}

/// What an actor is drawn as, in its own place.
pub fn look_of(visual: Option<&Visual>, scale: [f32; 3]) -> Option<Shape> {
    let s = wide(scale).map(f64::abs);
    let round = s[0].max(s[1]).max(s[2]);
    Some(match visual? {
        Visual::Cuboid { size, .. } => {
            Shape::block(std::array::from_fn(|i| f64::from(size[i]) * 0.5 * s[i]))
        }
        Visual::Plane { size, .. } => Shape::block([
            f64::from(size[0]) * 0.5 * s[0],
            f64::from(SHEET) * 0.5 * s[1],
            f64::from(size[1]) * 0.5 * s[2],
        ]),
        Visual::Sphere { radius, .. } => Shape::ball(f64::from(*radius) * round),
        Visual::Capsule { radius, height, .. } => {
            let r = f64::from(*radius) * s[0].max(s[2]);
            let long = (f64::from(*height) + 2.0 * f64::from(*radius)) * s[1];
            Shape::capsule(r, long.max(2.0 * r))
        }
        Visual::Model { scale, .. } => {
            Shape::block(std::array::from_fn(|i| f64::from(scale[i]) * 0.5 * s[i]))
        }
        _ => return None,
    })
}

impl Geometry {
    /// The space a whole scene is in.
    pub fn volume(&self) -> Volume {
        let radius = f64::from(self.radius);
        match self.curve {
            Curve::Off | Curve::Flat => Volume::flat(),
            Curve::Spherical => Volume::sphere(radius),
            Curve::Hyperbolic => Volume::hyperbolic(radius),
        }
    }
}

/// How a solid is for things that are moved through the others.
fn eased(look: &Shape) -> Shape {
    match look.core {
        Core::Block(half) if look.skin <= 0.0 => Shape::eased(half, EASE),
        _ => *look,
    }
}

impl SpaceWorld {
    /// The scene as its plan has it. What can't be in space is left out here:
    /// [`super::check`] refuses it first.
    pub fn new(
        geometry: &Geometry,
        actors: &[Actor],
        plan: &PhysicsPlan,
        layers: &LayerSettings,
    ) -> Self {
        let mut geometry = *geometry;
        geometry.normalize();
        let space = geometry.volume();
        let mut all = Self {
            geometry,
            gravity: 9.81,
            timestep: 1.0 / 60.0,
            things: Vec::new(),
            world: World::new(space),
            by_actor: HashMap::new(),
            stands: HashMap::new(),
            children: HashMap::new(),
            movers: BTreeMap::new(),
            props: BTreeMap::new(),
            glides: BTreeMap::new(),
            layers: layers.clone(),
            askers: HashMap::new(),
        };
        for actor in actors {
            let pose = placed(&space, &actor.placement());
            let stand = Stand { pose, parent: None };
            all.stands.insert(actor.id.clone(), stand);
        }
        for actor in actors {
            let Some(parent) = actor.parent().filter(|p| !p.is_empty()) else {
                continue;
            };
            let Some(on) = all.stands.get(parent).map(|s| s.pose) else {
                continue;
            };
            all.children
                .entry(parent.to_string())
                .or_default()
                .push(actor.id.clone());
            if let Some(stand) = all.stands.get_mut(&actor.id) {
                let local = space.tidy(&space.times(&space.back(&on), &stand.pose));
                stand.parent = Some((parent.to_string(), local));
            }
        }
        for planned in &plan.colliders {
            let Ok((look, offset)) =
                solid_of(&space, &planned.shape, planned.position, planned.rotation)
            else {
                continue;
            };
            all.add(Thing {
                id: planned.collider.clone(),
                actor: planned.actor.clone(),
                body: planned.body_actor.clone(),
                filter: planned.filter,
                trigger: planned.trigger,
                queryable: planned.queryable,
                enabled: planned.enabled,
                mover: false,
                look,
                offset,
            });
        }
        for actor in actors {
            let pose = all.stands[&actor.id].pose;
            if let Some(spec) = actor.components.space_mover() {
                let mut spec = *spec;
                spec.normalize();
                all.add(Thing {
                    id: ColliderId::from(format!("{}#mover", actor.id).as_str()),
                    actor: actor.id.clone(),
                    body: Some(actor.id.clone()),
                    filter: ColliderFilter {
                        layer: actor.physics().layer(),
                        ..NOBODY
                    },
                    trigger: false,
                    queryable: true,
                    enabled: true,
                    mover: true,
                    look: capsule(&spec),
                    offset: Pose::MIDDLE,
                });
                all.movers
                    .insert(actor.id.clone(), Mover::new(&space, spec, pose));
            }
            if let Some(spec) = actor.components.space_prop() {
                let mut spec = *spec;
                spec.normalize();
                all.props.insert(actor.id.clone(), Prop::new(spec, pose));
            }
        }
        for id in all.stands.keys().cloned().collect::<Vec<_>>() {
            all.settle(&id);
        }
        all
    }

    fn add(&mut self, thing: Thing) {
        self.askers
            .entry(thing.actor.clone())
            .or_insert(thing.filter);
        self.by_actor
            .entry(thing.actor.clone())
            .or_default()
            .push(self.things.len());
        self.world
            .others
            .push(Other::still(eased(&thing.look), Pose::MIDDLE));
        self.things.push(thing);
    }

    pub fn space(&self) -> &Volume {
        &self.world.space
    }

    /// The solids alone, to sweep something else through them.
    pub fn solids(&self) -> &World {
        &self.world
    }

    pub fn things(&self) -> &[Thing] {
        &self.things
    }

    pub fn movers(&self) -> &BTreeMap<String, Mover> {
        &self.movers
    }

    pub fn props(&self) -> &BTreeMap<String, Prop> {
        &self.props
    }

    pub fn mover_mut(&mut self, actor: &str) -> Option<&mut Mover> {
        self.movers.get_mut(actor)
    }

    /// The solids of one actor, by index.
    pub fn of(&self, actor: &str) -> &[usize] {
        self.by_actor.get(actor).map_or(&[], Vec::as_slice)
    }

    pub fn actors(&self) -> impl Iterator<Item = (&String, &Pose)> {
        self.stands.iter().map(|(id, s)| (id, &s.pose))
    }

    pub fn pose(&self, actor: &str) -> Option<&Pose> {
        self.stands.get(actor).map(|s| &s.pose)
    }

    /// Whether an actor moved, or was moved, in this step.
    pub fn is_taken(&self, actor: &str) -> bool {
        self.glides.contains_key(actor)
            || self.stands.get(actor).is_some_and(|s| s.parent.is_some())
            || (self.of(actor).iter()).any(|&i| self.world.others[i].before.is_some())
    }

    /// Where a solid is now.
    pub fn solid(&self, i: usize) -> Pose {
        self.world.others[i].pose
    }

    /// Brings an actor's solids and whoever follows it to where it is.
    fn settle(&mut self, actor: &str) {
        let space = self.world.space;
        let Some(pose) = self.stands.get(actor).map(|s| s.pose) else {
            return;
        };
        for &i in self.by_actor.get(actor).into_iter().flatten() {
            let at = space.times(&pose, &self.things[i].offset);
            self.world.others[i].pose = at;
        }
    }

    /// Puts an actor somewhere at once. `swept` remembers where its solids
    /// were, so that they push what is between.
    pub fn put(&mut self, actor: &str, pose: Pose, swept: bool) {
        let space = self.world.space;
        let mut queue = vec![(actor.to_string(), pose, false)];
        let mut guard = self.stands.len() + 1;
        while let Some((id, pose, follows)) = queue.pop() {
            if guard == 0 {
                return;
            }
            guard -= 1;
            let Some(stand) = self.stands.get_mut(&id) else {
                continue;
            };
            stand.pose = space.tidy(&pose);
            let pose = stand.pose;
            // One that is moved by hand goes on following from there.
            if !follows
                && let Some((parent, _)) = stand.parent.clone()
                && let Some(on) = self.stands.get(&parent).map(|s| s.pose)
            {
                let local = space.tidy(&space.times(&space.back(&on), &pose));
                if let Some(stand) = self.stands.get_mut(&id) {
                    stand.parent = Some((parent, local));
                }
            }
            for &i in self.by_actor.get(&id).into_iter().flatten() {
                let was = self.world.others[i].pose;
                if swept && self.world.others[i].before.is_none() {
                    self.world.others[i].before = Some(was);
                }
            }
            self.settle(&id);
            if let Some(mover) = self.movers.get_mut(&id) {
                mover.pose = pose;
            }
            if let Some(prop) = self.props.get_mut(&id) {
                prop.pose = pose;
            }
            for child in self.children.get(&id).into_iter().flatten() {
                if let Some((_, local)) = self.stands.get(child).and_then(|s| s.parent.as_ref()) {
                    queue.push((child.clone(), space.times(&pose, local), true));
                }
            }
        }
    }

    /// Whoever two actors both follow, or are.
    pub(super) fn root<'a>(&'a self, actor: &'a str) -> &'a str {
        let mut at = actor;
        for _ in 0..64 {
            match self.stands.get(at).and_then(|s| s.parent.as_ref()) {
                Some((parent, _)) => at = parent,
                None => break,
            }
        }
        at
    }

    /// Hangs an actor off another where they are now, or lets it go.
    pub fn hang(&mut self, actor: &str, parent: Option<&str>) -> Result<(), &'static str> {
        if let Some(parent) = parent
            && self.root(parent) == actor
        {
            return Err("It can't follow something that follows it");
        }
        let space = self.world.space;
        let on = parent.and_then(|p| Some((p, self.stands.get(p)?.pose)));
        let Some(stand) = self.stands.get_mut(actor) else {
            return Err("That actor isn't in this space");
        };
        let old = stand.parent.take();
        stand.parent = on.map(|(p, on)| {
            let local = space.tidy(&space.times(&space.back(&on), &stand.pose));
            (p.to_string(), local)
        });
        if let Some((old, _)) = old
            && let Some(list) = self.children.get_mut(&old)
        {
            list.retain(|c| c != actor);
        }
        if let Some((parent, _)) = on {
            let list = self.children.entry(parent.to_string()).or_default();
            list.push(actor.to_string());
        }
        Ok(())
    }

    /// Whether a mover of `filter` may pass through a thing.
    pub(super) fn lets_by(&self, actor: &str, filter: &ColliderFilter, i: usize) -> bool {
        let thing = &self.things[i];
        !thing.enabled
            || thing.trigger
            || thing.actor == actor
            || self.root(&thing.actor) == self.root(actor)
            || self.parting(actor, &thing.actor)
            || !pair_collides(filter, &thing.filter, &self.layers, Mode::ThreeD)
    }

    pub(super) fn filter_of(&self, actor: &str) -> ColliderFilter {
        self.askers.get(actor).copied().unwrap_or(NOBODY)
    }

    /// The same rules a query has in the ordinary engine.
    pub fn admits(&self, i: usize, filter: &QueryFilter) -> bool {
        let thing = &self.things[i];
        if !thing.enabled
            || !thing.queryable
            || (thing.trigger && !filter.triggers.includes_triggers())
            || filter.exclude_colliders.contains(&thing.id)
        {
            return false;
        }
        let named =
            |actor: &String| thing.actor == *actor || thing.body.as_deref() == Some(actor.as_str());
        if filter.as_actor.as_ref().is_some_and(named) || filter.exclude_actors.iter().any(named) {
            return false;
        }
        if filter.layers & layer_bit(thing.filter.layer) == 0 {
            return false;
        }
        match filter.as_actor.as_ref().and_then(|a| self.askers.get(a)) {
            Some(asker) => pair_collides(asker, &thing.filter, &self.layers, Mode::ThreeD),
            None => true,
        }
    }

    /// Everything a line of sight enters, nearest first, each time it does.
    pub fn sight(
        &self,
        ray: &Ray,
        reach: f64,
        admits: &dyn Fn(usize) -> bool,
    ) -> Vec<(usize, super::kernel::volume::Sighted)> {
        let mut out = Vec::new();
        for (i, thing) in self.things.iter().enumerate() {
            if admits(i) {
                let met = ray.meets(self.space(), &thing.look, &self.world.others[i].pose, reach);
                out.extend(met.into_iter().map(|m| (i, m)));
            }
        }
        out.sort_by(|a, b| a.1.distance.total_cmp(&b.1.distance).then(a.0.cmp(&b.0)));
        out
    }

    /// A point as an actor's position reads.
    pub fn read(&self, p: V4) -> [f32; 3] {
        let log = self.space().log(p);
        match log.way {
            Way::Every => [self.space().half_turn() as f32, 0.0, 0.0],
            _ => log.along.map(|v| v as f32),
        }
    }

    pub fn point(&self, at: [f32; 3]) -> V4 {
        self.space().go(wide(at)).at()
    }

    /// A direction at a point as the scene's own axes carried there read it.
    pub(super) fn read_way(&self, p: V4, way: V4) -> [f32; 3] {
        let here = self.space().go(self.space().log(p).along);
        [0, 1, 2].map(|i| self.space().dot(here.0[i], way) as f32)
    }

    fn hit(&self, i: usize, at: V4, normal: V4, distance: f64) -> QueryHit {
        let thing = &self.things[i];
        QueryHit {
            actor: thing.actor.clone(),
            body: thing.body.clone(),
            collider: thing.id.clone(),
            subshape: 0,
            point: self.read(at),
            normal: self.read_way(at, normal),
            distance: distance as f32,
            fraction: 0.0,
            started_inside: false,
            trigger: thing.trigger,
        }
    }

    /// The pose that looks from one spot straight at another, and how far.
    fn line(&self, from: [f32; 3], to: [f32; 3]) -> Result<(Pose, V3, f64), String> {
        let here = self.space().go(wide(from));
        let log = self.space().way(&here, self.point(to));
        if log.way == Way::Every {
            return Err("Those two spots are opposite each other, so every way is as short: aim at one a little nearer".into());
        }
        Ok((here, log.along, log.distance))
    }

    fn shaped(&self, shape: &QueryShape, at: [f32; 3]) -> (Shape, Pose) {
        let here = |q: [f32; 4]| self.space().typed(wide(at), quat(q));
        match shape {
            QueryShape::Ball { radius } => (Shape::ball((*radius).into()), here([0., 0., 0., 1.])),
            QueryShape::Box { half, rotation } => {
                (Shape::eased(wide(*half), EASE), here(*rotation))
            }
            QueryShape::Capsule {
                radius,
                half_height,
                rotation,
            } => (
                Shape::capsule(
                    (*radius).into(),
                    2.0 * (f64::from(*half_height) + f64::from(*radius)),
                ),
                here(*rotation),
            ),
        }
    }

    fn ask(&self, request: &QueryRequest, filter: &QueryFilter) -> Result<Vec<QueryHit>, String> {
        let space = self.space();
        let open = |i: usize| self.admits(i, filter);
        match request {
            QueryRequest::Ray { from, to, all } => {
                let (here, along, far) = self.line(*from, *to)?;
                if far < 1e-9 {
                    return Ok(Vec::new());
                }
                let ray = Ray::of(&here, along);
                let mut hits: Vec<QueryHit> = (self.sight(&ray, far, &open).into_iter())
                    .map(|(i, met)| {
                        let normal = self.out_of(i, &met);
                        let mut hit = self.hit(i, met.at, normal, met.distance);
                        hit.fraction = (met.distance / far) as f32;
                        hit
                    })
                    .collect();
                if !all {
                    hits.truncate(1);
                }
                Ok(hits)
            }
            QueryRequest::Cast { shape, from, to } => {
                let (here, along, far) = self.line(*from, *to)?;
                let (shape, at) = self.shaped(shape, *from);
                // Its way in its own directions, which are turned.
                let along: V3 = {
                    let way = here.along(along);
                    [0, 1, 2].map(|i| space.dot(at.0[i], way))
                };
                let (share, met) = self.world.meets(&shape, &at, along, &|i| !open(i));
                let Some((i, found)) = met else {
                    return Ok(Vec::new());
                };
                let there = space.travel(&at, along.map(|v| v * share));
                let mut hit = self.hit(i, found.at, there.along(found.away), far * share);
                hit.fraction = share as f32;
                hit.started_inside = share == 0.0 && found.distance < 0.0;
                Ok(vec![hit])
            }
            QueryRequest::Overlap { shape, at } => {
                let (shape, pose) = self.shaped(shape, *at);
                Ok((0..self.things.len())
                    .filter(|&i| open(i))
                    .filter(|&i| self.apart(&shape, &pose, i, 0.0).is_some())
                    .map(|i| QueryHit {
                        started_inside: true,
                        ..self.hit(i, pose.at(), [0.0; 4], 0.0)
                    })
                    .collect())
            }
            QueryRequest::Closest {
                point,
                max_distance,
            } => {
                let pose = space.go(wide(*point));
                let spot = Shape::ball(0.0);
                let most = f64::from(*max_distance);
                let near = self.world.nearest(&spot, &pose, most, 1.0, &|i| !open(i));
                Ok((near.into_iter())
                    .map(|(i, found)| {
                        let far = found.distance.max(0.0);
                        let mut hit = self.hit(i, found.at, pose.along(found.away), far);
                        hit.started_inside = found.distance <= 0.0;
                        hit
                    })
                    .collect())
            }
        }
    }

    /// The way out of the surface a line of sight met, in the space around.
    pub fn out_of(&self, i: usize, met: &super::kernel::volume::Sighted) -> V4 {
        let space = self.space();
        let on = self.world.others[i].pose;
        let local = space.back(&on).of(met.at);
        let there = space.times(&on, &space.go(space.log(local).along));
        there.along(met.normal)
    }

    /// How far a shape is from a thing, if it is no more than `most`.
    pub(super) fn apart(&self, shape: &Shape, pose: &Pose, i: usize, most: f64) -> Option<f64> {
        let space = self.space();
        let other = &self.world.others[i];
        let reach = shape.reach(space) + other.shape.reach(space) + most;
        if space.distance(pose.at(), other.pose.at()) > reach {
            return None;
        }
        let far = gap(space, shape, pose, &other.shape, &other.pose).distance;
        (far <= most).then_some(far)
    }

    /// Everything a thing touches or is inside of, by index.
    pub fn touching(&self, i: usize) -> Vec<usize> {
        let me = &self.things[i];
        if !me.enabled {
            return Vec::new();
        }
        let mine = self.world.others[i];
        (0..self.things.len())
            .filter(|&j| {
                let other = &self.things[j];
                let near = if me.trigger || other.trigger {
                    0.0
                } else {
                    0.03
                };
                j != i
                    && other.enabled
                    && self.root(&other.actor) != self.root(&me.actor)
                    && pair_collides(&me.filter, &other.filter, &self.layers, Mode::ThreeD)
                    && self.apart(&mine.shape, &mine.pose, j, near).is_some()
            })
            .collect()
    }

    /// The straight way from one actor to another, in the first one's own
    /// directions. `None` where every way is as short.
    pub fn way(&self, from: &str, to: &str) -> Option<(V3, f64)> {
        let log = self.space().way(self.pose(from)?, self.pose(to)?.at());
        (log.way == Way::One).then_some((log.along, log.distance))
    }
}

impl QueryService for SpaceWorld {
    fn run(&self, request: &QueryRequest, filter: &QueryFilter, limit: usize) -> QueryOutcome {
        match self.ask(request, filter) {
            Ok(hits) => QueryOutcome::finish(hits, limit),
            Err(why) => QueryOutcome::failed(why),
        }
    }
}

pub(super) fn capsule(spec: &MoverSpec) -> Shape {
    Shape::capsule(spec.radius.into(), spec.height.into())
}

pub(super) const NOBODY: ColliderFilter = ColliderFilter {
    layer: 1,
    overrides: crate::physics::spec::LayerOverrides {
        include: 0,
        exclude: 0,
        priority: 0,
    },
    legacy_mask: None,
};
