//! A second direct binding must never contribute a second sheet of mass.
use super::*;
use rapier3d::dynamics::{SoftMeshBinding, SoftMeshFrame};

struct Scene {
    w: PhysicsWorld,
    handle: SoftBodyHandle,
    rigid: RigidBodyHandle,
    ball: ColliderHandle,
    active: ColliderHandle,
    map: Pose,
}

impl Scene {
    fn new(map: Option<Pose>) -> Self {
        let mut w = free_world();
        let handle = w.insert_soft_body(sheet().self_contacts(false));
        let s = &w.soft_bodies[handle];
        let active = if let Some(pose) = map {
            let center = *w.bodies[s.root_body()].position();
            let points = s
                .particle_positions()
                .map(|p| center.inverse_transform_point(p))
                .collect();
            let mesh = ColliderBuilder::trimesh_with_flags(
                points,
                s.boundary().to_vec(),
                rapier3d::parry::shape::TriMeshFlags::DEFORMABLE,
            )
            .unwrap();
            let h = w
                .colliders
                .insert_deformable(
                    mesh,
                    SoftMeshBinding::direct((0..s.num_particles() as u32).collect()),
                    s.root_body(),
                    &mut w.bodies,
                    &mut w.soft_bodies,
                )
                .unwrap();
            assert!(w.soft_bodies[handle].set_mesh_frame(
                h,
                Some(SoftMeshFrame {
                    pose,
                    motion: Default::default()
                })
            ));
            h
        } else {
            collider(s)
        };
        let map = map.unwrap_or(Pose::IDENTITY);
        let (rigid, ball) = w.insert(
            RigidBodyBuilder::dynamic()
                .translation(map * (aim() - Vector::Z * 0.16))
                .linvel(map.rotation * Self::velocity())
                .soft_ccd_prediction(0.04),
            ColliderBuilder::ball(0.092)
                .mass(0.18)
                .friction(0.)
                .friction_combine_rule(CoefficientCombineRule::Min),
        );
        Self {
            w,
            handle,
            rigid,
            ball,
            active,
            map,
        }
    }

    fn velocity() -> Vector {
        Vector::new(0.2, 0., 1.5)
    }

    fn step(&mut self) -> f32 {
        self.w.step();
        let s = &self.w.soft_bodies[self.handle];
        assert_eq!(self.w.soft_bodies.len(), 1);
        assert_eq!(self.w.bodies.len(), 2);
        let count = s.num_particles();
        assert_eq!(count, N * N);
        let body = &self.w.bodies[self.rigid];
        let reaction =
            (Self::velocity() - self.map.rotation.inverse() * body.linvel()) * body.mass();
        assert!(momentum(s).distance(reaction) < 1e-4);
        let mesh = s.mesh_of(self.active).unwrap();
        assert_eq!(mesh.indices(), s.boundary());
        for i in 0..count {
            assert!(
                mesh.vertex(s, i)
                    .distance(self.map * s.particle_position(i))
                    < 1e-5
            );
        }
        self.w
            .contact_pair(self.ball, self.active)
            .map_or(0., |p| p.total_impulse_magnitude())
    }
}

#[test]
fn direct_image_rows_match_one_unfolded_mass_and_impulse() {
    for event in [false, true] {
        for rotation in [
            Rotation::IDENTITY,
            Rotation::from_rotation_y(37_f32.to_radians()),
            Rotation::from_scaled_axis(Vector::new(-0.64, 0.58, 0.81)),
        ] {
            let map = Pose::from_parts(Vector::new(4., 2., -3.), rotation);
            let (mut flat, mut turn) = (Scene::new(None), Scene::new(Some(map)));
            let (mut a, mut b, mut peak) = (0., 0., 0_f32);
            if event {
                for c in [&mut flat, &mut turn] {
                    let cfg = &mut c.w.integration_parameters;
                    cfg.dt = 1. / 120.;
                    cfg.num_solver_iterations = 1;
                    cfg.num_internal_pgs_iterations = 32;
                    cfg.num_internal_stabilization_iterations = 0;
                    cfg.contact_recycling = false;
                    cfg.contact_softness.natural_frequency = 1e6;
                    cfg.static_contact_softness.natural_frequency = 1e6;
                }
            }
            for _ in 0..if event { 40 } else { 20 } {
                a += flat.step();
                b += turn.step();
                let s = &turn.w.soft_bodies[turn.handle];
                assert_eq!(s.meshes().count(), 2);
                let orig = collider(s);
                assert!(turn.w.contact_pair(turn.ball, orig).is_none());
                for (p, q) in flat.w.soft_bodies[flat.handle]
                    .particle_positions()
                    .zip(s.particle_positions())
                {
                    peak = peak.max(p.distance(q));
                }
            }
            eprintln!("direct mesh {rotation:?}: {a} vs {b} N s, peak error {peak} m");
            assert!(a > 0.01 && (a - b).abs() < 0.02 * a && peak < 0.001);
        }
    }
}

