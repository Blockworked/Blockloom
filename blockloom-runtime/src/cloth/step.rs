//! Pin targets, contact admission and particle samples share the rigid event clock.
mod curve;
mod lining;
mod motion;
mod socket;
mod visibility;
mod witness;
use super::*;
use crate::doorways3::{Doorways3, short_spin};
use bevy::platform::collections::HashSet;
use bevy_rapier3d::rapier::{
    dynamics::SoftBodyHandle,
    geometry::{Collider, ColliderHandle},
    math::Pose,
};
use motion::Chords;
use rp::{RapierContextColliders as Shapes, RapierRigidBodySet as Bodies};
use socket::Sockets;
use visibility::Window;

type Result<T> = std::result::Result<T, &'static str>;

#[derive(Default)]
pub(crate) struct Admission {
    active: HashSet<ColliderHandle>,
    openings: bevy::platform::collections::HashMap<
        ColliderHandle,
        (Side, blockloom_core::physics::doorway3::Opening3),
    >,
    touching: HashSet<(ColliderHandle, ColliderHandle)>,
}

impl Admission {
    pub(crate) fn allows(&self, a: ColliderHandle, b: ColliderHandle) -> bool {
        if self.active.is_empty() {
            return true;
        }
        let (sheet, other) = match (self.active.contains(&a), self.active.contains(&b)) {
            (true, false) => (a, b),
            (false, true) => (b, a),
            (true, true) => {
                return self.touching.contains(&(a, b)) || self.touching.contains(&(b, a));
            }
            (false, false) => return true,
        };
        self.touching.contains(&(sheet, other))
    }
}

struct Sheet {
    handle: SoftBodyHandle,
    collider: ColliderHandle,
    route: Option<portal::Route>,
    owner: Entity,
    generation: u64,
    report: Measurement,
    revision: u64,
    start: Vec<Vec3>,
    sockets: Sockets,
    pin_bend: f32,
    acceleration: Vec3,
    damping: f32,
    margin: f32,
    faces: Arc<[[u32; 3]]>,
    prescribed: Arc<[[u32; 3]]>,
    ignored: HashSet<ColliderHandle>,
    initial: bool,
}

#[derive(Clone, Copy)]
pub(crate) struct Slice {
    pub start: f64,
    pub clock: f64,
    pub duration: f32,
    pub tick_length: f32,
    pub fraction: f32,
    pub gravity: Vec3,
}

pub(crate) struct Cut {
    pub fraction: f32,
    pub crossing: Option<(Entity, usize)>,
}

pub(crate) struct Tick {
    max_interval: f32,
    sheets: Vec<Sheet>,
}

const LOST: &str = "Cloth binding changed: reset and rebind the surface";
const BAD_STATE: &str = "Invalid cloth particles: reduce forces or reset the surface";
const UNSUPPORTED: &str = "Unsupported cloth contact: use a sphere, box or capsule";

impl Tick {
    pub(crate) fn begin(world: &World, bodies: &Bodies, shapes: &Shapes, dt: f32) -> Result<Self> {
        let mut sheets = Vec::new();
        let mut max_interval = f32::INFINITY;
        for (&entity, &handle) in bodies.entity2soft_body() {
            let b = world.get::<Body>(entity).ok_or(LOST)?;
            let surface = world.get::<Surface>(b.owner).ok_or(LOST)?;
            let spec = &surface.spec;
            max_interval = max_interval.min(spec.interval_limit(dt)?);
            let sb = &bodies.soft_bodies[handle];
            let route = b
                .portal
                .map(|p| {
                    p.resolve(world.resource::<Doorways3>(), shapes, sb)
                        .ok_or(LOST)
                })
                .transpose()?;
            let generation = entity.to_bits();
            if !sb.is_enabled()
                || surface.generation != Some(generation)
                || sb.num_particles() != (spec.grid[0] * spec.grid[1]) as usize
                || sb.boundary() != b.faces.as_ref()
                || sb.particle_attachments().len() != if b.dynamic { b.anchors.len() } else { 0 }
            {
                return Err(LOST);
            }
            let sockets = Sockets::begin(world, entity, b, bodies, sb)?;
            let collider = sb.meshes().next().ok_or(LOST)?.collider();
            let mut ignored = HashSet::new();
            let layers = world.resource::<crate::physics_install::PhysicsLayers>();
            for (h, _) in shapes.colliders.iter() {
                if let Some(other) = shapes.collider_entity(h)
                    && (world.get::<crate::doorways::DoorProxy>(other).is_some()
                        || !crate::physics_install::pair_allowed(
                            layers,
                            world.get::<PlannedCollider>(entity),
                            world.get::<PlannedCollider>(other),
                        ))
                {
                    ignored.insert(h);
                }
            }
            sheets.push(Sheet {
                route,
                ignored,
                initial: surface.frame.is_none(),
                owner: b.owner,
                handle,
                collider,
                generation,
                report: Measurement::default(),
                revision: b.revision,
                start: sb.particle_positions().collect(),
                sockets,
                pin_bend: 0.,
                acceleration: spec.wind.into(),
                damping: spec.damping,
                margin: spec.margin,
                faces: b.faces.clone(),
                prescribed: b.prescribed.clone(),
            });
        }
        sheets.sort_by_key(|s| s.owner);
        Ok(Self {
            max_interval,
            sheets,
        })
    }

