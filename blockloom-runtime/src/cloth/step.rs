//! Pin targets, contact admission and particle samples share the rigid event clock.
use super::*;
use bevy::platform::collections::HashSet;
use bevy_rapier3d::rapier::{
    dynamics::SoftBodyHandle,
    geometry::{Collider, ColliderHandle},
    math::Pose,
};
use rp::{RapierContextColliders as Shapes, RapierRigidBodySet as Bodies};

type Result<T> = std::result::Result<T, &'static str>;

#[derive(Resource, Default)]
pub(crate) struct Admission {
    active: HashSet<ColliderHandle>,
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
            _ => return true,
        };
        self.touching.contains(&(sheet, other))
    }
}

struct Sheet {
    handle: SoftBodyHandle,
    collider: ColliderHandle,
    owner: Entity,
    generation: u64,
    report: Measurement,
    revision: u64,
    start: Vec<Vec3>,
    pins: Vec<(usize, Vec3)>,
    acceleration: Vec3,
    margin: f32,
    faces: Vec<[u32; 3]>,
    ignored: HashSet<ColliderHandle>,
    initial: bool,
}

#[derive(Default)]
pub(crate) struct Tick {
    sheets: Vec<Sheet>,
}

const LOST: &str = "Cloth binding changed: reset and rebind the surface";
const BAD_STATE: &str = "Invalid cloth particles: reduce forces or reset the surface";
const UNSUPPORTED: &str = "Unsupported cloth contact: use a sphere, box or capsule";
const MAX_INTERVAL: f32 = 1. / 120.;