struct Socket {
    world: PhysicsWorld,
    id: SoftBodyHandle,
    body: RigidBodyHandle,
    local: Vector,
    initial: Vector,
}

impl Socket {
    fn new(frame: Option<SoftMeshFrame>) -> Self {
        let mut world = free_world();
        let params = &mut world.integration_parameters;
        params.dt = 1. / 120.;
        params.num_solver_iterations = 1;
        params.num_internal_pgs_iterations = 32;
        params.num_internal_stabilization_iterations = 0;
        let id = world.insert_soft_body(sheet().self_contacts(false));
        let pose = Pose::from_parts(ORIGIN - Vector::X * 0.12, Rotation::from_rotation_y(0.61));
        let local = pose.inverse_transform_point(ORIGIN);
        let pose = frame.map_or(pose, |f| f.pose * pose);
        let linear = Vector::Z * 0.3;
        let angular = Vector::new(0., 0.17, 0.03);
        let (body, _) = world.insert(
            RigidBodyBuilder::dynamic()
                .pose(pose)
                .linvel(frame.map_or(linear, |f| f.pose.rotation * linear))
                .angvel(frame.map_or(angular, |f| f.pose.rotation * angular)),
            ColliderBuilder::ball(0.06).mass(0.22),
        );
        let initial = linear * world.bodies[body].mass();
        let s = &mut world.soft_bodies[id];
        s.attach_particle(0, body, &world.bodies);
        assert!(s.set_particle_socket(0, local, frame));
        assert!(!s.set_particle_socket(1, local, frame));
        assert!(!s.set_particle_socket(0, Vector::NAN, frame));
        Self {
            world,
            id,
            body,
            local,
            initial,
        }
    }

    fn step(&mut self) -> (Vector, Vector, Vector) {
        let before = momentum(&self.world.soft_bodies[self.id]);
        self.world.step();
        let s = &self.world.soft_bodies[self.id];
        let rb = &self.world.bodies[self.body];
        let pin = &s.particle_attachments()[0];
        assert_eq!(pin.local_anchor, self.local);
        assert_eq!(pin.body, self.body);
        let map = pin.frame().map_or(Pose::IDENTITY, |f| f.pose);
        let inv = map.rotation.inverse();
        let after = momentum(s);
        let point = *rb.position() * self.local;
        assert!((map * s.particle_position(0)).distance(point) < 0.001);
        assert!(after.distance(before + pin.particle_impulse()) < 1e-5);
        assert!(pin.particle_impulse().distance(inv * -pin.impulse()) < 1e-6);
        assert!(self.initial.distance(after + inv * rb.linvel() * rb.mass()) < 1e-5);
        (pin.particle_impulse(), inv * rb.linvel(), inv * rb.angvel())
    }
}

#[test]
fn mapped_two_way_socket_uses_rigid_lever_and_particle_momentum_once() {
    let frame = SoftMeshFrame {
        pose: Pose::from_parts(
            Vector::new(4., 2., -3.),
            Rotation::from_scaled_axis(Vector::new(-0.64, 0.58, 0.81)),
        ),
        motion: Default::default(),
    };
    let (mut a, mut b) = (Socket::new(None), Socket::new(Some(frame)));
    let (mut peak, mut jump, mut turn) = (0_f32, 0_f32, 0_f32);
    for _ in 0..60 {
        let (j, v, w) = a.step();
        let (q, u, r) = b.step();
        assert!(v.distance(u) < 0.001);
        jump = jump.max(j.distance(q));
        turn = turn.max(w.distance(r));
        let cloth = &b.world.soft_bodies[b.id];
        for (p, x) in a.world.soft_bodies[a.id]
            .particle_positions()
            .zip(cloth.particle_positions())
        {
            peak = peak.max(p.distance(x));
        }
    }
    eprintln!(
        "mapped socket peak {peak} m, reaction difference {jump} N s, spin difference {turn} rad/s"
    );
    assert!(peak < 0.001 && turn < 0.01 && jump < 1e-4);
    let s = &mut b.world.soft_bodies[b.id];
    assert!(s.particle_attachments()[0].impulse().length() > 0.);
    assert!(s.set_particle_socket(0, b.local, None));
    assert_eq!(s.particle_attachments()[0].impulse(), Vector::ZERO);
    assert!(s.detach_particle(0));
    assert!(s.particle_attachments().is_empty());
}

