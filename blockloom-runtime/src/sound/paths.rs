//! Repeatability and cost of exact endpoint reuse in the native query scope.
use super::*;
use bevy::ecs::system::RunSystemOnce;
use blockloom_core::{
    physics::query::{self, QueryFilter, QueryOutcome, QueryRequest, QueryService},
    project::{Actor, Project},
    scene::{BodyKind, Mode, Physics, Visual},
    soundscape::Occlusion,
};
use std::{cell::RefCell, time::Instant};

fn room(mode: Mode, copies: usize, rotation: f32) -> App {
    let mut scene = Project::starter("Acoustic probe", mode);
    scene.actors.clear();
    for i in 0..copies {
        let color = "#ffffff".into();
        let visual = if mode.is_3d() {
            Visual::Cuboid {
                size: [0.2, 1.2, 1.2],
                color,
            }
        } else {
            Visual::Rect {
                size: [20., 120.],
                color,
            }
        };
        let mut wall = Actor::new(format!("Wall {i}"), visual);
        let pose = wall.components.placement_mut();
        pose.position = [0.; 3];
        pose.rotation[if mode.is_3d() { 1 } else { 2 }] = rotation;
        wall.components.set_physics(Physics {
            body: BodyKind::Static,
            ..default()
        });
        scene.add_actor(wall);
    }
    let (_, incoming) = std::sync::mpsc::channel();
    let mut engine = Engine::new(incoming, mode);
    engine.project = scene;
    engine.vm.load(&engine.project);
    let mut app = crate::simulation::headless(engine, mode, true);
    for _ in 0..4 {
        app.update();
    }
    app
}

fn sample(points: &[Vec3], ear: Vec3, share: bool) -> (Vec<Goal>, usize) {
    let walls = Occlusion {
        enabled: true,
        ..default()
    };
    let mut solves = 0;
    let mut paths = ProbePaths::default();
    let goals = points
        .iter()
        .map(|&p| {
            let mut solve = || {
                solves += 1;
                heard(&walls, p, ear, false).0
            };
            if share {
                paths.resolve(p, false, solve)
            } else {
                solve()
            }
        })
        .collect();
    (goals, solves)
}

#[test]
fn equal_endpoints_reuse_only_this_ears_same_physics_snapshot() {
    let mut app = room(Mode::TwoD, 1, 0.);
    app.world_mut()
        .run_system_once(|queries: crate::queries::PhysicsAccess| {
            queries.scope(1, || {
                let p = Vec3::new(-180., 0., 0.);
                let points = [
                    p,
                    p.with_z(17.),
                    p.with_x(p.x.next_up()),
                    p.with_y(300.),
                    p.with_y(300.),
                ];
                let mut direct = None;
                for ear in [Vec3::X * 180., Vec3::X * (-120.)] {
                    let (a, _) = sample(&points, ear, false);
                    let (b, count) = sample(&points, ear, true);
                    assert_eq!(count, 3);
                    assert_eq!(a, b);
                    assert_eq!(a, sample(&points, ear, false).0);
                    if let Some(previous) = direct {
                        assert_ne!(previous, a[0]);
                    }
                    direct = Some(a[0]);
                }
                let mut paths = ProbePaths::default();
                let mut count = 0;
                for position in [p, p, p.with_z(1.), p.with_z(f32::NAN), p.with_z(f32::NAN)] {
                    paths.resolve(position, true, || {
                        count += 1;
                        (default(), None)
                    });
                }
                assert_eq!(count, 4);
            })
        })
        .unwrap();
}

struct Tape<'a> {
    world: &'a dyn QueryService,
    rays: RefCell<Vec<QueryOutcome>>,
}

impl QueryService for Tape<'_> {
    fn run(&self, request: &QueryRequest, filter: &QueryFilter, limit: usize) -> QueryOutcome {
        self.world.run(request, filter, limit)
    }

    fn acoustic(&self, request: &QueryRequest, filter: &QueryFilter, limit: usize) -> QueryOutcome {
        let hits = self.world.acoustic(request, filter, limit);
        self.rays.borrow_mut().push(hits.clone());
        hits
    }
}

