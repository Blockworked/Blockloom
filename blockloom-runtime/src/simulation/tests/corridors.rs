//! Corridors with real bodies on them: what is walked, rolled along, shot
//! at and ridden is the baked solid, joint by joint.

use super::*;
use crate::corridors::{Corridors, standing};
use crate::engine::PhysicsPose;
use crate::queries::d3::World3;
use bevy::ecs::system::RunSystemOnce;
use bevy_rapier3d::prelude as rp;
use blockloom_core::components::ActorComponent;
use blockloom_core::corridor::kernel::{Ends, Near};
use blockloom_core::corridor::{Corridor, Join, Look, Path, Preset, Settled, Upright};
use blockloom_core::physics::query::{QueryFilter, QueryRequest, QueryService};
use blockloom_core::physics::spec::{ColliderShape, ColliderSpec};
use blockloom_core::physics::{controller, motor};
use blockloom_core::scene::{BodyKind, Physics};
use std::collections::HashMap;
use std::path::PathBuf;

const SPEED: f32 = 4.0;

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("blockloom-ride-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn corridor(dir: &std::path::Path, id: &str, preset: Preset, places: &[[f32; 3]]) -> Actor {
    let mut corridor = Corridor::starter(preset);
    corridor.source.path = Path::through(places.iter().copied());
    if preset == Preset::Pipe {
        corridor.source.path.upright = Upright::Carried;
    }
    let settled = corridor.settle(dir, Look::Source);
    assert_eq!(settled, Settled::Baked, "{:?}", corridor.refused);
    let mut actor = blank(id);
    actor.components.insert(ActorComponent::Corridor {
        corridor: Box::new(corridor),
    });
    actor.components.insert(ActorComponent::Collider {
        collider: ColliderSpec::new(ColliderShape::Corridor),
    });
    actor
}

fn blank(id: &str) -> Actor {
    let mut actor = Actor::new(
        id,
        Visual::Sphere {
            radius: 0.5,
            color: "#ffffff".into(),
        },
    );
    actor.id = id.into();
    actor.components.remove("Look");
    actor.components.remove("Body");
    actor
}

/// A world of `actors` and, `at` somewhere, the first person player of the
/// sample.
fn world(dir: &std::path::Path, actors: Vec<Actor>, at: Option<[f32; 3]>) -> App {
    let mut project =
        blockloom_core::physics::sample::build("first-person", "Roads", Mode::ThreeD).unwrap();
    project
        .actors
        .retain(|a| at.is_some() && a.name == "Player");
    if let Some(at) = at {
        let player = &mut project.actors[0];
        player.id = "Player".into();
        player.graph = Default::default();
        player.components.placement_mut().position = at;
    }
    for actor in actors {
        project.add_actor(actor);
    }
    playing(dir, project)
}

fn playing(dir: &std::path::Path, project: blockloom_core::project::Project) -> App {
    blockloom_core::value::register_blockloom_operators();
    let (_sender, incoming) = std::sync::mpsc::channel();
    let mut engine = Engine::new(incoming, Mode::ThreeD);
    engine.vm.load(&project);
    engine.project = project;
    engine.project_dir = Some(dir.to_path_buf());
    let mut app = headless(engine, Mode::ThreeD, true);
    app.update();
    app.update();
    app
}

fn at(app: &App, actor: &str) -> Transform {
    let entity = app.world().non_send::<Engine>().entities[actor];
    app.world().get::<PhysicsPose>(entity).unwrap().0
}

/// Where `p` is beside `road`, which stands at `stood`.
fn beside(app: &App, road: &str, p: Vec3) -> Near {
    let stood = at(app, road);
    let corridors = app.world().resource::<Corridors>();
    let on = corridors.standing(road, &stood).expect("a baked corridor");
    on.nearest(p.to_array().map(f64::from).into())
}