#[test]
fn material_rows_include_the_friction_and_particle_weights_of_each_contact() {
    for mapped in [false, true] {
        let frame = Pose::from_parts(
            Vector::new(5., 0.4, -0.7),
            Rotation::from_scaled_axis(Vector::new(-0.1, 0.23, 0.36)),
        );
        let mut scene = Scene::new(mapped.then_some(frame));
        let w = &mut scene.w;
        w.colliders[scene.ball].set_friction(0.61);
        w.bodies[scene.rigid].set_linvel(scene.map.rotation * Vector::new(0.45, 0., 2.1), true);
        let mut count = 0;
        let mut peak = 0_f32;
        let mut lateral = 0_f32;
        for _ in 0..21 {
            let before = momentum(&w.soft_bodies[scene.handle]);
            let rb = &w.bodies[scene.rigid];
            let carried = rb.linvel() * rb.mass();
            w.step();
            let mut applied = Vector::ZERO;
            if let Some(pair) = w.contact_pair(scene.ball, scene.active) {
                for row in pair.soft_contact_impulses() {
                    count += 1;
                    let mut sum = 0.;
                    for (&id, &weight) in row.particles.iter().zip(&row.weights) {
                        if weight == 0. {
                            continue;
                        }
                        assert!(id < (N * N) as u32);
                        sum += weight;
                    }
                    assert!((sum - 1_f32).abs() < 1e-5);
                    assert!(row.point.is_finite() && row.normal_impulse > 0.);
                    applied += row.impulse;
                    lateral = lateral.max(
                        (row.impulse.length_squared() - row.normal_impulse.powi(2))
                            .max(0.)
                            .sqrt(),
                    );
                }
            }
            let rb = &w.bodies[scene.rigid];
            let change = carried - rb.linvel() * rb.mass();
            peak = peak.max(applied.distance(change));
            let change = momentum(&w.soft_bodies[scene.handle]) - before;
            peak = peak.max(change.distance(scene.map.rotation.inverse() * applied));
        }
        eprintln!(
            "material rows {count} far={mapped}, lateral {lateral} N s, momentum residual {peak} N s"
        );
        assert!(count > 0 && peak < 1e-4 && lateral > 1e-4);
    }
}

#[test]
fn translating_gauge_changes_neither_the_impulse_nor_the_sheet() {
    let base = Pose::from_parts(
        Vector::new(4., 2., -3.),
        Rotation::from_scaled_axis(Vector::new(0.3, 0.6, -0.15)),
    );
    let velocity = Vector::new(0.33, 0.14, -0.64);
    let (mut a, mut b) = (Scene::new(None), Scene::new(Some(base)));
    let h = 1. / 120.;
    for scene in [&mut a, &mut b] {
        let params = &mut scene.w.integration_parameters;
        params.dt = h;
        params.num_solver_iterations = 1;
        params.num_internal_pgs_iterations = 32;
        params.num_internal_stabilization_iterations = 0;
        params.contact_recycling = false;
    }
    b.w.bodies[b.rigid].set_linvel(velocity + base.rotation * Scene::velocity(), true);
    let (mut ja, mut jb) = (0., 0.);
    let mut peak = 0_f32;
    let at = |i: u32| SoftMeshFrame {
        pose: Pose::from_parts(base.translation + velocity * (h * i as f32), base.rotation),
        motion: MappedMotion {
            linear: velocity,
            ..Default::default()
        },
    };
    for i in 0..40 {
        let s = &mut b.w.soft_bodies[b.handle];
        assert!(s.set_mesh_frame(b.active, Some(at(i))));
        assert!(s.set_next_mesh_frame(b.active, at(i + 1)));
        ja += a.step();
        b.w.step();
        jb +=
            b.w.contact_pair(b.ball, b.active)
                .map_or(0., |p| p.total_impulse_magnitude());
        let s = &b.w.soft_bodies[b.handle];
        let mesh = s.mesh_of(b.active).unwrap();
        let co = &b.w.colliders[b.active];
        let tri = co.shape().as_trimesh().unwrap();
        for (k, p) in s.particle_positions().enumerate() {
            let expected = at(i + 1).pose * p;
            assert!(mesh.vertex(s, k).distance(expected) < 1e-5);
            assert!((*co.position() * tri.vertices()[k]).distance(expected) < 1e-5);
            let v = base.rotation * s.particle_velocity(k) + velocity;
            assert!(mesh.vertex_velocity(s, k).distance(v) < 1e-5);
            peak = peak.max(p.distance(a.w.soft_bodies[a.handle].particle_position(k)));
        }
        let remaining = b.w.bodies[b.rigid].linvel() - velocity;
        let lost =
            (Scene::velocity() - base.rotation.inverse() * remaining) * b.w.bodies[b.rigid].mass();
        assert!(momentum(s).distance(lost) < 1e-4);
    }
    eprintln!("translating gauge {ja} vs {jb} N s, peak {peak} m");
    assert!(ja > 0.01 && (ja - jb).abs() < 0.02 * ja && peak < 0.001);
}

