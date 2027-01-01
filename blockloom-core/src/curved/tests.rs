//! Scenes on curved ground, asked the way the engine asks.

use super::check::{problems, scene_problems, validate};
use super::ground::Ground;
use super::needle::{Needle, lay};
use super::route::forecast;
use super::{Curve, Geometry, NeedleSpec};
use crate::components::ActorComponent;
use crate::physics::controller::{self, CharacterControllerSpec, MoveMode};
use crate::physics::query::{QueryFilter, QueryRequest, QueryService, QueryShape};
use crate::physics::spec::{ColliderShape, ColliderSpec};
use crate::physics::{PhysicsPlan, PhysicsSettings};
use crate::project::{Actor, Project};
use crate::scene::{Mode, Visual};
use std::f64::consts::{PI, TAU};

fn geometry(curve: Curve, radius: f32, edge: f32) -> Geometry {
    Geometry {
        curve,
        radius,
        edge,
        ..Geometry::default()
    }
}

fn named(name: &str, visual: Visual, at: [f32; 3], turn: f32) -> Actor {
    let mut actor = Actor::new(name, visual);
    actor.id = name.to_lowercase().replace(' ', "-");
    let place = actor.components.placement_mut();
    place.position = at;
    place.rotation = [0.0, turn, 0.0];
    actor
}

fn block(name: &str, size: [f32; 3], at: [f32; 3], turn: f32) -> Actor {
    let color = "#808080".to_string();
    let mut actor = named(name, Visual::Cuboid { color, size }, at, turn);
    actor.components.insert(ActorComponent::Collider {
        collider: ColliderSpec::from_look(),
    });
    actor
}

fn lawn(edge: f32) -> Actor {
    let mut actor = named(
        "Lawn",
        Visual::Plane {
            color: "#508040".into(),
            size: [edge * 2.0; 2],
        },
        [0.0; 3],
        0.0,
    );
    let mut collider = ColliderSpec::new(ColliderShape::Box {
        size: [edge * 2.0, 0.2, edge * 2.0],
    });
    collider.center = [0.0, -0.1, 0.0];
    actor
        .components
        .insert(ActorComponent::Collider { collider });
    actor
}

fn walker(at: [f32; 3]) -> Actor {
    let mut actor = named(
        "Keeper",
        Visual::Cuboid {
            color: "#4C97FF".into(),
            size: [0.6, 1.8, 0.4],
        },
        at,
        0.0,
    );
    actor
        .components
        .insert(ActorComponent::CharacterController {
            controller: CharacterControllerSpec {
                radius: 0.35,
                height: 1.8,
                ..CharacterControllerSpec::default()
            },
        });
    actor
}

fn ground(geometry: Geometry, actors: &[Actor]) -> Ground {
    let settings = PhysicsSettings::default();
    let plan = PhysicsPlan::build(actors, Mode::ThreeD, &settings);
    assert!(plan.is_runnable(), "{:?}", plan.issues);
    controller::reset();
    for planned in &plan.controllers {
        controller::register(&planned.actor, planned.spec.clone());
    }
    Ground::new(&geometry, actors, &plan, &settings.layers)
}

/// Moves the keeper as the engine does, one tick, and what it carries too.
fn tick(ground: &mut Ground, along: [f64; 2], carried: &mut [&mut Needle]) -> f64 {
    let v = [along[0] as f32, -0.05, along[1] as f32];
    let moved = controller::with_service(&*ground, 1, || {
        controller::move_call("keeper", MoveMode::Move, v)
    });
    assert_eq!(moved.error, None);
    let delta = controller::take_pending_of("keeper");
    let (at, yaw) = ground.spot("keeper").unwrap();
    let (mut to, turned) = ground.travel(at, [f64::from(delta[0]), f64::from(delta[2])]);
    to[1] += delta[1];
    ground.put("keeper", to, yaw + turned as f32);
    for needle in carried {
        needle.follow(ground, to, f64::from(delta[0]).hypot(f64::from(delta[2])));
    }
    turned
}

