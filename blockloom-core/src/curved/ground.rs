//! A scene standing on curved ground, and everything the engine asks of it.
//!
//! Walking, queries, the camera's boom, pointing and laying things down all
//! come here, so they can't disagree about what is where. The engine only
//! tells it where actors are and applies what it answers.

use super::kernel::{
    self, Body, Face, Met, Outline, Place, Point, Rest, Sight, Solid, Space, Stand, walk,
};
use super::{Geometry, place_of, upright};
use crate::physics::controller::{
    CharacterControllerSpec, ControllerService, RawHit, StepOutcome, StepRequest,
};
use crate::physics::geometry::Solid3;
use crate::physics::query::{
    QueryFilter, QueryHit, QueryOutcome, QueryRequest, QueryService, QueryShape,
};
use crate::physics::spec::Axis;
use crate::physics::{
    ColliderFilter, ColliderId, LayerSettings, PhysicsPlan, PlannedShape, layer_bit, pair_collides,
};
use crate::project::Actor;
use crate::scene::{Mode, Visual};
use std::collections::HashMap;

/// One solid of the scene and whose it is.
#[derive(Debug, Clone)]
pub struct Thing {
    pub id: ColliderId,
    pub actor: String,
    /// The actor whose body carries it; nobody's for scenery.
    pub body: Option<String>,
    pub filter: ColliderFilter,
    pub trigger: bool,
    pub queryable: bool,
    pub enabled: bool,
    /// The capsule of a CharacterController.
    pub walker: bool,
    outline: Outline,
    /// Its underside and top over its actor's own height.
    span: [f64; 2],
}

/// One answer to looking somewhere.
#[derive(Debug, Clone, PartialEq)]
pub struct Look {
    pub thing: usize,
    pub actor: String,
    /// 0 for the near sight of it, 1 for the sight of its far side past the
    /// other end of a ball, and so on.
    pub pass: u32,
    /// Metres along the line of sight.
    pub distance: f64,
    /// Where, as an actor's position reads.
    pub point: [f32; 3],
}

/// Curved ground with a scene on it.
#[derive(Debug, Clone)]
pub struct Ground {
    pub geometry: Geometry,
    pub gravity: [f32; 3],
    pub timestep: f32,
    space: Space,
    things: Vec<Thing>,
    solids: Vec<Solid>,
    by_actor: HashMap<String, Vec<usize>>,
    /// Where each actor was last said to be: position and turn.
    spots: HashMap<String, ([f32; 3], f32)>,
    layers: LayerSettings,
    askers: HashMap<String, ColliderFilter>,
    /// What is being carried, and by whom.
    held: HashMap<String, String>,
}

/// The outline and height of one planned collider, or why it can't be one.
pub(super) fn shape_of(
    shape: &PlannedShape,
    position: [f32; 3],
    rotation: [f32; 4],
    round: bool,
) -> Result<(Outline, [f64; 2]), &'static str> {
    let PlannedShape::Three(solid) = shape else {
        return Err("use a Box or an upright Capsule collider");
    };
    if position[0].abs() > 1e-4 || position[2].abs() > 1e-4 {
        return Err("center its collider on the actor: only the height may be offset");
    }
    let (turn, up) = upright(rotation);
    if !up || turn.abs() > 1e-4 {
        return Err("turn the actor instead of its collider");
    }
    let at = f64::from(position[1]);
    let (outline, half) = match *solid {
        Solid3::Cuboid { half } if round => (
            Outline::Disc {
                radius: f64::from(half[0].max(half[2])),
            },
            f64::from(half[1]),
        ),
        Solid3::Cuboid { half } => (
            Outline::of_box(f64::from(half[0]), f64::from(half[2])),
            f64::from(half[1]),
        ),
        Solid3::Capsule {
            axis: Axis::Y,
            half_segment,
            radius,
        } => (
            Outline::Disc {
                radius: f64::from(radius),
            },
            f64::from(half_segment + radius),
        ),
        _ => return Err("use a Box or an upright Capsule collider"),
    };
    Ok((outline, [at - half, at + half]))
}