fn over_ground(app: &mut App, here: Vec3) -> f64 {
    let ray = QueryRequest::Ray {
        from: here.to_array(),
        to: (here - Vec3::Y * 3.0).to_array(),
        all: false,
    };
    let filter = QueryFilter {
        exclude_actors: vec!["Player".into()],
        ..default()
    };
    let hits = app
        .world_mut()
        .run_system_once(move |world: World3| world.service().run(&ray, &filter, 1))
        .unwrap()
        .hits;
    let hit = hits
        .first()
        .unwrap_or_else(|| panic!("nothing under {here}"));
    f64::from(hit.distance)
}

/// Walks the player along `road` to `to` metres, steering back to `right` of
/// the middle, and answers how far its middle was off the ground straight
/// below it on the way.
fn walk(app: &mut App, road: &str, right: f64, to: f64) -> Vec<f64> {
    let mut heights = Vec::new();
    let start = beside(app, road, at(app, "Player").translation).along;
    let way = (to - start).signum();
    let ticks = (to - start).abs() / f64::from(SPEED) * 60.0 * 1.3;
    for tick in 0..ticks as usize + 120 {
        let here = at(app, "Player").translation;
        let near = beside(app, road, here);
        if (to - near.along) * way <= 0.0 {
            return heights;
        }
        // Settled on its feet before it counts.
        if tick > 30 {
            heights.push(over_ground(app, here));
        }
        let stood = at(app, road);
        let corridors = app.world().resource::<Corridors>();
        let on = standing(corridors.track(road).unwrap(), &stood);
        let ahead = on.at(near.along + way, Ends::Clamp).unwrap();
        let goal = ahead.beside(right, 0.0).to_array().map(|v| v as f32);
        let mut way = Vec3::from_array(goal) - here;
        way.y = 0.0;
        assert!(motor::walk(
            "Player",
            (way.normalize_or_zero() * SPEED).to_array()
        ));
        app.update();
    }
    let near = beside(app, road, at(app, "Player").translation);
    panic!("stuck at {near:?} on {road}, going to {to}");
}

/// The most a height changes from one tick to the next.
fn jolts(heights: impl Iterator<Item = f64>) -> f64 {
    let all: Vec<f64> = heights.collect();
    all.windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0, f64::max)
}

/// What walking down a plain slab of `slope` degrees does: a walker leaves
/// the ground a little and is set back on it, joints or none.
fn slab_jolts(slope: f32) -> f64 {
    let dir = temp("slab");
    let mut slab = blank("slab");
    slab.components.set_visual(Visual::Cuboid {
        color: "#ffffff".into(),
        size: [8.0, 1.0, 80.0],
    });
    slab.components.placement_mut().rotation = [slope, 0.0, 0.0];
    slab.components.insert(ActorComponent::Collider {
        collider: ColliderSpec::from_look(),
    });
    let down = slope.to_radians();
    let start = [0.0, 30.0 * down.sin() + 1.6, -30.0 * down.cos()];
    let mut app = world(&dir, vec![slab], Some(start));
    let mut heights = Vec::new();
    for tick in 0..600 {
        assert!(motor::walk("Player", [0.0, 0.0, SPEED]));
        app.update();
        if tick > 30 {
            let here = at(&app, "Player").translation;
            heights.push(over_ground(&mut app, here));
        }
    }
    let _ = std::fs::remove_dir_all(dir);
    jolts(heights.into_iter())
}

const WINDING: [[f32; 3]; 6] = [
    [0.0, 0.0, 0.0],
    [2.0, 0.5, -15.0],
    [-6.0, 3.0, -32.0],
    [4.0, 5.0, -50.0],
    [20.0, 3.5, -60.0],
    [38.0, 0.0, -62.0],
];