/// Walks straight to a spot, looking where it is anew every step.
fn walk_to(ground: &mut Ground, to: [f32; 3], pace: f64, needle: &mut Needle) -> usize {
    for n in 0..20_000 {
        let (at, _) = ground.spot("keeper").unwrap();
        let (way, far) = ground.way(at, to).unwrap();
        if far < 1e-4 {
            return n;
        }
        let step = pace.min(far) / far;
        tick(ground, [way[0] * step, way[1] * step], &mut [needle]);
    }
    panic!("never got there");
}

fn close(a: f64, b: f64, within: f64) {
    assert!((a - b).abs() <= within, "{a} is not {b} within {within}");
}

fn needle() -> Needle {
    Needle {
        holder: "keeper".into(),
        ..Needle::default()
    }
}

/// The turn of a right-angled hyperbolic or spherical triangle with equal
/// legs, from a textbook and not from the kernel: its other two angles have
/// tan b = tan a = 1 / cosh(leg) (or 1 / cos), and the turn is what they and
/// the right angle miss of a half turn.
fn corner_turn(curve: Curve, leg: f64, radius: f64) -> f64 {
    let share = leg / radius;
    let other = match curve {
        Curve::Hyperbolic => (1.0 / share.cosh()).atan(),
        Curve::Spherical => (1.0 / share.cos()).atan(),
        _ => PI / 4.0,
    };
    PI - (PI / 2.0 + 2.0 * other)
}

#[test]
fn a_round_walk_turns_the_needle_by_what_it_went_round() {
    for curve in [Curve::Flat, Curve::Hyperbolic, Curve::Spherical] {
        let (radius, leg) = (12.0, 8.0);
        for (pace, back) in [(0.07, false), (0.07, true), (0.011, false)] {
            let mut ground = ground(
                geometry(curve, radius, 16.0),
                &[lawn(16.0), walker([0.0, 0.9, 0.0])],
            );
            let mut it = needle();
            let east = [leg as f32, 0.9, 0.0];
            let north = [0.0, 0.9, -leg as f32];
            let stops = if back { [north, east] } else { [east, north] };
            for stop in stops.into_iter().chain([[0.0, 0.9, 0.0]]) {
                walk_to(&mut ground, stop, pace, &mut it);
            }
            // East, then north, is counterclockwise from above. A ball turns
            // what is carried the way the walk goes round, a saddle the other.
            let want = corner_turn(curve, leg, f64::from(radius)) * if back { 1.0 } else { -1.0 };
            close(it.turned, want, 2e-4);
            let (at, yaw) = ground.spot("keeper").unwrap();
            close(f64::from(at[0]).hypot(f64::from(at[2])), 0.0, 2e-4);
            close(f64::from(yaw), want, 2e-3);
        }
    }
}

#[test]
fn turning_on_the_spot_or_walking_back_the_same_way_changes_nothing() {
    let mut ground = ground(
        geometry(Curve::Hyperbolic, 12.0, 20.0),
        &[lawn(20.0), walker([3.0, 0.9, -2.0])],
    );
    let mut it = needle();
    it.position = [3.0, 0.9, -2.0];
    for stop in [
        [9.0, 0.9, 5.0],
        [-4.0, 0.9, 11.0],
        [9.0, 0.9, 5.0],
        [3.0, 0.9, -2.0],
    ] {
        walk_to(&mut ground, stop, 0.07, &mut it);
    }
    close(it.turned, 0.0, 1e-4);
}