/// A Plane is a round floor in a curved world, as wide as its longer side: a
/// square can't lie flat and square there.
pub fn is_round_floor(actor: &Actor) -> bool {
    matches!(actor.visual(), Some(Visual::Plane { .. }))
}

/// The drum a CharacterController walks as.
fn drum(spec: &CharacterControllerSpec) -> (f64, [f64; 2]) {
    let radius = f64::from(spec.radius);
    let half = f64::from(spec.height).max(radius * 2.0) * 0.5;
    let middle = f64::from(spec.center[1]);
    (radius, [middle - half, middle + half])
}

fn spun(v: [f64; 2], turned: f64) -> [f64; 2] {
    let (s, c) = turned.sin_cos();
    [v[0] * c - v[1] * s, v[0] * s + v[1] * c]
}

impl Ground {
    /// The scene as its plan has it. What the plan holds that can't stand on
    /// curved ground is left out here: [`super::check`] refuses those first.
    pub fn new(
        geometry: &Geometry,
        actors: &[Actor],
        plan: &PhysicsPlan,
        layers: &LayerSettings,
    ) -> Self {
        let mut geometry = *geometry;
        geometry.normalize();
        let mut ground = Self {
            space: geometry.space(),
            geometry,
            gravity: [0.0, -9.81, 0.0],
            timestep: 1.0 / 60.0,
            things: Vec::new(),
            solids: Vec::new(),
            by_actor: HashMap::new(),
            spots: HashMap::new(),
            layers: layers.clone(),
            askers: HashMap::new(),
            held: HashMap::new(),
        };
        let floors: Vec<&str> = (actors.iter())
            .filter(|a| is_round_floor(a))
            .map(|a| a.id.as_str())
            .collect();
        for planned in &plan.colliders {
            let round = floors.contains(&planned.actor.as_str());
            let Ok((outline, span)) =
                shape_of(&planned.shape, planned.position, planned.rotation, round)
            else {
                continue;
            };
            ground.add(Thing {
                id: planned.collider.clone(),
                actor: planned.actor.clone(),
                body: planned.body_actor.clone(),
                filter: planned.filter,
                trigger: planned.trigger,
                queryable: planned.queryable,
                enabled: planned.enabled,
                walker: false,
                outline,
                span,
            });
        }
        for planned in &plan.controllers {
            let (radius, span) = drum(&planned.spec);
            ground.add(Thing {
                id: ColliderId::from(format!("{}#controller", planned.actor).as_str()),
                actor: planned.actor.clone(),
                body: Some(planned.actor.clone()),
                filter: planned.filter,
                trigger: false,
                queryable: true,
                enabled: planned.spec.enabled && planned.spec.detect_collisions,
                walker: true,
                outline: Outline::Disc { radius },
                span,
            });
        }
        for actor in actors {
            let pose = actor.placement();
            ground.put(&actor.id, pose.position, pose.rotation[1].to_radians());
        }
        ground
    }

    fn add(&mut self, thing: Thing) {
        self.askers
            .entry(thing.actor.clone())
            .or_insert(thing.filter);
        self.by_actor
            .entry(thing.actor.clone())
            .or_default()
            .push(self.things.len());
        self.solids.push(Solid {
            place: Place {
                at: self.space.middle(),
                yaw: 0.0,
            },
            outline: thing.outline,
            low: thing.span[0],
            high: thing.span[1],
        });
        self.things.push(thing);
    }

    pub fn space(&self) -> &Space {
        &self.space
    }

    pub fn things(&self) -> &[Thing] {
        &self.things
    }

    pub fn solids(&self) -> &[Solid] {
        &self.solids
    }

    /// The solids of one actor, by index.
    pub fn of(&self, actor: &str) -> &[usize] {
        self.by_actor.get(actor).map_or(&[], Vec::as_slice)
    }

    /// Where an actor was last put.
    pub fn spot(&self, actor: &str) -> Option<([f32; 3], f32)> {
        self.spots.get(actor).copied()
    }