#[test]
fn a_walker_follows_roads_paths_and_pipes_without_catching_on_a_seam() {
    for (preset, right) in [
        (Preset::Road, 1.6),
        (Preset::Path, 0.0),
        (Preset::Pipe, 0.0),
    ] {
        let dir = temp(preset.name());
        let road = corridor(&dir, "road", preset, &WINDING);
        let start = match preset {
            Preset::Pipe => [0.0, 0.2, -2.0],
            _ => [right as f32, 1.3, -2.0],
        };
        let mut app = world(&dir, vec![road], Some(start));
        let steepest = {
            let corridors = app.world().resource::<Corridors>();
            let track = corridors.track("road").unwrap();
            (0..=track.length() as usize)
                .filter_map(|m| track.at(m as f64, Ends::Clamp))
                .map(|pose| pose.slope().abs())
                .fold(0.0, f64::max)
        };
        let long = app.world().resource::<Corridors>();
        let long = long.track("road").unwrap().length();
        let there = walk(&mut app, "road", right, long - 1.5);
        let back = walk(&mut app, "road", right, 1.5);
        let plain = slab_jolts(steepest as f32);
        for heights in [there, back] {
            let mut sorted: Vec<f64> = heights.clone();
            sorted.sort_by(f64::total_cmp);
            let usual = sorted[sorted.len() / 2];
            // A capsule's middle is a little higher over a slope than over
            // the flat. A seam that threw it up would show here.
            let worst = heights
                .iter()
                .map(|h| (h - usual).abs())
                .fold(0.0, f64::max);
            assert!(worst < 0.12, "{preset:?}: {worst} m off {usual}");
            // From one tick to the next it moves no more than on a slab.
            let jolt = jolts(heights.iter().copied());
            assert!(
                jolt < plain + 0.01,
                "{preset:?}: jolted {jolt} m in a tick, a slab {plain} m"
            );
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[test]
fn a_ball_rolls_down_a_road_as_on_one_plane() {
    let dir = temp("ball");
    // Straight down a hill, with rings every few metres it must not feel.
    let mut road = corridor(
        &dir,
        "road",
        Preset::Path,
        &[[0.0, 0.0, 0.0], [0.0, -10.0, -60.0]],
    );
    let spec = road.components.corridor_mut().unwrap();
    let before = spec.clone();
    spec.source.quality.step = 0.7;
    // Flat on top, so it can't roll off the crown.
    spec.source.profile.strips[0].points =
        vec![[-1.0, -0.25], [1.0, -0.25], [1.0, 0.0], [-1.0, 0.0]];
    spec.carry(&before);
    assert_eq!(spec.settle(&dir, Look::Source), Settled::Baked);
    assert!(spec.baked.as_ref().unwrap().stats.rings > 80);
    let mut ball = Actor::new(
        "ball",
        Visual::Sphere {
            radius: 0.3,
            color: "#ffffff".into(),
        },
    );
    ball.id = "ball".into();
    ball.components.placement_mut().position = [0.0, 0.2, -1.0];
    ball.components.set_physics(Physics {
        body: BodyKind::Dynamic,
        friction: 0.8,
        restitution: 0.0,
        ..default()
    });
    let mut app = world(&dir, vec![road, ball], None);
    let mut heights = Vec::new();
    for tick in 0..600 {
        app.update();
        let near = beside(&app, "road", at(&app, "ball").translation);
        assert!(near.right.abs() < 0.05, "pushed aside: {near:?}");
        if near.along > 55.0 {
            break;
        }
        if tick > 60 {
            heights.push(near.above);
        }
    }
    let (lo, hi) = heights
        .iter()
        .fold((f64::MAX, f64::MIN), |(l, h), v| (l.min(*v), h.max(*v)));
    assert!(heights.len() > 60 && hi - lo < 0.01, "{lo} to {hi}");
    let entity = app.world().non_send::<Engine>().entities["ball"];
    let speed = app
        .world()
        .get::<rp::Velocity>(entity)
        .unwrap()
        .linear
        .length();
    // Rolling, 5/7 g sin a over 54 m: nothing on the way slowed it.
    let slope = (10.0f32 / 3700f32.sqrt()).asin();
    let free = (2.0 * 5.0 / 7.0 * 9.81 * slope.sin() * 54.0).sqrt();
    assert!((speed / free - 1.0).abs() < 0.05, "{speed} for {free}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn rays_meet_the_surface_that_is_drawn() {
    let dir = temp("rays");
    let road = corridor(&dir, "road", Preset::Road, &WINDING);
    let mut app = world(&dir, vec![road], None);
    let mut tried = 0;
    let long = app
        .world()
        .resource::<Corridors>()
        .track("road")
        .unwrap()
        .length();
    for i in 0..400 {
        let along = 0.3 + (long - 0.6) * f64::from(i) / 399.0;
        for right in [-2.5, 0.0, 2.5] {
            let pose = {
                let corridors = app.world().resource::<Corridors>();
                let track = corridors.track("road").unwrap();
                track.at(along, Ends::Clamp).unwrap()
            };
            let [from, to] =
                [2.0, -2.0].map(|up| pose.beside(right, up).to_array().map(|v| v as f32));
            let hits = app
                .world_mut()
                .run_system_once(move |world: World3| {
                    let ray = QueryRequest::Ray {
                        from,
                        to,
                        all: false,
                    };
                    world.service().run(&ray, &QueryFilter::default(), 1)
                })
                .unwrap()
                .hits;
            let hit = hits.first().unwrap_or_else(|| panic!("a hole at {along}"));
            assert_eq!(hit.actor, "road");
            // The road's crown falls 4 cm to its edge.
            let above = 2.0 - f64::from(hit.distance);
            assert!(
                (-0.08..0.08).contains(&above),
                "{above} at {along}, {right}"
            );
            assert!(Vec3::from(hit.normal).y > 0.8);
            tried += 1;
        }
    }
    assert_eq!(tried, 1200);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn an_overpass_is_walked_over_and_under_and_joins_nothing() {
    let dir = temp("bridge");
    let under = corridor(
        &dir,
        "under",
        Preset::Path,
        &[[0.0, 0.0, 20.0], [0.0, 0.0, -20.0]],
    );
    let over = corridor(
        &dir,
        "over",
        Preset::Path,
        &[
            [-30.0, 0.0, 0.0],
            [-12.0, 3.5, 0.0],
            [12.0, 3.5, 0.0],
            [30.0, 0.0, 0.0],
        ],
    );
    let mut app = world(
        &dir,
        vec![under.clone(), over.clone()],
        Some([0.0, 1.2, 17.0]),
    );
    let heights = walk(&mut app, "under", 0.0, 38.5);
    assert!(heights.iter().all(|h| *h < 1.5));
    let mut app = world(&dir, vec![under, over], Some([-28.0, 1.8, 0.0]));
    walk(&mut app, "over", 0.0, 58.0);
    assert!(at(&app, "Player").translation.x > 25.0);
    use blockloom_core::corridor::measure;
    let (id, near) = measure::nearest([0.0, 3.6, 0.0]).unwrap();
    assert_eq!(id, "over");
    assert!((near.along - measure::length("over").unwrap() / 2.0).abs() < 0.1);
    let way =
        blockloom_core::sense::read(|s| s.corridors.network.route(("under", 0.0), ("over", 5.0)));
    assert_eq!(way, None);
    let _ = std::fs::remove_dir_all(dir);
}

/// `place_on_corridor` and the readings, as blocks and scripts call them.
#[test]
fn a_cart_rides_the_rails_and_blocks_read_the_way() {
    use blockloom_core::blocks::{Instruction, InstructionKind as K, Strand};
    use blockloom_core::value::Evaluated;
    let dir = temp("cart");
    let mut main = corridor(&dir, "main", Preset::Rails, &WINDING);
    let long = main
        .components
        .corridor()
        .unwrap()
        .baked
        .as_ref()
        .unwrap()
        .stats
        .length;
    let mut branch = corridor(
        &dir,
        "branch",
        Preset::Rails,
        &[[38.0, 0.0, -62.0], [70.0, 0.0, -62.0]],
    );
    branch.components.corridor_mut().unwrap().joins = vec![Join {
        end: blockloom_core::corridor::JoinEnd::Start,
        to: "main".into(),
        at: long as f32,
    }];
    main.name = "Main line".into();
    let mut cart = blank("cart");
    cart.graph.push_strand(Strand::with_instructions(
        0,
        0,
        [
            K::WhenStarted,
            K::Verb {
                verb: "place_on_corridor".into(),
                args: vec![
                    Value::text("myself"),
                    Value::text("Main line"),
                    Value::number(30.0),
                    Value::text("Track"),
                    Value::number(0.5),
                ],
            },
        ]
        .into_iter()
        .map(Instruction::new)
        .collect::<Vec<_>>(),
    ));
    let mut goal = blank("goal");
    goal.components.placement_mut().position = [60.0, 0.0, -60.0];
    let mut app = world(&dir, vec![main, branch, cart, goal], None);
    for _ in 0..5 {
        app.update();
    }
    let cart = at(&app, "cart");
    let near = beside(&app, "main", cart.translation);
    assert!((near.along - 30.0).abs() < 1e-3, "{near:?}");
    assert!((near.above - 0.77).abs() < 1e-3 && near.right.abs() < 1e-3);
    let pose = {
        let corridors = app.world().resource::<Corridors>();
        corridors
            .track("main")
            .unwrap()
            .at(30.0, Ends::Clamp)
            .unwrap()
    };
    let forward = Vec3::from_array(pose.forward.to_array().map(|v| v as f32));
    assert!((cart.rotation * Vec3::NEG_Z).distance(forward) < 1e-3);

    let read = |verb: &str, args: &[&str]| {
        let args: Vec<Evaluated> = args.iter().map(|a| Evaluated::Text((*a).into())).collect();
        blockloom_core::verbs::read(verb, &args).unwrap()
    };
    let number = |v: Evaluated| v.as_number().unwrap();
    assert!((number(read("corridor_length", &["Main line"])) - long).abs() < 1e-3);
    let along = number(read("corridor_near", &["metres along", "cart", "main"]));
    assert!((along - 30.0).abs() < 1e-2, "{along}");
    let slope = number(read("corridor_at", &["slope", "main", "10", "0"]));
    assert!(slope > 2.0, "{slope}");
    assert_eq!(
        read("corridor_route", &["corridor now", "cart", "goal"]).as_text(),
        "main"
    );
    assert_eq!(
        read("corridor_route", &["corridor next", "cart", "goal"]).as_text(),
        "branch"
    );
    let metres = number(read("corridor_route", &["metres", "cart", "goal"]));
    assert!((metres - (long - 30.0) - 22.0).abs() < 0.1, "{metres}");
    let _ = std::fs::remove_dir_all(dir);
}

/// The sample as the editor makes it, its player at `at` or where it starts,
/// and the corridors by name.
fn valley(dir: &std::path::Path, at: Option<[f32; 3]>) -> (App, HashMap<String, String>) {
    use blockloom_core::physics::sample;
    let mut project = sample::build("corridor-valley", "Valley", Mode::ThreeD).unwrap();
    for (path, bytes) in sample::files("corridor-valley") {
        let file = dir.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, bytes).unwrap();
    }
    let mut ids = HashMap::new();
    for actor in &mut project.actors {
        if actor.name == "Player" {
            actor.id = "Player".into();
            if let Some(at) = at {
                actor.components.placement_mut().position = at;
            }
        }
        ids.insert(actor.name.clone(), actor.id.clone());
        if let Some(corridor) = actor.components.corridor_mut() {
            assert_eq!(corridor.settle(dir, Look::Source), Settled::Baked);
        }
    }
    (playing(dir, project), ids)
}

/// Over the bridge, down the hill path, through the pipe above the river and
/// over the railway, back to the station it left.
#[test]
fn the_valley_can_be_walked_all_the_way_round() {
    let dir = temp("valley");
    let (mut app, ids) = valley(&dir, None);
    let id = |name: &str| ids[name].as_str();
    let left = |app: &mut App| {
        app.update();
        let args = ["metres", "Player", id("Station")];
        let args: Vec<_> = args
            .map(|a| blockloom_core::value::Evaluated::Text(a.into()))
            .into();
        let metres = blockloom_core::verbs::read("corridor_route", &args).unwrap();
        metres.as_number().unwrap()
    };
    let long = |app: &App, name: &str| {
        let corridors = app.world().resource::<Corridors>();
        corridors.track(id(name)).unwrap().length()
    };
    walk(&mut app, id("Valley road"), 1.6, 126.0);
    // The short way back is the way it came; the loop is further round.
    assert!((left(&mut app) - 126.0).abs() < 8.0);
    for name in ["Hill path", "River pipe", "Station path"] {
        let to = long(&app, name) - 0.5;
        walk(&mut app, id(name), 0.0, to);
    }
    assert!(left(&mut app) < 8.0, "home again");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_railcar_carries_whoever_stands_on_it() {
    let dir = temp("railcar");
    // On its deck where it starts, at metre 0 of the railway.
    let (mut app, ids) = valley(&dir, Some([0.0, 5.2 + 0.27 + 0.7 + 1.1, 28.0]));
    let car = ids["Railcar"].as_str();
    let on_it = |app: &App| {
        let (car, me) = (at(app, car), at(app, "Player"));
        car.rotation.inverse() * (me.translation - car.translation)
    };
    for _ in 0..60 {
        app.update();
    }
    let (stood, start) = (on_it(&app), at(&app, car).translation);
    assert!(stood.xz().length() < 1.5, "{stood}");
    for _ in 0..900 {
        app.update();
    }
    let gone = at(&app, car).translation.distance(start);
    assert!(gone > 50.0, "{gone}");
    let now = on_it(&app);
    assert!(now.distance(stood) < 0.3, "{stood} then {now}");
    let _ = std::fs::remove_dir_all(dir);
}

/// A walker with a Pathfinder needs nothing told about corridors: their
/// solids are ground, and a bridge is the way over a gap.
#[test]
fn a_pathfinder_takes_a_road_bridge_to_get_across() {
    use blockloom_core::nav::agent::{PathfinderSpec, Progress};
    use blockloom_core::{sense, vm::Effect};
    let dir = temp("pathfinder");
    let slab = |id: &str, x: f32| {
        let mut actor = blank(id);
        actor.components.placement_mut().position = [x, -0.5, 0.0];
        actor.components.set_visual(Visual::Cuboid {
            size: [30.0, 1.0, 30.0],
            color: "#888888".into(),
        });
        actor.components.set_physics(Physics {
            body: BodyKind::Static,
            ..Physics::default()
        });
        actor
    };
    // Two banks 30 m apart, and a road that bows out and up on its way over.
    let road = [
        [-20.0, 0.05, 0.0],
        [-12.0, 0.4, 4.0],
        [0.0, 2.0, 9.0],
        [12.0, 0.4, 4.0],
        [20.0, 0.05, 0.0],
    ];
    let mut walker = blank("walker");
    walker.components.placement_mut().position = [-26.0, 1.0, -8.0];
    walker
        .components
        .insert(ActorComponent::CharacterController {
            controller: controller::CharacterControllerSpec::for_mode(Mode::ThreeD),
        });
    walker.components.insert(ActorComponent::CharacterMotor {
        motor: motor::CharacterMotorSpec {
            owner: motor::MotorOwner::Ai,
            ..motor::CharacterMotorSpec::for_mode(Mode::ThreeD)
        },
    });
    walker.components.insert(ActorComponent::Pathfinder {
        pathfinder: PathfinderSpec::default(),
    });
    let actors = vec![
        slab("west", -30.0),
        slab("east", 30.0),
        corridor(&dir, "road", Preset::Road, &road),
        walker,
    ];
    let mut app = world(&dir, actors, None);
    app.add_systems(
        FixedUpdate,
        (|mut effects: ResMut<PendingEffects>| {
            effects.0.push(Effect::NavigateTo {
                actor: "walker".into(),
                target: [26.0, 0.0, 8.0],
                speed: SPEED,
            });
        })
        .in_set(SimStep::Scripts),
    );
    let state = || sense::read(|s| s.npcs.routes.get("walker").map(|r| r.state));
    let mut highest = 0.0_f32;
    for _ in 0..60 * 60 {
        app.update();
        highest = highest.max(at(&app, "walker").translation.y);
        if state() == Some(Progress::Arrived) {
            break;
        }
    }
    let end = at(&app, "walker").translation;
    assert_eq!(state(), Some(Progress::Arrived), "stopped at {end}");
    assert!(end.x > 24.0 && highest > 2.2, "{end}, {highest} at most");
    let _ = std::fs::remove_dir_all(dir);
}