#[test]
fn a_forecast_agrees_with_walking_it() {
    for curve in [Curve::Hyperbolic, Curve::Spherical] {
        let stops = [
            [1.0, 2.0],
            [9.0, -3.0],
            [4.0, -12.0],
            [-7.0, -5.0],
            [1.0, 2.0],
        ];
        let told = forecast(&geometry(curve, 12.0, 18.0), &stops, 30.0).unwrap();
        let mut ground = ground(
            geometry(curve, 12.0, 18.0),
            &[lawn(18.0), walker([1.0, 0.9, 2.0])],
        );
        let mut it = needle();
        it.position = [1.0, 0.9, 2.0];
        it.yaw = 30f64.to_radians();
        for stop in &stops[1..] {
            walk_to(
                &mut ground,
                [stop[0] as f32, 0.9, stop[1] as f32],
                0.07,
                &mut it,
            );
        }
        close(it.turned.to_degrees(), told.turned, 0.02);
        close(it.view().bearing, told.bearing, 0.02);
        assert!(told.closed);
        close(
            told.area.unwrap() / 144.0,
            told.turned.abs().to_radians(),
            1e-9,
        );
    }
}

#[test]
fn opposite_spots_have_no_one_way_between_them() {
    let ball = geometry(Curve::Spherical, 8.0, 24.0);
    let why = forecast(&ball, &[[0.0, 4.0 * PI], [0.0, -4.0 * PI]], 0.0).unwrap_err();
    assert!(why.contains("opposite"), "{why}");
    let ground = ground(ball, &[lawn(24.0), walker([0.0, 0.9, 0.0])]);
    let half = 4.0 * std::f32::consts::PI;
    let ray = QueryRequest::Ray {
        from: [0.0, 1.0, half],
        to: [0.0, 1.0, -half],
        all: false,
    };
    let out = ground.run(&ray, &QueryFilter::default(), 8);
    assert!(out.error.unwrap().contains("opposite"));
}

#[test]
fn a_wall_stops_the_body_as_far_off_as_it_is_wide() {
    for curve in [Curve::Flat, Curve::Hyperbolic, Curve::Spherical] {
        let scene = [
            lawn(20.0),
            walker([0.0, 0.9, 0.0]),
            block("Wall", [6.0, 2.0, 0.5], [0.0, 1.0, -5.0], 0.0),
        ];
        let mut ground = ground(geometry(curve, 12.0, 20.0), &scene);
        let mut it = needle();
        for _ in 0..200 {
            tick(&mut ground, [0.0, -0.07], &mut [&mut it]);
        }
        let (at, _) = ground.spot("keeper").unwrap();
        let skin = f64::from(CharacterControllerSpec::default().skin_width);
        close(f64::from(at[2]), -(5.0 - 0.25 - 0.35 - skin), 2e-3);
        // One enormous step finds the same wall.
        ground.put("keeper", [0.0, 0.9, 0.0], 0.0);
        tick(&mut ground, [0.0, -400.0], &mut [&mut it]);
        let (at, _) = ground.spot("keeper").unwrap();
        close(f64::from(at[2]), -(5.0 - 0.25 - 0.35 - skin), 2e-3);
    }
}

#[test]
fn a_gap_lets_through_what_fits_and_nothing_wider() {
    for curve in [Curve::Flat, Curve::Hyperbolic, Curve::Spherical] {
        let row = |gap: f32| {
            let off = gap * 0.5 + 1.0;
            [
                lawn(20.0),
                walker([0.0, 0.9, 0.0]),
                block("Left", [2.0, 2.0, 0.4], [-off, 1.0, -4.0], 0.0),
                block("Right", [2.0, 2.0, 0.4], [off, 1.0, -4.0], 0.0),
            ]
        };
        for (gap, through) in [(0.95, true), (0.68, false)] {
            let mut ground = ground(geometry(curve, 12.0, 20.0), &row(gap));
            let mut it = needle();
            for _ in 0..110 {
                tick(&mut ground, [0.0, -0.06], &mut [&mut it]);
            }
            let (at, _) = ground.spot("keeper").unwrap();
            assert_eq!(at[2] < -5.0, through, "{curve:?} {gap}: {at:?}");
        }
    }
}