    pub(crate) fn interval(&self, duration: f32) -> f32 {
        // Share one clock across all participants. Avoid a tiny final interval after a cut.
        let count = (duration / self.max_interval - 1e-5).ceil().max(1.);
        duration / count
    }

    pub(crate) fn drive(&mut self, bodies: &mut Bodies, slice: Slice) -> Result<()> {
        for sheet in &mut self.sheets {
            sheet.pin_bend = sheet.sockets(bodies, slice)?;
            sheet.forces(&mut bodies.soft_bodies[sheet.handle], slice)?;
        }
        Ok(())
    }

    // Hold out speculative hits. The solved free path decides when a separated pair enters.
    pub(crate) fn admit(&self, world: &mut World, bodies: &Bodies, shapes: &Shapes) -> Result<()> {
        if self.sheets.is_empty() {
            return Ok(());
        }
        let mut admission = Admission::default();
        let doors = world.resource::<Doorways3>();
        for sheet in &self.sheets {
            let mut start: Vec<_> = bodies.soft_bodies[sheet.handle]
                .particle_positions()
                .collect();
            let observer =
                Chords::new(sheet, &bodies.soft_bodies[sheet.handle], doors.elapsed).observer();
            observe(&mut start, observer, doors.elapsed);
            let bounds = Envelope::new(&start, &start, sheet.margin);
            let window = Window::new(sheet.route, observer, doors.elapsed, 0.);
            admission.active.insert(sheet.collider);
            if let Some(route) = sheet.route {
                admission.active.insert(route.image);
                let p = route.binding;
                let lips = p.rest.sample(p.motion, doors.elapsed).door.openings;
                admission
                    .openings
                    .insert(sheet.collider, (p.side, lips[p.side as usize]));
                admission
                    .openings
                    .insert(route.image, (p.side.other(), lips[p.side.other() as usize]));
            }
            for (h, obstacle, side) in sheet.obstacles(doors, bodies, shapes) {
                let at = obstacle_pose(obstacle, bodies);
                let relative = relative(observer, side);
                let at = relative.map_or(at, |r| r.lift(doors.elapsed, at));
                if !bounds.overlaps(obstacle, at, at, 0., window, relative.is_some()) {
                    continue;
                }
                let view =
                    Window::trim(window, relative.is_some(), &start, &start, &sheet.faces, 0.);
                if matches!(
                    sweep::inspect(
                        &view.start,
                        &view.end,
                        &view.faces,
                        sheet.margin + obstacle.contact_skin(),
                        obstacle.shape(),
                        at,
                        at
                    ),
                    sweep::Outcome::Touching
                ) {
                    admission
                        .touching
                        .insert((side.map_or(sheet.collider, |r| r.image), h));
                }
            }
        }
        self.pairs(
            bodies,
            bodies,
            shapes,
            doors.elapsed,
            0.,
            Some(&mut admission),
        )?;
        world.resource_mut::<Doorways3>().admission = admission;
        Ok(())
    }

