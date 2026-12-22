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
}

impl PhysicsHooks for Clip {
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
        w.gravity = Vector::new(0., -9.81, 0.);
        let (cube, collider) = w.insert(
            RigidBodyBuilder::dynamic()
                .translation(Vector::new(-0.1, 0.5, z))
                .can_sleep(false),
            ColliderBuilder::cuboid(0.5, 0.5, 0.5).active_hooks(if case == Case::Turned {
                ActiveHooks::MODIFY_SOLVER_CONTACTS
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
#[ignore = "release timing diagnostic"]
fn awake_cube_step_cost() {
    let mut runs = [Case::Inside, Case::Shared, Case::Turned].map(|case| Sim::new(case, 0., false));
    let mut samples = [Vec::new(), Vec::new(), Vec::new()];
    for round in 0..10 {
        let mut times = [Duration::ZERO; 3];
        for batch in 0..50 {
            for index in 0..3 {
                let i = (index + batch + round) % 3;
                let start = Instant::now();
                for _ in 0..60 {
                    runs[i].step();
                }
                times[i] += start.elapsed();
            }
        }
        if round > 0 {
            for i in 0..3 {
                samples[i].push(times[i]);
            }
        }
    }
    let [inside, shared, turned] = samples.map(|mut s| {
        s.sort();
        s[4].as_secs_f64() * 1e6 / 3000.
    });
    eprintln!(
        "us/step inside {inside:.3}, shared {shared:.3}, turned {turned:.3}, ratios {:.3}x / {:.3}x",
        turned / inside,
        turned / shared
    );
}
