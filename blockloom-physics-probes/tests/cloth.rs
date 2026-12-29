//! Study 451. Native cloth in the same world as the rigid participants.
use rapier3d::parry::query;
use rapier3d::prelude::*;

#[path = "cloth/frame.rs"]
mod frame;
#[path = "cloth/lining.rs"]
mod lining;
#[path = "cloth/oracle.rs"]
mod oracle;

const N: usize = 10;
const SIDE: f32 = 0.95;
const PITCH: f32 = SIDE / (N - 1) as f32;
const ORIGIN: Vector = Vector::new(0., 1.6, 0.45);
const MASS: f32 = SIDE * SIDE * 0.35;
const SKIN: f32 = 0.005;
const DT: f32 = 1. / 60.;

fn sheet() -> SoftBodyBuilder {
    SoftBodyBuilder::cloth(ORIGIN, Vector::X * PITCH, -Vector::Y * PITCH, N, N)
        .mass(MASS)
        .particle_radius(SKIN)
        .can_sleep(false)
        .linear_damping(0.)
        .material(SoftBodyMaterial {
            edge_softness: SpringCoefficients::new(120., 1.),
            bend_softness: SpringCoefficients::new(30., 1.),
            ..Default::default()
        })
}

fn curtain() -> SoftBodyBuilder {
    sheet()
        .linear_damping(2.)
        .pinned_particles((0..N).map(|i| (i * N) as u32))
}

fn free_world() -> PhysicsWorld {
    PhysicsWorld {
        gravity: Vector::ZERO,
        ..Default::default()
    }
}

fn collider(s: &SoftBody) -> ColliderHandle {
    s.meshes().next().unwrap().collider()
}

fn relative(s: &SoftBody, center: Vector) -> Vec<Vector> {
    s.particle_positions().map(|x| x - center).collect()
}

fn momentum(s: &SoftBody) -> Vector {
    s.particles().iter().map(|p| p.velocity() * p.mass()).sum()
}

// The first triangle of the middle cell. Its diagonal runs top left to bottom right.
fn aim() -> Vector {
    ORIGIN + Vector::new(4. + 2. / 3., -4. - 1. / 3., 0.) * PITCH
}

#[derive(Default)]
struct Measurements {
    strain: Vec<f32>,
    penetration: Vec<f32>,
    load: f32,
    pin_error: f32,
}

impl Measurements {
    fn record(
        &mut self,
        world: &PhysicsWorld,
        id: SoftBodyHandle,
        ball: ColliderHandle,
        before: &[Vector],
        pin_shift: Vector,
    ) {
        let s = &world.soft_bodies[id];
        assert!(s.is_enabled());
        assert_eq!(s.num_particles(), N * N);
        for (i, p) in s.particles().iter().enumerate() {
            assert!(p.velocity().is_finite() && p.position().is_finite());
            assert_eq!(p.is_pinned(), i % N == 0);
            if p.is_pinned() {
                let target = ORIGIN + Vector::X * ((i / N) as f32 * PITCH) + pin_shift;
                self.pin_error = self.pin_error.max(p.position().distance(target));
            }
        }
        for edge in s
            .edges()
            .iter()
            .filter(|e| e.kind == SoftBodyEdgeKind::Structural)
        {
            let [a, b] = edge.vertices.map(|i| s.particle_position(i as usize));
            self.strain
                .push((a.distance(b) / edge.rest_length - 1.).abs());
        }
        let shape = &world.colliders[ball];
        let after = relative(s, shape.translation());
        self.penetration.push(oracle::penetration(
            s.boundary(),
            before,
            &after,
            shape.shape().as_ball().unwrap().radius,
        ));
        if let Some(pair) = world.contact_pair(collider(s), ball) {
            self.load += pair.total_impulse_magnitude();
        }
    }