impl Tick {
    pub(crate) fn begin(world: &World, bodies: &Bodies, shapes: &Shapes) -> Result<Self> {
        let mut sheets = Vec::new();
        for (&entity, &handle) in bodies.entity2soft_body() {
            let b = world.get::<Body>(entity).ok_or(LOST)?;
            let surface = world.get::<Surface>(b.owner).ok_or(LOST)?;
            let spec = &surface.spec;
            let sb = &bodies.soft_bodies[handle];
            let generation = entity.to_bits();
            if !sb.is_enabled()
                || surface.generation != Some(generation)
                || sb.num_particles() != (spec.grid[0] * spec.grid[1]) as usize
                || sb.boundary() != b.faces
                || sb.particle_attachments().len() != if b.dynamic { b.anchors.len() } else { 0 }
            {
                return Err(LOST);
            }
            let target = match b.target {
                Some(t) => *world.get::<Transform>(t).ok_or(LOST)?,
                None => Transform::IDENTITY,
            };
            let mut pins = Vec::new();
            if !b.dynamic {
                for &(i, local) in &b.anchors {
                    let point = target.transform_point(local);
                    if !point.is_finite() {
                        return Err(BAD_STATE);
                    }
                    pins.push((i as usize, point));
                }
            }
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
                ignored,
                initial: surface.frame.is_none(),
                owner: b.owner,
                handle,
                collider,
                generation,
                report: Measurement::default(),
                revision: b.revision,
                start: sb.particle_positions().collect(),
                pins,
                acceleration: spec.wind.into(),
                margin: spec.margin,
                faces: b.faces.clone(),
            });
        }
        sheets.sort_by_key(|s| s.owner);
        Ok(Self { sheets })
    }

    pub(crate) fn interval(&self, duration: f32) -> f32 {
        if self.sheets.is_empty() {
            duration
        } else {
            duration.min(MAX_INTERVAL)
        }
    }

    pub(crate) fn drive(&self, bodies: &mut Bodies, fraction: f32) {
        for sheet in &self.sheets {
            let sb = &mut bodies.soft_bodies[sheet.handle];
            for &(i, end) in &sheet.pins {
                sb.set_particle_kinematic_target(i, sheet.start[i].lerp(end, fraction));
            }
            sb.reset_forces(false);
            if sheet.acceleration != Vec3::ZERO {
                for i in 0..sb.num_particles() {
                    sb.add_particle_force(i, sheet.acceleration * sb.particles()[i].mass(), false);
                }
            }
        }
    }

    // Hold out speculative hits. The solved free path decides when a separated pair enters.
    pub(crate) fn admit(&self, world: &mut World, bodies: &Bodies, shapes: &Shapes) {
        if self.sheets.is_empty() {
            return;
        }
        let mut admission = Admission::default();
        for sheet in &self.sheets {
            let start: Vec<_> = bodies.soft_bodies[sheet.handle]
                .particle_positions()
                .collect();
            let bounds = Envelope::new(&start, &start, sheet.margin);
            admission.active.insert(sheet.collider);
            for (h, obstacle) in sheet.obstacles(bodies, shapes) {
                let at = obstacle_pose(obstacle, bodies);
                if bounds.overlaps(obstacle, at, at)
                    && matches!(
                        sheet.inspect(&start, &start, obstacle, at, at),
                        sweep::Outcome::Touching
                    )
                {
                    admission.touching.insert((sheet.collider, h));
                }
            }
        }
        world.insert_resource(admission);
    }

    pub(crate) fn verify(
        &self,
        bodies: &Bodies,
        shapes: &Shapes,
        solved: &Bodies,
    ) -> Result<Option<f32>> {
        let mut fraction = 1_f32;
        for sheet in &self.sheets {
            let start: Vec<_> = bodies.soft_bodies[sheet.handle]
                .particle_positions()
                .collect();
            let end = &solved.soft_bodies[sheet.handle];
            let next: Vec<_> = end.particle_positions().collect();
            if !end.is_enabled()
                || !next.iter().all(|p| p.is_finite())
                || !end.particle_velocities().all(|v| v.is_finite())
            {
                return Err(BAD_STATE);
            }
            let bounds = Envelope::new(&start, &next, sheet.margin);
            for (_, obstacle) in sheet.obstacles(bodies, shapes) {
                let from = obstacle_pose(obstacle, bodies);
                let to = obstacle_pose(obstacle, solved);
                if !bounds.overlaps(obstacle, from, to) {
                    continue;
                }
                use sweep::Outcome;
                match sheet.inspect(&start, &next, obstacle, from, to) {
                    Outcome::Clear => {}
                    Outcome::Hit(f) => {
                        // An entry on the right boundary belongs to the next interval.
                        if f < 1. - 2e-6 {
                            fraction = fraction.min(f);
                        }
                    }
                    Outcome::Refine(f) => fraction = fraction.min(f),
                    Outcome::Unsupported => return Err(UNSUPPORTED),
                    Outcome::Touching => {
                        let margin = sheet.margin + obstacle.contact_skin();
                        if sheet.initial
                            && sheet.report.segments == 0
                            && matches!(
                                sweep::inspect(
                                    &start,
                                    &start,
                                    &sheet.faces,
                                    margin * 0.9,
                                    obstacle.shape(),
                                    from,
                                    from
                                ),
                                Outcome::Touching
                            )
                        {
                            return Err(
                                "Cloth starts inside an obstacle: separate it from the surface",
                            );
                        }
                        if obstacle
                            .parent()
                            .is_none_or(|h| !bodies.bodies[h].is_dynamic())
                            && sweep::blocked(
                                &sheet.pins,
                                &start,
                                &next,
                                margin,
                                obstacle.shape(),
                                from,
                                to,
                            )
                        {
                            return Err(
                                "Cloth pins trapped in an obstacle: change the pin path or the collision layers",
                            );
                        }
                        let bounds = obstacle.shape().compute_local_aabb();
                        let half = bounds.half_extents();
                        let turn = (from.rotation * to.rotation.inverse())
                            .to_scaled_axis()
                            .length();
                        let travel = from.translation.distance(to.translation)
                            + turn * (bounds.center().length() + half.length());
                        let step = 0.5 * half.min_element().max(sheet.margin);
                        if travel > step * 1.001 {
                            fraction = fraction.min(step / travel);
                        }
                    }
                }
            }
        }
        Ok((fraction < 1.).then_some(fraction))
    }

    pub(crate) fn accepted(
        &mut self,
        elapsed: f32,
        bodies: &Bodies,
        simulation: &rp::RapierContextSimulation,
    ) {
        for sheet in &mut self.sheets {
            let sb = &bodies.soft_bodies[sheet.handle];
            let report = &mut sheet.report;
            report.segments += 1;
            for pair in simulation.narrow_phase.contact_pairs_with(sheet.collider) {
                let impulse = pair.total_impulse_magnitude();
                if impulse > 0. {
                    report.first_contact.get_or_insert(elapsed);
                    report.normal_impulse += impulse;
                }
            }
            for pin in sb.particle_attachments() {
                report.anchor_impulse += pin.impulse();
            }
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
    }

    pub(crate) fn publish(self, world: &mut World) {
        if self.sheets.is_empty() {
            return;
        }
        *world.resource_mut::<Admission>() = Admission::default();
        let mut query = world.query::<&Bodies>();
        for sheet in self.sheets {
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
                    side: None,
                    generation: sheet.generation,
                }));
            }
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
        bodies: &'a Bodies,
        shapes: &'a Shapes,
    ) -> impl Iterator<Item = (ColliderHandle, &'a Collider)> {
        let own = &shapes.colliders[self.collider];
        shapes.colliders.iter().filter(move |(h, co)| {
            !self.ignored.contains(h)
                && co.is_enabled()
                && !co.is_sensor()
                && own.collision_groups().test(co.collision_groups())
                && own.solver_groups().test(co.solver_groups())
                && co
                    .parent()
                    .is_none_or(|h| !bodies.bodies[h].is_soft_frame())
        })
    }

    fn inspect(
        &self,
        start: &[Vec3],
        end: &[Vec3],
        obstacle: &Collider,
        from: Pose,
        to: Pose,
    ) -> sweep::Outcome {
        let margin = self.margin + obstacle.contact_skin();
        sweep::inspect(start, end, &self.faces, margin, obstacle.shape(), from, to)
    }
}

// Enclose every linear node trajectory before checking individual faces.
struct Envelope {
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
        let pad = Vec3::splat(margin + 0.0001);
        Self {
            lo: lo - pad,
            hi: hi + pad,
        }
    }

    fn overlaps(&self, co: &Collider, a: Pose, b: Pose) -> bool {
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
        let skin = Vec3::splat(co.contact_skin());
        (lo - skin).cmple(self.hi).all() && (hi + skin).cmpge(self.lo).all()
    }
}