    pub(crate) fn verify(
        &self,
        bodies: &Bodies,
        shapes: &Shapes,
        solved: &Bodies,
        doors: &Doorways3,
        dt: f32,
        gravity: Vec3,
    ) -> Result<Option<Cut>> {
        let mut fraction = 1_f32;
        let mut crossing = (1_f32, None);
        for sheet in &self.sheets {
            let mut start: Vec<_> = bodies.soft_bodies[sheet.handle]
                .particle_positions()
                .collect();
            let end = &solved.soft_bodies[sheet.handle];
            let mut next: Vec<_> = end.particle_positions().collect();
            if !end.is_enabled()
                || !next.iter().all(|p| p.is_finite())
                || !end.particle_velocities().all(|v| v.is_finite())
            {
                return Err(BAD_STATE);
            }
            let chords = Chords::new(sheet, &bodies.soft_bodies[sheet.handle], doors.elapsed);
            if let Some(route) = sheet.route {
                let binding = route.binding;
                // A static isometry preserving acceleration changes no particle equation.
                // Keep the full rim sweep even when no time split is necessary.
                let force = sheet.acceleration + gravity;
                let split_particles = binding.changes_frame()
                    || !(route.frame(0.).pose.rotation * force).abs_diff_eq(force, 1e-6);
                match aperture::inspect(
                    &start,
                    &next,
                    &sheet.faces,
                    sheet.margin + sheet.pin_bend,
                    binding.rest,
                    binding.motion,
                    binding.side,
                    doors.elapsed,
                    dt,
                    split_particles,
                    |i| chords.far(i),
                ) {
                    aperture::Outcome::Clear => {}
                    aperture::Outcome::Blocked(_) if sheet.pin_bend > curve::RESOLUTION => {
                        fraction = fraction.min(0.9 * (curve::RESOLUTION / sheet.pin_bend).sqrt());
                    }
                    aperture::Outcome::Blocked(f) => {
                        if f * dt <= 1e-6 {
                            return Err(
                                "Cloth at the portal rim: widen the opening or change the pin path",
                            );
                        }
                        fraction = fraction.min(f * 0.99);
                    }
                    aperture::Outcome::Cross(f, i) => {
                        if f < crossing.0 {
                            crossing = (f, Some((sheet.owner, i)));
                        }
                    }
                    aperture::Outcome::Refine(f) => fraction = fraction.min(f),
                }
            }
            let observer = chords.observer();
            let bend = sheet.pin_bend
                + sheet.route.map_or(0., |r| {
                    curve::particles(
                        r,
                        &chords,
                        observer.is_some(),
                        doors.elapsed,
                        dt,
                        &start,
                        &next,
                    )
                });
            observe(&mut start, observer, doors.elapsed);
            observe(&mut next, observer, doors.elapsed + f64::from(dt));
            let window = Window::new(sheet.route, observer, doors.elapsed, dt);
            let bounds = Envelope::new(&start, &next, sheet.margin);
            for (h, obstacle, side) in sheet.obstacles(doors, bodies, shapes) {
                let peer = side.map_or(sheet.collider, |r| r.image);
                let side = relative(observer, side);
                let from = obstacle_pose(obstacle, bodies);
                let to = obstacle_pose(obstacle, solved);
                let pad = bend
                    + curve::deviation(obstacle, bodies, solved, from, to, side, doors.elapsed, dt);
                if !pad.is_finite() {
                    fraction = fraction.min(0.5);
                    continue;
                }
                let from = side.map_or(from, |r| r.lift(doors.elapsed, from));
                let to = side.map_or(to, |r| r.lift(doors.elapsed + f64::from(dt), to));
                if !bounds.overlaps(obstacle, from, to, pad, window, side.is_some()) {
                    continue;
                }
                use sweep::Outcome;
                let margin = sheet.margin + obstacle.contact_skin();
                let view = Window::trim(window, side.is_some(), &start, &next, &sheet.faces, pad);
                match sweep::padded(
                    &view.start,
                    &view.end,
                    &view.faces,
                    margin,
                    obstacle.shape(),
                    from,
                    to,
                    pad,
                ) {
                    Outcome::Clear => {}
                    Outcome::Unsupported => return Err(UNSUPPORTED),
                    // A real touch at the left endpoint has no earlier root to refine.
                    Outcome::Hit(_) | Outcome::Refine(_) if pad > curve::RESOLUTION => {
                        fraction = fraction.min(0.9 * (curve::RESOLUTION / pad).sqrt());
                    }
                    Outcome::Hit(f) | Outcome::Refine(f) => fraction = fraction.min(f),
                    Outcome::Touching => {
                        // Tangential exposure can precede a geometric contact root.
                        if view.motion > curve::RESOLUTION && !doors.admission.allows(peer, h) {
                            fraction = fraction.min(0.5);
                            continue;
                        }
                        if sheet.initial && sheet.report.segments == 0 && {
                            let initial = Window::new(sheet.route, observer, doors.elapsed, 0.);
                            let view = Window::trim(
                                initial,
                                side.is_some(),
                                &start,
                                &start,
                                &sheet.faces,
                                0.,
                            );
                            sweep::inspect(
                                &view.start,
                                &view.end,
                                &view.faces,
                                margin * 0.9,
                                obstacle.shape(),
                                from,
                                from,
                            ) == Outcome::Touching
                        } {
                            return Err(
                                "Cloth starts inside an obstacle: separate it from the surface",
                            );
                        }
                        if obstacle
                            .parent()
                            .is_none_or(|h| !bodies.bodies[h].is_dynamic())
                            && !sheet.prescribed.is_empty()
                            && {
                                let pins = Window::trim(
                                    window,
                                    side.is_some(),
                                    &start,
                                    &next,
                                    &sheet.prescribed,
                                    pad,
                                );
                                sweep::blocked(
                                    &pins.faces,
                                    &pins.start,
                                    &pins.end,
                                    margin + pad / 0.9,
                                    obstacle.shape(),
                                    from,
                                    to,
                                )
                            }
                        {
                            return Err(
                                "Cloth pins trapped in an obstacle: change the pin path or the collision layers",
                            );
                        }
                        let bounds = obstacle.shape().compute_local_aabb();
                        let half = bounds.half_extents();
                        let angular = if obstacle.shape().as_ball().is_some() {
                            0.
                        } else {
                            short_spin(from.rotation, to.rotation).length()
                                * (bounds.center().length() + half.length())
                        };
                        // Keep path curvature in the travel budget even for an active row.
                        let travel = from.translation.distance(to.translation) + angular + 2. * pad;
                        let step = 0.5 * half.min_element().max(sheet.margin);
                        if travel > step * 1.001 {
                            fraction = fraction.min(step / travel);
                        }
                    }
                }
            }
        }
        fraction = fraction.min(self.pairs(bodies, solved, shapes, doors.elapsed, dt, None)?);
        Ok(if crossing.0 < fraction {
            Some(Cut {
                fraction: crossing.0,
                crossing: crossing.1,
            })
        } else {
            (fraction < 1.).then_some(Cut {
                fraction,
                crossing: None,
            })
        })
    }