// The view turns while the laboratory and its unforced sheet stay inertial.
#[test]
fn turning_observer_preserves_an_off_center_impact_and_the_refitted_mesh() {
    let origin = Vector::new(-3., 2., 4.);
    let omega = Vector::new(0.24, -0.37, 0.33);
    let initial = Rotation::from_scaled_axis(Vector::new(0.41, -0.54, 0.21));
    let h = 1. / 120.;
    let at = |i: usize| SoftMeshFrame {
        pose: Pose::from_parts(
            origin,
            Rotation::from_scaled_axis(omega * (h * i as f32)) * initial,
        ),
        motion: MappedMotion {
            origin,
            angular: omega,
            linear: Vector::ZERO,
        },
    };
    let (mut control, mut turn) = (Scene::new(None), Scene::new(Some(at(0).pose)));
    for scene in [&mut control, &mut turn] {
        let params = &mut scene.w.integration_parameters;
        params.dt = h;
        params.num_solver_iterations = 1;
        params.soft_bodies.max_extra_substeps = 0;
        params.num_internal_pgs_iterations = 32;
        params.num_internal_stabilization_iterations = 0;
        params.contact_recycling = false;
    }
    let s = &mut turn.w.soft_bodies[turn.handle];
    for k in 0..s.num_particles() {
        let x = initial * s.particle_position(k);
        s.set_particle_velocity(k, initial.inverse() * (-omega.cross(x)));
    }
    let (mut error, mut balance, mut impulse, mut ordinary) = (0_f32, 0_f32, 0_f32, 0_f32);
    for i in 0..40 {
        let (a, b) = (at(i), at(i + 1));
        let into = b.pose.rotation.inverse();
        let s = &mut turn.w.soft_bodies[turn.handle];
        let revision = s.topology_version();
        assert!(s.set_mesh_frame(turn.active, Some(a)));
        assert!(s.set_next_mesh_frame(turn.active, b));
        for k in 0..s.num_particles() {
            let r = a.pose.rotation * s.particle_position(k);
            let delta = h * omega.cross(r);
            let target = into * (r + delta);
            assert!(s.transport_particle(
                k,
                SoftMeshFrame {
                    pose: Pose::from_parts(target, into * a.pose.rotation),
                    motion: MappedMotion {
                        origin: target,
                        linear: into * (-omega.cross(delta)),
                        angular: into * (-omega),
                    }
                }
            ));
        }
        ordinary += control.step();
        turn.w.step();
        impulse += turn
            .w
            .contact_pair(turn.ball, turn.active)
            .map_or(0., |p| p.total_impulse_magnitude());
        let s = &turn.w.soft_bodies[turn.handle];
        assert_eq!(s.topology_version(), revision);
        let mesh = s.mesh_of(turn.active).unwrap();
        let co = &turn.w.colliders[turn.active];
        let vertices = co.shape().as_trimesh().unwrap().vertices();
        let body = &turn.w.bodies[turn.rigid];
        let mut total = body.mass() * body.linvel();
        for (k, p) in control.w.soft_bodies[control.handle]
            .particles()
            .iter()
            .enumerate()
        {
            let point = mesh.vertex(s, k);
            assert!(point.distance(*co.position() * vertices[k]) < 1e-5);
            error = error.max(point.distance(origin + initial * p.position()));
            total += p.mass() * mesh.vertex_velocity(s, k);
        }
        balance = balance.max(total.distance(0.18 * (initial * Scene::velocity())));
    }
    eprintln!(
        "turning observer, impact {impulse} vs {ordinary} N s, peak {error} m, balance {balance} N s"
    );
    assert!(
        error < 0.001
            && balance < 0.0001
            && ordinary > 0.01
            && (impulse - ordinary).abs() < 0.02 * ordinary
    );
}
