//! Study 027. One awake cube on the seam between two floors, one turned 90 degrees.
use blockloom_core::physics::doorway::Side;
use blockloom_core::physics::doorway3::Doorway3;
use blockloom_core::tilemap::{RoomBounds, RoomDoorway3, RoomFace};
use rapier3d::prelude::*;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq)]
enum Case {
    Inside,
    Shared,
    Turned,
}

struct Clip {
    door: Doorway3,
    cube: ColliderHandle,
    proxy: ColliderHandle,
    stitch: bool,
}

impl PhysicsHooks for Clip {
    fn filter_contact_pair(&self, ctx: &PairFilterContext) -> Option<SolverFlags> {
        let mut flags = SolverFlags::COMPUTE_RIGID_IMPULSES;
        let other = if ctx.collider1 == self.cube {
            ctx.rigid_body2
        } else {
            ctx.rigid_body1
        };
        if self.stitch && !other.is_some_and(|h| ctx.bodies[h].is_moving()) {
            flags |= SolverFlags::STITCH_SUPPORT;
        }
        Some(flags)
    }

    fn modify_solver_contacts(&self, ctx: &mut ContactModificationContext) {
        let second = ctx.collider1 == self.cube;
        let other = if second { ctx.collider2 } else { ctx.collider1 };
        let Some(rigid) = ctx.rigid_mut() else { return };
        rigid.solver_contacts.retain(|point| {
            let p = if second { point.anchor2 } else { point.anchor1 };
            self.door.openings[0].keep_anchor(other == self.proxy, p.to_array().into())
        });
    }
}

struct Sim {
    w: PhysicsWorld,
    cube: RigidBodyHandle,
    hooks: Clip,
}

impl Sim {
    fn new(case: Case, z: f32, junk: bool) -> Self {
        let door = Doorway3::new(
            RoomBounds {
                min: [-8., 0., -4.],
                max: [0., 4., 4.],
            },
            RoomBounds {
                min: [16., 0., 0.],
                max: [24., 4., 8.],
            },
            &RoomDoorway3 {
                to_face: RoomFace::Back,
                size: [3., 4.],
                ..Default::default()
            },
        )
        .unwrap();
        let mut w = PhysicsWorld::default();
        w.physics_pipeline
            .set_stitch_static_contacts(case == Case::Turned);
        w.gravity = Vector::new(0., -9.81, 0.);
        let (cube, collider) = w.insert(
            RigidBodyBuilder::dynamic()
                .translation(Vector::new(-0.1, 0.5, z))
                .can_sleep(false),
            ColliderBuilder::cuboid(0.5, 0.5, 0.5).active_hooks(if case == Case::Turned {
                ActiveHooks::MODIFY_SOLVER_CONTACTS | ActiveHooks::FILTER_CONTACT_PAIRS
            } else {
                ActiveHooks::empty()
            }),
        );
        let half = if case == Case::Inside { 8. } else { 4. };
        w.colliders.insert(
            ColliderBuilder::cuboid(half, 0.25, 4.).translation(Vector::new(half - 8., -0.25, 0.)),
        );
        let proxy = match case {
            Case::Inside => ColliderHandle::invalid(),
            Case::Shared => w.colliders.insert(
                ColliderBuilder::cuboid(4., 0.25, 4.).translation(Vector::new(4., -0.25, 0.)),
            ),
            Case::Turned => {
                let original = Vector::new(20., -0.25, 4.);
                w.colliders
                    .insert(ColliderBuilder::cuboid(4., 0.25, 4.).translation(original));
                let frame = door.map(Side::B);
                let mapped = Vector::from(frame.point(original.to_array().into()).to_array());
                let matrix =
                    rapier3d::math::Matrix::from_cols_array(&frame.rotation.to_cols_array());
                let rotation = Rotation::from_mat3(&matrix).normalize();
                w.insert(
                    RigidBodyBuilder::kinematic_position_based()
                        .pose(Pose::from_parts(mapped, rotation)),
                    ColliderBuilder::cuboid(4., 0.25, 4.),
                )
                .1
            }
        };
        if junk {
            w.colliders
                .insert(ColliderBuilder::cuboid(0.1, 1., 1.).translation(Vector::new(0.3, 1., 0.)));
        }
        Self {
            w,
            cube,
            hooks: Clip {
                door,
                cube: collider,
                proxy,
                stitch: true,
            },
        }
    }