    pub(crate) fn accepted(
        &mut self,
        elapsed: f32,
        slice: Slice,
        start: &Bodies,
        bodies: &Bodies,
        shapes: &Shapes,
        simulation: &rp::RapierContextSimulation,
    ) -> (crate::contacts::MappedPairs, bool) {
        let mut crossed = false;
        let hits = self.capture(slice.clock, start, bodies, shapes, simulation);
        for sheet in &mut self.sheets {
            let sb = &bodies.soft_bodies[sheet.handle];
            let before = sheet.report.crossings;
            sheet.measure(
                elapsed,
                slice,
                &start.soft_bodies[sheet.handle],
                sb,
                simulation,
            );
            let report = &mut sheet.report;
            crossed |= report.crossings != before;
            report.segments += 1;
            for edge in sb.edges() {
                let [a, b] = edge.vertices.map(|i| &sb.particles()[i as usize]);
                let d = b.position() - a.position();
                if edge.kind == bevy_rapier3d::rapier::dynamics::SoftBodyEdgeKind::Structural {
                    report.peak_strain = report
                        .peak_strain
                        .max((d.length() / edge.rest_length - 1.).abs());
                }
                if a.is_pinned() != b.is_pinned() {
                    let f = d.normalize_or_zero() * edge.impulse();
                    let impulse = if a.is_pinned() { -f } else { f };
                    report.anchor_impulse += impulse;
                    let anchor = if a.is_pinned() { a } else { b };
                    report.pin_work += impulse.dot(anchor.velocity());
                }
            }
        }
        (hits, crossed)
    }