    pub fn place(&self, position: [f32; 3], yaw: f32) -> Place {
        place_of(&self.space, position, yaw)
    }

    /// Says where an actor is now. Answers whether that is news.
    pub fn put(&mut self, actor: &str, position: [f32; 3], yaw: f32) -> bool {
        if self.spots.get(actor) == Some(&(position, yaw)) {
            return false;
        }
        self.spots.insert(actor.to_string(), (position, yaw));
        let place = self.place(position, yaw);
        let y = f64::from(position[1]);
        for &i in self.by_actor.get(actor).into_iter().flatten() {
            let span = self.things[i].span;
            self.solids[i].place = place;
            self.solids[i].low = y + span[0];
            self.solids[i].high = y + span[1];
        }
        true
    }

    /// Follows a controller whose capsule changed.
    pub fn reshape(&mut self, actor: &str, spec: &CharacterControllerSpec) {
        let (radius, span) = drum(spec);
        for &i in self.by_actor.get(actor).into_iter().flatten() {
            let thing = &mut self.things[i];
            if thing.walker {
                thing.outline = Outline::Disc { radius };
                thing.span = span;
                thing.enabled = spec.enabled && spec.detect_collisions;
                self.solids[i].outline = thing.outline;
            }
        }
        if let Some((position, yaw)) = self.spots.remove(actor) {
            self.put(actor, position, yaw);
        }
    }

    /// Who carries what. Something carried is in nobody's way, though anyone
    /// can still see it.
    pub fn carry(&mut self, item: &str, holder: Option<&str>) {
        match holder {
            Some(holder) => self.held.insert(item.to_string(), holder.to_string()),
            None => self.held.remove(item),
        };
    }

    pub fn holder(&self, item: &str) -> Option<&str> {
        self.held.get(item).map(String::as_str)
    }

    /// Forgets an actor that left the game.
    pub fn remove(&mut self, actor: &str) {
        for i in self.by_actor.remove(actor).into_iter().flatten() {
            self.things[i].enabled = false;
        }
        self.spots.remove(actor);
        self.held.remove(actor);
    }

    /// Goes `along` over the ground from a spot (metres, as an actor's x and z
    /// read there). Where that is, and how far whatever came along turned.
    pub fn travel(&self, position: [f32; 3], along: [f64; 2]) -> ([f32; 3], f64) {
        let from = self.place(position, 0.0).at;
        let (to, turned) = self.space.travel(from, [along[0], -along[1]]);
        let [x, z] = self.space.chart(to);
        ([x as f32, position[1], z as f32], turned)
    }

    /// How far something carried straight from one spot to another turned.
    pub fn turned(&self, from: [f32; 3], to: [f32; 3]) -> f64 {
        self.space
            .turn(self.place(from, 0.0).at, self.place(to, 0.0).at)
    }

    /// The true way over the ground, with the direction it starts in along
    /// the first spot's own x and z. `None` between opposite spots of a ball.
    pub fn way(&self, from: [f32; 3], to: [f32; 3]) -> Option<([f64; 2], f64)> {
        let log = self
            .space
            .log(self.place(from, 0.0).at, self.place(to, 0.0).at);
        (log.way == kernel::Way::One).then_some(([log.along[0], -log.along[1]], log.distance))
    }

    /// Whether a mover of `filter` may pass through a thing.
    fn lets_by(&self, actor: &str, filter: &ColliderFilter, i: usize) -> bool {
        let thing = &self.things[i];
        !thing.enabled
            || thing.trigger
            || thing.actor == actor
            || self.held.contains_key(&thing.actor)
            || !pair_collides(filter, &thing.filter, &self.layers, Mode::ThreeD)
    }