#[test]
fn a_ray_says_who_it_hit_how_far_and_which_side() {
    for curve in [Curve::Flat, Curve::Hyperbolic, Curve::Spherical] {
        let scene = [
            lawn(20.0),
            walker([0.0, 0.9, 0.0]),
            block("Near", [1.0, 2.0, 1.0], [6.0, 1.0, 0.0], 0.0),
            block("Far", [1.0, 4.0, 1.0], [12.0, 2.0, 0.0], 0.0),
        ];
        let ground = ground(geometry(curve, 12.0, 20.0), &scene);
        let ray = |from, to, all| QueryRequest::Ray { from, to, all };
        let filter = QueryFilter::as_actor("keeper");
        let out = ground.run(&ray([0.0, 1.0, 0.0], [16.0, 1.0, 0.0], true), &filter, 8);
        let who: Vec<_> = out.hits.iter().map(|h| h.actor.as_str()).collect();
        assert_eq!(who, ["near", "far"]);
        close(f64::from(out.hits[0].distance), 5.5, 1e-4);
        close(f64::from(out.hits[1].distance), 11.5, 1e-4);
        assert!(out.hits[0].normal[0] < -0.999);
        // Over the near one, onto the far one.
        let out = ground.run(&ray([0.0, 1.0, 0.0], [12.0, 3.6, 0.0], false), &filter, 8);
        assert_eq!(out.hits[0].actor, "far");
        // A swept ball stops its own radius short.
        let cast = QueryRequest::Cast {
            shape: QueryShape::Ball { radius: 0.3 },
            from: [0.0, 1.0, 0.0],
            to: [10.0, 1.0, 0.0],
        };
        let out = ground.run(&cast, &filter, 8);
        close(f64::from(out.hits[0].distance), 5.2, 1e-4);
        let lying = QueryRequest::Cast {
            shape: QueryShape::Box {
                half: [0.1; 3],
                rotation: [0.0, 0.0, 0.0, 1.0],
            },
            from: [0.0, 1.0, 0.0],
            to: [10.0, 1.0, 0.0],
        };
        assert!(ground.run(&lying, &filter, 8).error.is_some());
    }
}

#[test]
fn looking_round_a_ball_finds_the_same_post_twice_and_knows_it() {
    let scene = [
        lawn(10.0 * std::f32::consts::PI),
        walker([0.0, 0.9, 0.0]),
        block("Post", [0.5, 3.0, 0.5], [0.0, 1.5, -6.0], 0.0),
    ];
    let mut ball = geometry(Curve::Spherical, 10.0, 31.4);
    ball.sight = 70.0;
    let ground = ground(ball, &scene);
    let filter = QueryFilter::as_actor("keeper");
    let eye = [0.0, 1.0, 0.0];
    let ahead = ground.look(eye, [0.0, 0.0, -1.0], 70.0, &filter);
    let whole = TAU * 10.0;
    let found: Vec<_> = ahead.iter().map(|l| (l.actor.as_str(), l.pass)).collect();
    assert_eq!(found, [("post", 0), ("post", 2)]);
    close(ahead[0].distance, 5.75, 1e-4);
    close(ahead[1].distance, whole + 5.75, 1e-4);
    // The other way it is seen from behind, and it is still the one post.
    let behind = ground.look(eye, [0.0, 0.0, 1.0], 70.0, &filter);
    assert_eq!(behind[0].actor, "post");
    assert_eq!(behind[0].pass, 1);
    close(behind[0].distance, whole - 6.25, 1e-4);
}

#[test]
fn walking_over_the_far_side_of_a_ball_goes_on_smoothly() {
    let scene = [lawn(8.0 * std::f32::consts::PI), walker([0.0, 0.9, 0.0])];
    // All of it but a pinprick at the far pole, which is off the map.
    let ground = &mut ground(geometry(Curve::Spherical, 8.0, 25.0), &scene);
    let mut it = needle();
    let mut gone = 0.0;
    // Past the far pole, 1 m beside it.
    tick(ground, [1.0, 0.0], &mut [&mut it]);
    let mut heading = 0.0f64;
    while gone < TAU * 8.0 {
        let along = [-0.05 * heading.sin(), -0.05 * heading.cos()];
        heading += tick(ground, along, &mut [&mut it]);
        gone += 0.05;
    }
    let (at, _) = ground.spot("keeper").unwrap();
    close(f64::from(at[0]), 1.0, 0.05);
    close(f64::from(at[2]), 0.0, 0.05);
}