    fn step(&mut self) {
        self.w.step_with_events(&self.hooks, &());
    }
}

#[test]
fn split_floor_stays_level_and_ignores_a_wall_behind_the_opening() {
    for z in [-0.4, -0.2, 0., 0.2, 0.4] {
        let mut shared = Sim::new(Case::Shared, z, false);
        let mut turned = Sim::new(Case::Turned, z, true);
        for tick in 0..600 {
            shared.step();
            turned.step();
            let body = &turned.w.bodies[turned.cube];
            let reference = &shared.w.bodies[shared.cube];
            assert!(
                (body.translation() - reference.translation()).length() < 0.01,
                "tick {tick}: {:?}",
                body.translation()
            );
            assert!(body.rotation().angle_between(*reference.rotation()).abs() < 0.01);
            assert!(body.translation().y > 0.48);
            let pair = turned
                .w
                .narrow_phase
                .contact_pair(turned.hooks.cube, turned.hooks.proxy)
                .unwrap();
            assert!(pair.has_any_active_contact());
        }
    }
}

#[test]
fn awake_cube_step_cost() {
    // Interleave short batches. Take medians so a descheduled thread cannot skew a lane.
    let mut rounds = Vec::new();
    for round in 0..5 {
        let mut samples: [Vec<Duration>; 3] = std::array::from_fn(|_| Vec::with_capacity(3000));
        for z in [-0.4, -0.2, 0., 0.2, 0.4] {
            let mut runs =
                [Case::Inside, Case::Shared, Case::Turned].map(|case| Sim::new(case, z, false));
            for batch in 0..11 {
                for lane in 0..3 {
                    let i = (lane + batch + round) % 3;
                    for _ in 0..60 {
                        let start = Instant::now();
                        runs[i].step();
                        let elapsed = start.elapsed();
                        if batch > 0 {
                            samples[i].push(elapsed);
                        }
                    }
                }
            }
            for sim in runs {
                let body = &sim.w.bodies[sim.cube];
                assert!(!body.is_sleeping() && body.translation().y > 0.48);
            }
        }
        let [inside, shared, turned] = samples.map(|mut s| {
            s.sort_unstable();
            s[s.len() / 2].as_secs_f64() * 1e6
        });
        rounds.push((turned / inside, turned / shared, inside, shared, turned));
    }
    rounds.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (single, split, inside, shared, turned) = rounds[2];
    eprintln!(
        "us/step inside {inside:.3}, shared {shared:.3}, turned {turned:.3}, ratios {single:.3}x / {split:.3}x"
    );
    if !cfg!(debug_assertions) {
        assert!(
            single <= 1.15,
            "turned door costs {single:.3}x the single floor"
        );
        assert!(
            split <= 1.15,
            "turned door costs {split:.3}x the split floor"
        );
    }
}

#[test]
fn each_floor_carries_half_the_weight_on_its_outer_edge() {
    for z in [-0.4, -0.2, 0., 0.2, 0.4] {
        let mut sim = Sim::new(Case::Turned, z, false);
        for _ in 0..120 {
            sim.step();
        }
        let cube = &sim.w.bodies[sim.cube];
        assert!(!cube.is_sleeping());
        let expected = 0.5 * cube.mass() * 9.81 / 60.;
        let mut count = 0;
        for pair in sim
            .w
            .narrow_phase
            .contact_pairs()
            .filter(|p| p.has_any_active_contact())
        {
            let m = &pair.manifolds()[0];
            let impulse = pair.total_impulse_magnitude();
            assert_eq!(m.data.solver_contacts.len(), 4);
            assert!(
                (impulse - expected).abs() < 1.0e-4,
                "{z}: {impulse} vs {expected}"
            );
            let mut loaded = 0;
            for sc in &m.data.solver_contacts {
                let (a, b) = m.data.solver_contact_world_points(sc, &sim.w.bodies);
                assert!(a.distance(b) < 0.001);
                if m.points[sc.contact_indices()[0] as usize].data.impulse > 0. {
                    assert!(a.x.abs() > 0.3, "load at the seam {a:?}");
                    loaded += 1;
                }
            }
            assert_eq!(loaded, 2);
            count += 1;
        }
        assert_eq!(count, 2);
    }
}