    /// The same rules a query has in the ordinary engine.
    fn admits(&self, i: usize, filter: &QueryFilter) -> bool {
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

    /// What a line of sight meets, nearest first, every time it passes it.
    /// `ahead` points as it would at the eye's own spot.
    pub fn look(
        &self,
        eye: [f32; 3],
        ahead: [f32; 3],
        reach: f64,
        filter: &QueryFilter,
    ) -> Vec<Look> {
        let sight = self.sight(eye, ahead, reach);
        self.met(&sight, filter)
            .into_iter()
            .map(|met| Look {
                thing: met.solid,
                actor: self.things[met.solid].actor.clone(),
                pass: met.pass,
                distance: slant(&sight, met.over),
                point: self.at(&sight, met.over),
            })
            .collect()
    }

    /// The line of sight from an eye. `ahead` points as it would at the eye's
    /// own spot.
    pub fn sight(&self, eye: [f32; 3], ahead: [f32; 3], reach: f64) -> Sight {
        let [x, up, z] = ahead.map(f64::from);
        let over = x.hypot(z).max(1e-9);
        Sight {
            from: self.place(eye, 0.0).at,
            height: f64::from(eye[1]),
            along: if x == 0.0 && z == 0.0 {
                [1.0, 0.0]
            } else {
                [x / over, -z / over]
            },
            climb: up / over,
            reach: reach / (1.0 + (up / over).powi(2)).sqrt(),
        }
    }

    fn met(&self, sight: &Sight, filter: &QueryFilter) -> Vec<Met> {
        let mut out: Vec<Met> = Vec::new();
        for i in 0..self.solids.len() {
            if self.admits(i, filter) {
                let one = std::slice::from_ref(&self.solids[i]);
                out.extend(sight.all(&self.space, one).into_iter().map(|mut met| {
                    met.solid = i;
                    met
                }));
            }
        }
        out.sort_by(|a, b| a.over.total_cmp(&b.over).then(a.solid.cmp(&b.solid)));
        out
    }

    fn at(&self, sight: &Sight, over: f64) -> [f32; 3] {
        let (at, y) = sight.at(&self.space, over);
        let [x, z] = self.space.chart(at);
        [x as f32, y as f32, z as f32]
    }

    fn hit(&self, i: usize, point: [f32; 3], normal: [f64; 3], distance: f64) -> QueryHit {
        let thing = &self.things[i];
        QueryHit {
            actor: thing.actor.clone(),
            body: thing.body.clone(),
            collider: thing.id.clone(),
            subshape: 0,
            point,
            normal: [normal[0] as f32, normal[1] as f32, -normal[2] as f32],
            distance: distance as f32,
            fraction: 0.0,
            started_inside: false,
            trigger: thing.trigger,
        }
    }

    fn line(&self, from: [f32; 3], to: [f32; 3]) -> Result<Sight, String> {
        let spot = |p: [f32; 3]| (self.place(p, 0.0).at, f64::from(p[1]));
        Sight::between(&self.space, spot(from), spot(to)).ok_or_else(|| {
            "Those two spots are opposite each other, so every way is as short: aim at one a little nearer".to_string()
        })
    }

    /// How near an upright capsule or a ball is to a thing, through the air.
    fn apart(&self, at: Point, low: f64, high: f64, i: usize) -> (f64, [f64; 3]) {
        let solid = &self.solids[i];
        let gap = solid.gap(&self.space, at);
        let over = gap.distance.max(0.0);
        let rise = if low > solid.high {
            low - solid.high
        } else if high < solid.low {
            high - solid.low
        } else {
            0.0
        };
        let apart = over.hypot(rise);
        if apart < 1e-9 {
            return (
                gap.distance.max(-1e9).min(0.0),
                [gap.away[0], 0.0, gap.away[1]],
            );
        }
        let n = [
            gap.away[0] * over / apart,
            rise / apart,
            gap.away[1] * over / apart,
        ];
        (apart, n)
    }

    /// The height of the highest floor under a round body, and whose.
    pub fn floor(
        &self,
        actor: &str,
        position: [f32; 3],
        radius: f64,
        most: f64,
    ) -> Option<(f64, usize)> {
        let filter = self.askers.get(actor).copied().unwrap_or(NOBODY);
        kernel::floor_under(
            &self.space,
            &self.solids,
            &|i| self.lets_by(actor, &filter, i),
            self.place(position, 0.0).at,
            radius,
            most,
        )
    }

    /// Lets one solid of an actor straight down from where it is. People
    /// don't count as ground.
    pub fn lay(&self, actor: &str) -> Option<Rest> {
        let &[i] = self.of(actor) else {
            return None;
        };
        let filter = self.things[i].filter;
        let people = |i: usize| {
            let who = self.of(&self.things[i].actor);
            who.iter().any(|&i| self.things[i].walker)
        };
        kernel::drop_onto(
            &self.space,
            &self.solids,
            &|other| people(other) || self.lets_by(actor, &filter, other),
            &self.solids[i],
        )
    }

    /// Everything a mover touches or is inside of, by index: what triggers
    /// feel and what two walkers meeting hear.
    pub fn touching(&self, i: usize) -> Vec<usize> {
        let me = &self.things[i];
        if !me.enabled {
            return Vec::new();
        }
        let close = |j: usize| {
            let (a, b) = (&self.solids[i], &self.solids[j]);
            let near = if me.trigger || self.things[j].trigger {
                0.0
            } else {
                0.03
            };
            if a.low >= b.high + near || b.low >= a.high + near {
                return false;
            }
            let reach = a.outline.reach(&self.space) + b.outline.reach(&self.space);
            self.space.distance(a.place.at, b.place.at) <= reach + near
                && a.clearance(&self.space, b) <= near
        };
        (0..self.things.len())
            .filter(|&j| {
                let other = &self.things[j];
                j != i
                    && other.enabled
                    && other.actor != me.actor
                    && pair_collides(&me.filter, &other.filter, &self.layers, Mode::ThreeD)
                    && close(j)
            })
            .collect()
    }

    fn walk_step(&self, r: &StepRequest) -> Result<(Point, kernel::Step), String> {
        let (position, _) = self
            .spot(r.actor)
            .ok_or("This actor isn't on the curved ground: start the scene again")?;
        let (radius, span) = drum(r.spec);
        let from = self.place(position, 0.0).at;
        let [px, py, pz] = r.pending.map(f64::from);
        let (at, turned) = self.space.travel(from, [px, -pz]);
        let y = f64::from(position[1]) + py;
        let feet = y + span[0];
        let filter = ColliderFilter {
            layer: r.spec.layer,
            overrides: r.spec.layer_overrides,
            legacy_mask: None,
        };
        let skip = |i: usize| {
            !r.spec.detect_collisions
                || self.lets_by(r.actor, &filter, i)
                || r.lift == Some(self.things[i].actor.as_str())
        };
        let grounded =
            kernel::floor_under(&self.space, &self.solids, &skip, at, radius, feet + 0.02)
                .is_some_and(|(top, _)| top > feet - 0.02);
        let body = Body {
            radius,
            height: span[1] - span[0],
            step: f64::from(r.spec.step_offset),
            skin: f64::from(r.spec.skin_width),
        };
        let [dx, dy, dz] = r.displacement.map(f64::from);
        let stand = Stand { at, feet, grounded };
        let step = walk(
            &self.space,
            &self.solids,
            &skip,
            f64::from(self.geometry.edge),
            &body,
            stand,
            spun([dx, -dz], turned),
            dy,
        );
        Ok((from, step))
    }
}

const NOBODY: ColliderFilter = ColliderFilter {
    layer: 1,
    overrides: crate::physics::spec::LayerOverrides {
        include: 0,
        exclude: 0,
        priority: 0,
    },
    legacy_mask: None,
};

fn slant(sight: &Sight, over: f64) -> f64 {
    over * (1.0 + sight.climb * sight.climb).sqrt()
}

impl ControllerService for Ground {
    fn step(&self, r: &StepRequest) -> Result<StepOutcome, String> {
        let (from, step) = self.walk_step(r)?;
        let (position, _) = self.spot(r.actor).unwrap_or_default();
        let (_, span) = drum(r.spec);
        // Where it got to, as one straight way from where the tick began:
        // whoever applies that gets the same spot and the same turn.
        let log = self.space.log(from, step.stand.at);
        let y = step.stand.feet - span[0];
        let [px, py, pz] = r.pending.map(f64::from);
        let effective = [
            log.along[0] - px,
            y - f64::from(position[1]) - py,
            -log.along[1] - pz,
        ];
        let back = |at: Point, along: [f64; 2], up: f64| {
            let [x, y] = spun(along, -self.space.turn(from, at));
            [x as f32, up as f32, -y as f32]
        };
        let hit = |i: usize, at: Point, height: f64, normal: [f32; 3]| {
            let thing = &self.things[i];
            let [x, z] = self.space.chart(at);
            RawHit {
                actor: thing.actor.clone(),
                body: thing.body.clone(),
                collider: thing.id.clone(),
                point: [x as f32, height as f32, z as f32],
                normal,
                applied: effective.map(|v| v as f32),
            }
        };
        let mut hits = Vec::new();
        for touch in &step.touches {
            if let Some(i) = touch.solid {
                let radius = f64::from(r.spec.radius);
                let (side, _) = self
                    .space
                    .travel(touch.at, [-touch.away[0] * radius, -touch.away[1] * radius]);
                let low = step.stand.feet.max(self.solids[i].low);
                hits.push(hit(i, side, low, back(touch.at, touch.away, 0.0)));
            }
        }
        if let Some(i) = step.floor {
            hits.push(hit(i, step.stand.at, step.stand.feet, [0.0, 1.0, 0.0]));
        }
        if let Some(i) = step.ceiling {
            let top = step.stand.feet + span[1] - span[0];
            hits.push(hit(i, step.stand.at, top, [0.0, -1.0, 0.0]));
        }
        Ok(StepOutcome {
            effective: effective.map(|v| v as f32),
            grounded: step.stand.grounded,
            stepped: step.stepped,
            hits,
            ..StepOutcome::default()
        })
    }