#[test]
fn a_beam_lies_where_it_has_ground_and_says_why_not_elsewhere() {
    let beam = || {
        let mut beam = block("Beam", [0.5, 0.25, 8.0], [0.0, 1.5, 0.0], 0.0);
        beam.components.insert(ActorComponent::Needle {
            needle: NeedleSpec::default(),
        });
        beam
    };
    for curve in [Curve::Flat, Curve::Hyperbolic, Curve::Spherical] {
        let scene = [
            lawn(20.0),
            walker([0.0, 2.1, 0.0]),
            beam(),
            block("Mound", [3.0, 1.2, 3.0], [0.0, 0.6, 0.0], 0.0),
            block("Dock", [3.0, 1.2, 3.0], [0.0, 0.6, -5.0], 0.0),
            block("Pillar", [1.0, 4.0, 1.0], [3.6, 2.0, 0.0], 0.0),
        ];
        let mut ground = ground(geometry(curve, 12.0, 20.0), &scene);
        let name = |id: &str| id.to_string();
        ground.carry("beam", Some("keeper"));
        ground.put("beam", [0.0, 3.4, 0.0], 0.0);
        let (y, top) = lay(&ground, "beam", name).unwrap();
        close(f64::from(y), 1.325, 1e-4);
        close(f64::from(top), 1.45, 1e-4);
        // Into the pillar.
        ground.put("beam", [0.0, 3.4, 0.0], std::f32::consts::FRAC_PI_2);
        let why = lay(&ground, "beam", name).unwrap_err();
        assert!(why.contains("pillar"), "{why}");
        // Its middle off the mound.
        ground.put("beam", [0.0, 3.4, 2.0], 0.0);
        let why = lay(&ground, "beam", name).unwrap_err();
        assert!(why.contains("tip"), "{why}");
        // Laid down, it carries whoever crosses the gap.
        ground.put("beam", [0.0, y, 0.0], 0.0);
        ground.carry("beam", None);
        ground.put("keeper", [0.0, top + 0.9, 0.0], 0.0);
        let mut it = needle();
        for _ in 0..80 {
            tick(&mut ground, [0.0, -0.05], &mut [&mut it]);
        }
        let (at, _) = ground.spot("keeper").unwrap();
        assert!(at[1] > 2.0 && at[2] < -3.5, "{curve:?} {at:?}");
    }
}

#[test]
fn what_is_carried_is_in_nobodys_way_but_can_be_seen() {
    let mut beam = block("Beam", [0.5, 2.0, 4.0], [0.0, 1.0, -3.0], 90.0);
    beam.components.insert(ActorComponent::Needle {
        needle: NeedleSpec::default(),
    });
    let mut ground = ground(
        geometry(Curve::Hyperbolic, 12.0, 20.0),
        &[lawn(20.0), walker([0.0, 0.9, 0.0]), beam],
    );
    let ray = QueryRequest::Ray {
        from: [0.0, 1.0, 0.0],
        to: [0.0, 1.0, -6.0],
        all: false,
    };
    let mut it = needle();
    ground.carry("beam", Some("someone"));
    for _ in 0..100 {
        tick(&mut ground, [0.0, -0.05], &mut [&mut it]);
    }
    assert!(ground.spot("keeper").unwrap().0[2] < -4.0);
    let seen = ground.run(&ray, &QueryFilter::as_actor("keeper"), 1);
    assert_eq!(seen.hits[0].actor, "beam");
}