#[test]
fn a_gap_different_material_or_moving_support_keeps_both_constraints() {
    for case in 0..4 {
        let make = |stitch| {
            let mut s = Sim::new(Case::Turned, 0., false);
            s.hooks.stitch = stitch;
            let proxy = &mut s.w.colliders[s.hooks.proxy];
            let body = &mut s.w.bodies[proxy.parent().unwrap()];
            match case {
                0 => body.set_translation(body.translation() + Vector::X * 0.03, true),
                1 => proxy.set_friction(0.1),
                2 => proxy.set_restitution(0.2),
                _ => (),
            }
            s
        };
        let mut fast = make(true);
        let mut reference = make(false);
        for i in 0..60 {
            for sim in [&mut fast, &mut reference] {
                if case == 3 {
                    let body =
                        &mut sim.w.bodies[sim.w.colliders[sim.hooks.proxy].parent().unwrap()];
                    body.set_next_kinematic_translation(body.translation() + Vector::Z * 0.01);
                }
                sim.step();
            }
            let a = &fast.w.bodies[fast.cube];
            let b = &reference.w.bodies[reference.cube];
            assert!(
                a.translation().distance(b.translation()) < 0.001,
                "case {case}, tick {i}"
            );
            assert!(a.rotation().angle_between(*b.rotation()).abs() < 0.002);
        }
    }
}

#[test]
fn a_push_leaves_the_same_floor_on_the_same_tick() {
    for sign in [-1., 1.] {
        for z in [-0.4, -0.2, 0., 0.2, 0.4] {
            let mut fast = Sim::new(Case::Turned, z, true);
            let mut reference = Sim::new(Case::Turned, z, true);
            reference.hooks.stitch = false;
            for tick in 0..120 {
                for sim in [&mut fast, &mut reference] {
                    if tick == 30 {
                        sim.w.bodies[sim.cube].set_linvel(Vector::X * (3. * sign), true);
                    }
                    sim.step();
                }
                let active = |s: &Sim| {
                    let mut mask = 0;
                    for pair in
                        s.w.narrow_phase
                            .contact_pairs()
                            .filter(|p| p.has_any_active_contact())
                    {
                        mask |= if [pair.collider1, pair.collider2].contains(&s.hooks.proxy) {
                            2
                        } else {
                            1
                        };
                    }
                    mask
                };
                assert_eq!(
                    active(&fast),
                    active(&reference),
                    "{sign}, {z}, tick {tick}"
                );
                let a = &fast.w.bodies[fast.cube];
                let b = &reference.w.bodies[reference.cube];
                assert!(
                    a.translation().distance(b.translation()) < 0.01,
                    "{sign}, {z}, tick {tick}: {:?} vs {:?}",
                    a.translation(),
                    b.translation()
                );
            }
        }
    }
}

#[test]
fn a_resting_face_rechecks_filters_materials_and_skin() {
    let mut sim = Sim::new(Case::Turned, 0., false);
    for _ in 0..120 {
        sim.step();
    }
    let inspect = |sim: &Sim| {
        let p = sim
            .w
            .narrow_phase
            .contact_pair(sim.hooks.cube, sim.hooks.proxy)
            .unwrap();
        let face = &p.manifolds()[0].data;
        (
            face.solver_flags,
            face.friction,
            face.restitution,
            face.solver_contacts[0].dist,
        )
    };
    let (flags, friction, _, depth) = inspect(&sim);
    assert!(flags.contains(SolverFlags::STITCH_SUPPORT));
    sim.w.colliders[sim.hooks.proxy].set_friction(0.1);
    sim.step();
    assert!(inspect(&sim).1 < friction);
    sim.w.colliders[sim.hooks.proxy].set_restitution(0.5);
    sim.step();
    assert!(inspect(&sim).2 > 0.);
    sim.w.colliders[sim.hooks.proxy].set_contact_skin(0.01);
    sim.step();
    assert!(inspect(&sim).3 < depth - 0.009);
    sim.hooks.stitch = false;
    sim.step();
    assert!(!inspect(&sim).0.contains(SolverFlags::STITCH_SUPPORT));
    sim.w.colliders[sim.hooks.proxy].set_active_collision_types(ActiveCollisionTypes::empty());
    sim.w.colliders[sim.hooks.cube].set_active_collision_types(ActiveCollisionTypes::empty());
    sim.step();
    assert!(
        !sim.w
            .narrow_phase
            .contact_pair(sim.hooks.cube, sim.hooks.proxy)
            .is_some_and(|p| p.has_any_active_contact())
    );
}