    fn gravity(&self) -> [f32; 3] {
        self.gravity
    }

    fn timestep(&self) -> f32 {
        self.timestep
    }

    fn mode(&self) -> Mode {
        Mode::ThreeD
    }
}

impl QueryService for Ground {
    fn run(&self, request: &QueryRequest, filter: &QueryFilter, limit: usize) -> QueryOutcome {
        match self.ask(request, filter) {
            Ok(hits) => QueryOutcome::finish(hits, limit),
            Err(why) => QueryOutcome::failed(why),
        }
    }
}

impl Ground {
    /// A ball or an upright capsule as its radius and half its straight part.
    fn round(shape: &QueryShape) -> Result<(f64, f64), String> {
        match shape {
            QueryShape::Ball { radius } => Ok((f64::from(*radius), 0.0)),
            QueryShape::Capsule {
                radius,
                half_height,
                rotation,
            } if upright(*rotation).1 => {
                Ok((f64::from(*radius), f64::from(*half_height)))
            }
            _ => Err("Only a ball or an upright capsule can be swept over curved ground: use one of those".into()),
        }
    }

    fn ask(&self, request: &QueryRequest, filter: &QueryFilter) -> Result<Vec<QueryHit>, String> {
        match request {
            QueryRequest::Ray { from, to, all } => {
                let sight = self.line(*from, *to)?;
                let mut hits = self.hits_on(&sight, filter, |_| (0.0, 0.0));
                if !all {
                    hits.truncate(1);
                }
                Ok(hits)
            }
            QueryRequest::Cast { shape, from, to } => {
                let (radius, half) = Self::round(shape)?;
                let sight = self.line(*from, *to)?;
                // What is carried is out of the way of anything that moves.
                let mut hits = self.hits_on(&sight, filter, |i| {
                    if self.held.contains_key(&self.things[i].actor) {
                        (f64::NAN, 0.0)
                    } else {
                        (radius, half)
                    }
                });
                hits.truncate(1);
                Ok(hits)
            }
            QueryRequest::Overlap { shape, at } => {
                let spot = self.place(*at, 0.0).at;
                let y = f64::from(at[1]);
                if let QueryShape::Box { half, rotation } = shape {
                    let (turn, up) = upright(*rotation);
                    if !up {
                        return Err(
                            "A box over curved ground stands upright: turn it about y only".into(),
                        );
                    }
                    let mine = Solid {
                        place: self.place(*at, turn),
                        outline: Outline::of_box(f64::from(half[0]), f64::from(half[2])),
                        low: y - f64::from(half[1]),
                        high: y + f64::from(half[1]),
                    };
                    return Ok(self
                        .open(filter)
                        .filter(|&i| {
                            let other = &self.solids[i];
                            mine.low <= other.high
                                && other.low <= mine.high
                                && mine.clearance(&self.space, other) <= 0.0
                        })
                        .map(|i| self.inside(i, *at))
                        .collect());
                }
                let (radius, half) = Self::round(shape)?;
                Ok(self
                    .open(filter)
                    .filter(|&i| self.apart(spot, y - half, y + half, i).0 <= radius)
                    .map(|i| self.inside(i, *at))
                    .collect())
            }
            QueryRequest::Closest {
                point,
                max_distance,
            } => {
                let spot = self.place(*point, 0.0).at;
                let y = f64::from(point[1]);
                let mut best: Option<QueryHit> = None;
                for i in self.open(filter) {
                    let (apart, normal) = self.apart(spot, y, y, i);
                    let apart = apart.max(0.0);
                    if apart > f64::from(*max_distance)
                        || best
                            .as_ref()
                            .is_some_and(|b| f64::from(b.distance) <= apart)
                    {
                        continue;
                    }
                    let (near, _) = self
                        .space
                        .travel(spot, [-normal[0] * apart, -normal[2] * apart]);
                    let [x, z] = self.space.chart(near);
                    let at = [x as f32, (y - normal[1] * apart) as f32, z as f32];
                    let mut hit = self.hit(i, at, normal, apart);
                    hit.started_inside = apart == 0.0;
                    best = Some(hit);
                }
                Ok(best.into_iter().collect())
            }
        }
    }