fn project(geometry: Geometry, actors: Vec<Actor>) -> Project {
    let mut project = Project::starter("Curved", Mode::ThreeD);
    let scene = &mut project.scenes[0];
    scene.actors.clone_from(&actors);
    scene.world.geometry = geometry;
    project.actors = actors;
    project.world.geometry = geometry;
    project
}

#[test]
fn what_measures_flat_is_turned_down_by_name() {
    let good = || {
        vec![
            lawn(20.0),
            walker([0.0, 0.9, 0.0]),
            block("Wall", [6.0, 2.0, 0.5], [0.0, 1.0, -5.0], 0.0),
        ]
    };
    let bent = geometry(Curve::Hyperbolic, 12.0, 20.0);
    let fine = project(bent, good());
    let bad: Vec<_> = problems(&fine).into_iter().filter(|p| !p.warning).collect();
    assert_eq!(bad, []);
    validate(&fine, true).unwrap();
    assert!(validate(&fine, false).unwrap_err().contains("desktop"));
    for (kind, word) in [
        ("Light", "Light"),
        ("Brain", "Brain"),
        ("Water", "Water"),
        ("Machine", "Machine"),
        ("Emitter", "Emitter"),
        ("Rigidbody", "Rigidbody"),
        ("Grabbable", "Grabbable"),
        ("Terrain", "Terrain"),
    ] {
        let mut actors = good();
        let part = crate::registry::default_component(kind, Mode::ThreeD).unwrap();
        actors[2].components.insert(part);
        let why = validate(&project(bent, actors), true).unwrap_err();
        assert!(why.contains(word) && why.contains(": "), "{kind}: {why}");
    }
    let mut tilted = good();
    tilted[2].components.placement_mut().rotation = [20.0, 0.0, 0.0];
    assert!(
        validate(&project(bent, tilted), true)
            .unwrap_err()
            .contains("upright")
    );
    let mut outside = good();
    outside[2].components.placement_mut().position = [30.0, 1.0, 0.0];
    assert!(
        validate(&project(bent, outside), true)
            .unwrap_err()
            .contains("edge")
    );
    let ball = geometry(Curve::Spherical, 4.0, 20.0);
    assert!(
        validate(&project(ball, good()), true)
            .unwrap_err()
            .contains("Edge")
    );
    // The same scenes are the ordinary engine's business with it off.
    let off = project(Geometry::default(), good());
    assert_eq!(scene_problems(&off, &off.scenes[0]), []);
}

#[test]
fn an_ordinary_scene_is_saved_without_a_word_of_this() {
    let plain = Project::starter("Plain", Mode::ThreeD);
    let text = serde_json::to_string(&plain).unwrap();
    assert!(!text.contains("\"geometry\"") && !text.contains("\"curve\""));
    let bent = project(geometry(Curve::Spherical, 12.0, 20.0), vec![]);
    let back: Project = serde_json::from_str(&serde_json::to_string(&bent).unwrap()).unwrap();
    assert_eq!(back.scenes[0].world.geometry, bent.scenes[0].world.geometry);
}

#[test]
fn a_pack_with_curved_ground_says_so() {
    use crate::pack::GamePack;
    let plain = GamePack::new(Project::starter("Plain", Mode::ThreeD));
    assert!(plain.pack < crate::pack::PACK_VERSION);
    let bent = GamePack::new(project(
        geometry(Curve::Spherical, 12.0, 20.0),
        vec![lawn(20.0), walker([0.0, 0.9, 0.0])],
    ));
    assert_eq!(bent.pack, crate::pack::PACK_VERSION);
    let dir = std::env::temp_dir().join(format!("blockloom-curved-pack-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("game.pack");
    bent.write(&path).unwrap();
    assert_eq!(GamePack::read(&path).unwrap().pack, bent.pack);
    let mut wrong = bent;
    wrong.pack = plain.pack;
    assert!(wrong.write(&path).unwrap_err().contains("Geometry"));
    std::fs::remove_dir_all(&dir).unwrap();
}