fn check_tape(world: &dyn QueryService, is_3d: bool, copies: usize) {
    let tape = Tape {
        world,
        rays: default(),
    };
    let ear = Vec3::X * if is_3d { 1.8 } else { 180. };
    let walls = Occlusion {
        enabled: true,
        ..default()
    };
    let request = QueryRequest::Ray {
        from: ear.to_array(),
        to: (-ear).to_array(),
        all: true,
    };
    query::with_service(&tape, 23, || {
        query::QueryState::default().scope(|| {
            let initial = query::ask("probe", &request, &QueryFilter::default(), 2);
            let measure = || {
                let goal = heard(&walls, -ear, ear, is_3d).0;
                let trace = tape.rays.take();
                assert_eq!(trace[0].hits.len(), copies.min(16));
                assert_eq!(trace[0].overflow, copies > 16);
                assert!(trace.iter().all(|r| r.error.is_none()));
                if copies == 1 {
                    assert!(goal.1.is_some(), "expected a path around the wall");
                }
                let bits = (
                    [goal.0.gain, goal.0.muffle].map(f32::to_bits),
                    goal.1.map(|p| p.to_array().map(f32::to_bits)),
                );
                (bits, serde_json::to_vec(&trace).unwrap())
            };
            let reference = measure();
            for _ in 0..8 {
                assert_eq!(measure(), reference);
            }
            let mut shared = ProbePaths::default();
            let mut layers = Vec::new();
            for _ in 0..32 {
                layers.push(shared.resolve(-ear, is_3d, || heard(&walls, -ear, ear, is_3d).0));
            }
            assert!(layers.iter().all(|g| *g == layers[0]));
            assert_eq!(serde_json::to_vec(&tape.rays.take()).unwrap(), reference.1);
            query::record_of("probe", |record| assert_eq!(record, Some(&initial)));
        })
    });
}

#[test]
fn tied_rotated_and_truncated_hits_repeat_without_touching_reporters() {
    for (copies, rotation) in [(1, 0.), (2, 17.), (20, -11.)] {
        let mut two = room(Mode::TwoD, copies, rotation);
        two.world_mut()
            .run_system_once(move |world: crate::queries::d2::World2| {
                check_tape(&world.service(), false, copies)
            })
            .unwrap();
        let mut three = room(Mode::ThreeD, copies, rotation);
        three
            .world_mut()
            .run_system_once(move |world: crate::queries::d3::World3| {
                check_tape(&world.service(), true, copies)
            })
            .unwrap();
    }
}

fn benchmark() {
    for n in [1, 8, 32, 128] {
        for packed in [false, true] {
            for y in [0., 300.] {
                let points: Vec<_> = (0..n)
                    .map(|i| {
                        Vec3::new(
                            -180.,
                            y + if packed { 0. } else { i as f32 * 0.1 },
                            i as f32,
                        )
                    })
                    .collect();
                let ear = Vec3::new(180., y, 0.);
                let (expected, _) = sample(&points, ear, false);
                let walls = Occlusion {
                    enabled: true,
                    ..default()
                };
                let rays: usize = points
                    .iter()
                    .map(|source| {
                        let hearing = blockloom_core::audibility::hear_in_world(
                            source.with_z(0.).to_array(),
                            ear.to_array(),
                            false,
                            &walls,
                        );
                        assert_eq!(
                            hearing.route == blockloom_core::audibility::Route::Bent,
                            y == 0.
                        );
                        hearing.rays as usize
                    })
                    .sum();
                let saved = if packed { rays / n } else { rays };
                let mut runs = [vec![], vec![]];
                for i in 0..100 {
                    for which in [i % 2, 1 - i % 2] {
                        let start = Instant::now();
                        let (goals, count) = sample(&points, ear, which == 1);
                        let elapsed = start.elapsed().as_nanos();
                        assert_eq!(goals, expected);
                        assert_eq!(count, if packed && which == 1 { 1 } else { n });
                        if i >= 10 {
                            runs[which].push(elapsed);
                        }
                    }
                }
                let stats = runs.map(|mut r| {
                    r.sort_unstable();
                    [50, 95, 99].map(|p| r[r.len() * p / 100])
                });
                eprintln!(
                    "voices {n} packed {packed} y {y} rays {rays}/{saved} baseline/reuse ns p50 p95 p99 {stats:?}"
                );
            }
        }
    }
}

#[test]
#[ignore = "native Rapier timing comparison"]
fn probe_cost() {
    let mut app = room(Mode::TwoD, 1, 0.);
    app.world_mut()
        .run_system_once(|queries: crate::queries::PhysicsAccess| queries.scope(1, benchmark))
        .unwrap();
}