    fn report(&mut self, name: &str) {
        let summary = |v: &mut [f32], scale: f32| {
            assert!(v.iter().all(|x| x.is_finite()));
            v.sort_by(f32::total_cmp);
            [50, 95, 99, 100].map(|p| v[(v.len() - 1) * p / 100] * scale)
        };
        let strain = summary(&mut self.strain, 100.);
        let depth = summary(&mut self.penetration, 1000.);
        eprintln!(
            "{name} p50/p95/p99/max strain % {strain:.3?}, swept penetration mm {depth:.3?}, pin max {:.3} mm, impulse {:.6} Ns",
            self.pin_error * 1000.,
            self.load
        );
    }
}

#[test]
fn moving_edge_wind_and_fixed_sphere() {
    let mut w = free_world();
    w.gravity = -Vector::Y * 9.81;
    w.integration_parameters.dt = DT;
    let center = Vector::new(0.65, 0.65, 0.08);
    let (_, ball) = w.insert(
        RigidBodyBuilder::fixed().translation(center),
        ColliderBuilder::ball(0.27),
    );
    w.insert(
        RigidBodyBuilder::fixed().translation(Vector::Y * 0.23),
        ColliderBuilder::cuboid(2., 0.05, 2.),
    );
    for baseline in [true, false] {
        let mut builder = curtain();
        if baseline {
            builder = builder.material(Default::default());
        }
        let id = w.insert_soft_body(builder);
        let mut stats = Measurements::default();
        let mut motion = 0f32;
        for step in 1..=240 {
            let t = step as f32 * DT;
            let shift = Vector::Z * (0.1 * (2. * t).sin());
            let s = &mut w.soft_bodies[id];
            let before = relative(s, center);
            for i in 0..N {
                let target = ORIGIN + Vector::X * (i as f32 * PITCH) + shift;
                s.set_particle_kinematic_target(i * N, target);
            }
            s.reset_forces(false);
            let acceleration = Vector::Z * (-7. + 4. * (3. * t).sin());
            s.add_force(acceleration * (MASS / (N * N) as f32), false);
            w.step();
            stats.record(&w, id, ball, &before, shift);
            let hem = w.soft_bodies[id].particle_position(N * N - 1);
            motion = motion.max((hem.z - ORIGIN.z).abs());
        }
        stats.report(if baseline {
            "stock springs"
        } else {
            "stiff canvas"
        });
        assert!(stats.pin_error < 0.001 && motion > 0.1 && stats.load > 0.);
        if !baseline {
            assert!(*stats.strain.last().unwrap() < 0.05);
            assert!(*stats.penetration.last().unwrap() < 2. * SKIN);
        }
        w.remove_soft_body(id).unwrap();
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Sweep {
    Fixed,
    Speculative,
    Event,
}

struct AdmitContact(bool);

impl PhysicsHooks for AdmitContact {
    fn filter_contact_pair(&self, _: &PairFilterContext) -> Option<SolverFlags> {
        self.0.then_some(SolverFlags::default())
    }
}

fn sweep(hz: usize, speed: f32, mode: Sweep) -> Measurements {
    let mut w = free_world();
    let id = w.insert_soft_body(curtain());
    let direction = Vector::Z * speed.signum();
    let distance = speed.abs() / hz as f32;
    let radius = 0.016;
    let start = aim() - direction * 0.055;
    let mut sphere = RigidBodyBuilder::kinematic_position_based().translation(start);
    if mode == Sweep::Speculative {
        sphere = sphere.soft_ccd_prediction(distance);
    }
    let (body, ball) = w.insert(
        sphere,
        ColliderBuilder::ball(radius).active_hooks(ActiveHooks::FILTER_CONTACT_PAIRS),
    );
    let s = &w.soft_bodies[id];
    let faces = s.meshes().next().unwrap().indices();
    assert!(faces.contains(&[44, 54, 55]));
    assert_eq!(faces, s.boundary());
    let target = [44, 54, 55].map(|i| s.particle_position(i));
    assert!(((target[0] + target[1] + target[2]) / 3.).distance(aim()) < 1e-6);
    assert!(
        s.particle_positions()
            .all(|p| p.distance(aim()) > radius + SKIN)
    );
    let before = relative(s, start);
    let end = relative(s, start + direction * 0.1);
    assert!(oracle::penetration(faces, &before, &end, radius) > radius - 0.0002);

    let mut stats = Measurements::default();
    let mut travel = 0f32;
    let surface = collider(s);
    let mut first = None;
    // The cloth is stationary before impact. Cast against its actual Rapier surface.
    let impact = if mode == Sweep::Event {
        let a = &w.colliders[ball];
        let b = &w.colliders[surface];
        query::cast_shapes(
            a.position(),
            direction,
            a.shape(),
            b.position(),
            Vector::ZERO,
            b.shape(),
            query::ShapeCastOptions {
                max_time_of_impact: 0.1,
                target_distance: a.contact_skin() + b.contact_skin(),
                ..Default::default()
            },
        )
        .unwrap()
        .expect("cast missed the triangle interior")
        .time_of_impact
    } else {
        0.
    };
    while travel < 0.1 - 1e-6 {
        let frame_end = (travel + distance).min(0.1);
        while travel < frame_end {
            let next = if travel < impact {
                frame_end.min(impact)
            } else if mode == Sweep::Event {
                frame_end.min(travel + radius * 0.5)
            } else {
                frame_end
            };
            w.integration_parameters.dt = (next - travel) / speed.abs();
            let before = relative(&w.soft_bodies[id], w.bodies[body].translation());
            let goal = start + direction * next;
            w.bodies[body].set_next_kinematic_translation(goal);
            w.step_with_events(&AdmitContact(travel >= impact), &());
            assert!(w.bodies[body].translation().distance(goal) < 1e-5);
            stats.record(&w, id, ball, &before, Vector::ZERO);
            if first.is_none()
                && let Some(pair) = w.contact_pair(surface, ball)
            {
                first = pair
                    .manifolds()
                    .iter()
                    .find(|m| m.points.iter().any(|p| p.data.impulse > 1e-7))
                    .map(|m| {
                        let index = if pair.collider1 == surface {
                            m.subshape1
                        } else {
                            m.subshape2
                        };
                        (travel, next, w.soft_bodies[id].boundary()[index as usize])
                    });
            }
            travel = next;
        }
    }
    stats.report(&format!(
        "{hz} Hz sphere {speed} m/s {mode:?} first {first:?}"
    ));
    if mode == Sweep::Event {
        // The sheet starts flat and at rest. Only the centre face can supply this impulse.
        let (lo, _, face) = first.expect("no narrow-phase impulse");
        assert_eq!(face, [44, 54, 55]);
        let contact_travel = 0.055 - SKIN - radius;
        assert!(
            (lo - contact_travel).abs() < 1e-4,
            "expected {contact_travel}, got {lo}"
        );
    }
    stats
}

#[test]
fn narrow_kinematic_sphere_hits_a_triangle_between_particles() {
    for hz in [30, 60, 120] {
        for speed in [1., 2., 4.] {
            // Diagnose missed contacts separately from the qualified path.
            sweep(hz, speed, Sweep::Fixed);
            sweep(hz, speed, Sweep::Speculative);
            for signed in [speed, -speed] {
                let hit = sweep(hz, signed, Sweep::Event);
                assert!(hit.load > 1e-5 && hit.pin_error < 0.001);
                assert!(*hit.penetration.last().unwrap() < 0.004);
                assert!(*hit.strain.last().unwrap() < 0.05);
            }
        }
    }
}

#[test]
fn an_interior_impulse_uses_the_three_original_material_weights() {
    let mut w = free_world();
    w.integration_parameters.num_solver_iterations = 1;
    w.integration_parameters.soft_bodies.max_extra_substeps = 0;
    // Isolate one native contact before springs redistribute the applied momentum.
    let id = w.insert_soft_body(sheet().edges(vec![]).bend_edges(vec![]));
    let face = [44, 54, 55];
    let weights = [0.3, 0.5, 0.2];
    let point: Vector = (0..3)
        .map(|i| w.soft_bodies[id].particle_position(face[i]) * weights[i])
        .sum();
    let radius = 0.009;
    let (body, _) = w.insert(
        RigidBodyBuilder::dynamic()
            .translation(point - Vector::Z * (radius + SKIN))
            .linvel(Vector::Z),
        ColliderBuilder::ball(radius)
            .mass(0.025)
            .friction(0.)
            .friction_combine_rule(CoefficientCombineRule::Min),
    );
    w.step();
    let impulse = (Vector::Z - w.bodies[body].linvel()) * w.bodies[body].mass();
    assert!(impulse.z > 0.001);
    for (i, p) in w.soft_bodies[id].particles().iter().enumerate() {
        let weight = face.iter().position(|&j| j == i).map_or(0., |k| weights[k]);
        assert!(
            (p.velocity() * p.mass()).distance(impulse * weight) < 1e-6,
            "particle {i}"
        );
    }
}

#[test]
fn dynamic_sphere_transfers_momentum_to_a_free_sheet() {
    let mut w = free_world();
    let id = w.insert_soft_body(sheet());
    let surface = collider(&w.soft_bodies[id]);
    let (body, ball) = w.insert(
        RigidBodyBuilder::dynamic()
            .translation(aim() - Vector::Z * 0.16)
            .linvel(Vector::Z * 1.5)
            .soft_ccd_prediction(0.04),
        ColliderBuilder::ball(0.092)
            .mass(0.18)
            .friction(0.)
            .friction_combine_rule(CoefficientCombineRule::Min),
    );
    let initial = w.bodies[body].linvel() * w.bodies[body].mass();
    let mut impulse = Vector::ZERO;
    let mut loss = 0f32;
    for _ in 0..60 {
        w.step();
        if let Some(pair) = w.contact_pair(surface, ball) {
            let sign = if pair.collider1 == ball { 1. } else { -1. };
            impulse += sign * pair.total_impulse();
        }
        let change = initial - w.bodies[body].linvel() * w.bodies[body].mass();
        loss = loss.max(change.distance(momentum(&w.soft_bodies[id])));
    }
    let transferred = momentum(&w.soft_bodies[id]);
    eprintln!(
        "dynamic transfer {transferred:?}, contact {impulse:?}, max momentum error {loss:.7}"
    );
    assert!(transferred.z > 0.01 && loss < 1e-4);
    assert!(impulse.distance(transferred) < transferred.length() * 0.02);
}

#[test]
fn off_center_particle_attachment_loads_and_releases_a_rigid_body() {
    let mut w = free_world();
    let id = w.insert_soft_body(sheet());
    let (body, _) = w.insert(
        RigidBodyBuilder::dynamic()
            .translation(ORIGIN - Vector::X * 0.12)
            .rotation(Vector::Y * 0.61)
            .linvel(Vector::Z * 0.3),
        ColliderBuilder::ball(0.06).mass(0.22),
    );
    let initial = w.bodies[body].linvel() * w.bodies[body].mass();
    w.soft_bodies[id].attach_particle(0, body, &w.bodies);
    let local = w.soft_bodies[id].particle_attachments()[0].local_anchor;
    assert!((*w.bodies[body].position() * local).distance(ORIGIN) < 1e-6);
    let mut error = 0f32;
    let mut load = 0f32;
    for _ in 0..30 {
        w.step();
        let s = &w.soft_bodies[id];
        let anchor = &s.particle_attachments()[0];
        assert_eq!(anchor.body, body);
        assert_eq!(anchor.local_anchor, local);
        load = load.max(anchor.impulse().length());
        let socket = *w.bodies[body].position() * local;
        error = error.max(s.particle_position(0).distance(socket));
        let carried = w.bodies[body].linvel() * w.bodies[body].mass();
        assert!((carried + momentum(s)).distance(initial) < 1e-4);
    }
    eprintln!("two-way socket max error {error:.7} m, peak substep impulse {load:.7} Ns");
    assert!(error < 0.001 && load > 1e-6);
    assert!(w.bodies[body].angvel().length() > 0.001);
    let released = w.bodies[body].linvel();
    assert!(w.soft_bodies[id].detach_particle(0));
    for _ in 0..15 {
        w.step();
        assert!(w.soft_bodies[id].particle_attachments().is_empty());
        assert!(w.bodies[body].linvel().distance(released) < 1e-5);
    }
}

#[test]
fn duplicate_curtains_own_their_particles_and_retire_their_proxies() {
    let mut w = free_world();
    let template = curtain();
    let ray = Ray::new(aim() - Vector::Z, Vector::Z);
    for _ in 0..50 {
        let first = w.insert_soft_body(template.clone());
        let second = w.insert_soft_body(template.clone().translated(Vector::X * 2.));
        let s = &w.soft_bodies[first];
        assert_eq!(
            (w.soft_bodies.len(), w.bodies.len(), w.colliders.len()),
            (2, 2, 2)
        );
        assert_eq!(s.boundary().len(), 2 * (N - 1).pow(2));
        assert!((s.particles().iter().map(|p| p.mass()).sum::<f32>() - MASS).abs() < 1e-5);
        let surface = collider(s);
        let root = s.root_body();
        let rest = relative(&w.soft_bodies[second], Vector::ZERO);
        w.soft_bodies[first].set_particle_kinematic_target(0, ORIGIN + Vector::Z * 0.01);
        w.step();
        assert_eq!(
            w.cast_ray(&ray, 2., false, QueryFilter::default())
                .unwrap()
                .0,
            surface
        );
        assert_eq!(w.colliders[surface].parent(), Some(root));
        assert_eq!(w.bodies[root].soft_body(), Some(first));
        assert!((w.soft_bodies[first].particle_position(0).z - ORIGIN.z - 0.01).abs() < 1e-6);
        assert!(
            w.soft_bodies[second]
                .particle_positions()
                .zip(rest)
                .all(|(a, b)| a.distance(b) < 1e-5)
        );
        w.remove_soft_body(first).unwrap();
        w.remove_soft_body(second).unwrap();
        w.step();
        assert!(w.soft_bodies.is_empty() && w.bodies.is_empty() && w.colliders.is_empty());
        assert!(
            w.cast_ray(&ray, 2., false, QueryFilter::default())
                .is_none()
        );
    }
}

#[test]
fn a_pin_can_drive_a_spring_before_its_rounded_position_changes() {
    let dt = 0.25e-6;
    let rate = -0.14 * Vector::Y;
    let run = |mode| {
        let mut w = free_world();
        w.integration_parameters.dt = dt;
        w.integration_parameters.num_solver_iterations = 1;
        let h = w.insert_soft_body(curtain());
        let sb = &mut w.soft_bodies[h];
        let target = sb.particle_position(0) + dt * rate;
        assert_eq!(target, sb.particle_position(0));
        match mode {
            0 => sb.set_particle_kinematic_target(0, target),
            1 => sb.set_particle_velocity(0, rate),
            _ => sb.set_particle_kinematic_target_with_velocity(0, target, rate),
        }
        w.step();
        let sb = &w.soft_bodies[h];
        assert_eq!(sb.particle_position(0), target);
        let solved = (sb.particle_velocity(0), sb.particle_velocity(1));
        if mode == 2 {
            w.step();
            assert_eq!(w.soft_bodies[h].particle_velocity(0), Vector::ZERO);
        }
        solved
    };
    let stopped = run(0);
    let expected = run(1);
    eprintln!("rounded target {stopped:?}, prescribed pin {expected:?}");
    assert_eq!(stopped.0, Vector::ZERO);
    assert_eq!(expected.0, rate);
    assert!(stopped.1.distance(expected.1) > 1e-7);
    assert_eq!(run(2), expected);
}

#[test]
fn rolling_contact_uses_the_rigid_surface_in_either_pair_order() {
    let radius = 0.025;
    let omega = Vector::Y * 10.;
    let run = |cloth_first: bool, slip: f32| {
        let incoming = Vector::Z - omega.cross(Vector::Z * radius) + Vector::X * slip;
        let mut w = free_world();
        w.integration_parameters.num_solver_iterations = 1;
        w.integration_parameters.soft_bodies.max_extra_substeps = 0;
        let insert_sheet =
            |w: &mut PhysicsWorld| w.insert_soft_body(sheet().edges(vec![]).bend_edges(vec![]));
        let first = cloth_first.then(|| insert_sheet(&mut w));
        let (carrier, ball) = w.insert(
            RigidBodyBuilder::dynamic()
                .translation(aim() - Vector::Z * (radius + SKIN))
                .angvel(omega)
                .linvel(incoming),
            ColliderBuilder::ball(radius).mass(0.025),
        );
        let cloth = first.unwrap_or_else(|| insert_sheet(&mut w));
        w.step();
        let fabric = &w.soft_bodies[cloth];
        let surface = collider(fabric);
        let pair = w.contact_pair(surface, ball).unwrap();
        assert_eq!(pair.collider1 == surface, cloth_first);
        let spin = w.bodies[carrier].angvel();
        let impulse = momentum(fabric);
        assert!(impulse.z > 0.001);
        let loss = (incoming - w.bodies[carrier].linvel()) * w.bodies[carrier].mass();
        assert!(impulse.distance(loss) < 1e-6);
        eprintln!("cloth first {cloth_first}, load {impulse:?}, spin {spin:?}");
        (impulse, spin)
    };
    for slip in [0., 0.25, -0.25] {
        let (j, a) = run(true, slip);
        let (k, b) = run(false, slip);
        assert!(j.distance(k) < 1e-6 && a.distance(b) < 1e-4);
        if slip == 0. {
            assert!(j.truncate().length() < 1e-6 && a.distance(omega) < 1e-4);
        } else {
            assert!(j.x * slip > 1e-6);
            let inertia = 0.4 * 0.025 * radius * radius;
            let angular_impulse = (Vector::Z * radius).cross(-j);
            assert!(((a - omega) * inertia).distance(angular_impulse) < 1e-8);
        }
    }
}

#[test]
fn hiding_a_surface_removes_vertex_and_manifold_loads_in_both_orders() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[derive(Default)]
    struct Hide {
        rows: AtomicUsize,
        vertices: AtomicUsize,
    }
    impl PhysicsHooks for Hide {
        fn modify_solver_contacts(&self, ctx: &mut ContactModificationContext) {
            let rows = ctx.rigid_mut().unwrap();
            self.rows
                .fetch_add(rows.solver_contacts.len(), Ordering::Relaxed);
            rows.solver_contacts.clear();
            rows.retain_soft_vertices(|_| {
                self.vertices.fetch_add(1, Ordering::Relaxed);
                false
            });
        }
    }

    for cloth_first in [true, false] {
        for hidden in [false, true] {
            let mut w = free_world();
            w.integration_parameters.num_solver_iterations = 1;
            w.integration_parameters.soft_bodies.max_extra_substeps = 0;
            let before = cloth_first.then(|| w.insert_soft_body(sheet()));
            let (carrier, plate) = w.insert(
                RigidBodyBuilder::dynamic()
                    .translation(aim() - Vector::Z * (0.02 + SKIN))
                    .linvel(Vector::Z),
                ColliderBuilder::cuboid(0.21, 0.18, 0.02)
                    .active_hooks(ActiveHooks::MODIFY_SOLVER_CONTACTS)
                    .mass(0.2),
            );
            let cloth = before.unwrap_or_else(|| w.insert_soft_body(sheet()));
            let mask = Hide::default();
            if hidden {
                w.step_with_events(&mask, &());
            } else {
                w.step();
            }
            let s = &w.soft_bodies[cloth];
            let pair = w.contact_pair(collider(s), plate).unwrap();
            assert_eq!(pair.collider1 == collider(s), cloth_first);
            let load = momentum(s).length();
            if hidden {
                let vertices = mask.vertices.load(Ordering::Relaxed);
                let rows = mask.rows.load(Ordering::Relaxed);
                eprintln!(
                    "clipped {rows} rows and {vertices} predictive vertices, load {load} N s"
                );
                assert!(rows > 0 && vertices > 0);
                assert_eq!(load, 0.);
                assert_eq!(w.bodies[carrier].linvel(), Vector::Z);
            } else {
                assert!(load > 0.001);
            }
        }
    }
}