    pub(crate) fn publish(self, world: &mut World, fraction: f32) {
        if self.sheets.is_empty() {
            return;
        }
        let mut doors = world.resource_mut::<Doorways3>();
        doors.admission = Admission::default();
        let mut query = world.query::<&Bodies>();
        for sheet in self.sheets {
            sheet.sockets.publish(world, fraction);
            world.entity_mut(sheet.owner).insert(sheet.report);
            let current = query.single(world).unwrap().soft_bodies[sheet.handle]
                .particle_positions()
                .collect();
            if let Some(mut surface) = world.get_mut::<Surface>(sheet.owner)
                && surface.generation == Some(sheet.generation)
            {
                let tick = surface.frame.as_ref().map_or(1, |f| f.tick + 1);
                surface.frame = Some(Arc::new(Frame {
                    tick,
                    current,
                    previous: sheet.start,
                    revision: sheet.revision,
                    side: sheet.route.map(|r| r.binding.side),
                    generation: sheet.generation,
                }));
            }
        }
    }
}

fn observe(points: &mut [Vec3], observer: Option<portal::Route>, time: f64) {
    if let Some(route) = observer {
        let pose = route.frame(time).pose;
        for point in points {
            *point = pose * *point;
        }
    }
}

// Reversing the cast changes no collider or solver identity.
fn relative(observer: Option<portal::Route>, side: Option<portal::Route>) -> Option<portal::Route> {
    match (observer, side) {
        (None, _) => side,
        (Some(_), Some(_)) => None,
        (Some(mut route), None) => {
            route.binding.side = route.binding.side.other();
            Some(route)
        }
    }
}

fn obstacle_pose(c: &Collider, set: &Bodies) -> Pose {
    c.parent().map_or(*c.position(), |h| {
        *set.bodies[h].position() * c.position_wrt_parent().copied().unwrap_or_default()
    })
}

impl Sheet {
    fn obstacles<'a>(
        &self,
        doors: &'a Doorways3,
        bodies: &'a Bodies,
        shapes: &'a Shapes,
    ) -> impl Iterator<Item = (ColliderHandle, &'a Collider, Option<portal::Route>)> {
        let own = &shapes.colliders[self.collider];
        shapes
            .colliders
            .iter()
            .filter(move |(h, co)| {
                !self.ignored.contains(h)
                    && co.is_enabled()
                    && !co.is_sensor()
                    && own.collision_groups().test(co.collision_groups())
                    && own.solver_groups().test(co.solver_groups())
                    && co
                        .parent()
                        .is_none_or(|h| !bodies.bodies[h].is_soft_frame())
            })
            .filter_map(move |(h, co)| {
                let side = match self.route {
                    Some(route) => route.owns(doors, co, bodies)?.then_some(route),
                    None => None,
                };
                Some((h, co, side))
            })
    }
}

// Enclose every linear node trajectory before checking individual faces.
struct Envelope {
    margin: f32,
    lo: Vec3,
    hi: Vec3,
}

impl Envelope {
    fn new(a: &[Vec3], b: &[Vec3], margin: f32) -> Self {
        let mut lo = a[0];
        let mut hi = lo;
        for &p in a.iter().chain(b) {
            lo = lo.min(p);
            hi = hi.max(p);
        }
        Self {
            lo,
            hi,
            margin: margin + 0.0001,
        }
    }

    fn overlaps(
        &self,
        co: &Collider,
        a: Pose,
        b: Pose,
        pad: f32,
        window: Option<Window>,
        other: bool,
    ) -> bool {
        let bound = co.shape().compute_aabb(&a);
        let (lo, hi) = if a.rotation == b.rotation {
            let velocity = b.translation - a.translation;
            (
                bound.mins + velocity.min(Vec3::ZERO),
                bound.maxs + velocity.max(Vec3::ZERO),
            )
        } else {
            let r =
                Vec3::splat(bound.half_extents().length() + bound.center().distance(a.translation));
            (
                a.translation.min(b.translation) - r,
                a.translation.max(b.translation) + r,
            )
        };
        let skin = Vec3::splat(co.contact_skin() + pad + self.margin);
        let lo = (lo - skin).max(self.lo);
        let hi = (hi + skin).min(self.hi);
        lo.cmple(hi).all() && !window.is_some_and(|w| w.hidden(lo, hi, other))
    }
}