    fn open<'a>(&'a self, filter: &'a QueryFilter) -> impl Iterator<Item = usize> + 'a {
        (0..self.things.len()).filter(move |&i| self.admits(i, filter))
    }

    fn inside(&self, i: usize, at: [f32; 3]) -> QueryHit {
        QueryHit {
            started_inside: true,
            ..self.hit(i, at, [0.0; 3], 0.0)
        }
    }

    /// Everything on a line, each thing grown by what `grow` says: a radius
    /// and half a straight part. Not a number leaves it out. Corners grow
    /// square, so a sweep stops a little early there, never late.
    fn hits_on(
        &self,
        sight: &Sight,
        filter: &QueryFilter,
        grow: impl Fn(usize) -> (f64, f64),
    ) -> Vec<QueryHit> {
        let mut out = Vec::new();
        for i in self.open(filter) {
            let (radius, half) = grow(i);
            if radius.is_nan() {
                continue;
            }
            let mut solid = self.solids[i];
            solid.low -= radius + half;
            solid.high += radius + half;
            solid.outline = match solid.outline {
                Outline::Disc { radius: r } => Outline::Disc { radius: r + radius },
                Outline::Strip { half, across } => Outline::Strip {
                    half: [half[0] + radius, half[1] + radius],
                    across,
                },
            };
            let Some(met) = sight.meets(&self.space, i, &solid) else {
                continue;
            };
            let normal = sight.normal(&self.space, &solid, &met);
            let distance = slant(sight, met.over);
            let mut hit = self.hit(i, self.at(sight, met.over), normal, distance);
            hit.fraction = (met.over / sight.reach) as f32;
            hit.started_inside = met.inside || met.face == Face::Within;
            out.push(hit);
        }
        out.sort_by(QueryHit::order);
        out
    }
}
