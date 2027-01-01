//! Planets with real bodies on them: what is walked, jumped from, dug and
//! rested on is the same ground all the way round, whichever way is up
//! there.

use super::*;
use crate::engine::PhysicsPose;
use crate::planet::{News, Planets, Told, solid::Solid};
use crate::queries::d3::World3;
use bevy::ecs::system::RunSystemOnce;
use bevy::math::{DQuat, DVec3};
use bevy_rapier3d::prelude as rp;
use blockloom_core::components::ActorComponent;
use blockloom_core::input::ActionSense;
use blockloom_core::physics::motor;
use blockloom_core::physics::query::{QueryFilter, QueryRequest, QueryService};
use blockloom_core::physics::{BodyType, ColliderSpec, RigidbodySpec};
use blockloom_core::planet::kernel::doc::{Act, Dig, Feature, Kind, Site};
use blockloom_core::planet::kernel::gravity::Fall;
use blockloom_core::planet::kernel::motion::{Answer, Epoch, Motion, Mover, Sample};
use blockloom_core::planet::kernel::place::Place;
use blockloom_core::planet::kernel::sphere::from_lat_lon;
use blockloom_core::planet::{Edit, Planet, PlanetSpec, Stands, actor_for};
use blockloom_core::sense::{self, Sensors};
use blockloom_core::vm::Effect;

const R: f64 = 240.0;

/// A small round world with hills and no water.
fn little(body: &str) -> Planet {
    let mut planet = Planet {
        body: body.into(),
        name: body.into(),
        radius: R,
        cell: 1.0,
        sea: None,
        clouds: None,
        air: None,
        ..Planet::default()
    };
    planet.land = blockloom_core::planet::kernel::doc::Land {
        low: 0.5,
        continent_size: 400.0,
        continent_height: 6.0,
        basin_depth: 6.0,
        cliffs: 0.0,
        cliff_height: 0.0,
        mountains: 0.0,
        mountain_height: 0.0,
        hill_size: 60.0,
        hill_height: 3.0,
        rough_size: 9.0,
        rough_height: 0.15,
        ..Default::default()
    };
    planet.gravity.reach = 200.0;
    planet.gravity.edge = 50.0;
    planet
}

/// Level ground round a place, so a test stands on what it thinks it does.
fn level(planet: &mut Planet, at: [f64; 2], size: f64) {
    planet.features.push(Feature {
        id: format!("f{}", planet.features.len()),
        name: "Pad".into(),
        kind: Kind::Plain,
        at,
        size,
        height: 2.0,
        ..Feature::default()
    });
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
    actor
}

/// The first person player of the sample, standing on the ground at a
/// latitude and longitude, on `planet` round the middle of the scene.
fn stood(planet: &Planet, at: [f64; 2], others: Vec<Actor>) -> App {
    let mut project =
        blockloom_core::physics::sample::build("first-person", "Round", Mode::ThreeD).unwrap();
    project.actors.retain(|a| a.name == "Player");
    let ground = blockloom_core::planet::kernel::Ground::new(std::sync::Arc::new(planet.clone()));
    let up = from_lat_lon(at);
    let foot = up * (R + ground.height(up) + 1.2);
    let turn = Quat::from_rotation_arc(Vec3::Y, up.as_vec3());
    let player = &mut project.actors[0];
    if let Some(ActorComponent::CharacterMotor { motor }) =
        player.components.get_mut("CharacterMotor")
    {
        motor.walk_speed = 9.0;
        motor.slide_on_steep = true;
    }
    player.id = "Player".into();
    player.graph = Default::default();
    let place = player.components.placement_mut();
    place.position = foot.as_vec3().to_array();
    place.rotation = euler(turn);
    project.planets.push(planet.clone());
    let mut world = actor_for(planet);
    world.id = planet.body.clone();
    world.components.placement_mut().position = [0.0; 3];
    project.add_actor(world);
    let library = project.physics.materials.clone();
    for actor in others {
        let id = actor.id.clone();
        project.add_actor(actor);
        let scene = project.active_scene_mut();
        let spec = RigidbodySpec {
            // What falls is a ball here, and a floor goes where it's put.
            body_type: if id == "floor" {
                BodyType::Kinematic
            } else {
                BodyType::Dynamic
            },
            ..RigidbodySpec::default()
        };
        scene.set_rigidbody(&id, spec, &library).unwrap();
        scene
            .add_collider(&id, ColliderSpec::from_look(), &library)
            .unwrap();
    }
    run(project)
}

fn euler(turn: Quat) -> [f32; 3] {
    let (x, y, z) = turn.to_euler(EulerRot::XYZ);
    [x, y, z].map(f32::to_degrees)
}

fn run(project: Project) -> App {
    run_with(project, |_| {})
}

fn run_with(project: Project, set: impl FnOnce(&mut Engine)) -> App {
    assert_eq!(blockloom_core::planet::troubles(&project), [""; 0]);
    blockloom_core::value::register_blockloom_operators();
    let (_sender, incoming) = std::sync::mpsc::channel();
    let mut engine = Engine::new(incoming, Mode::ThreeD);
    engine.vm.load(&project);
    engine.project = project;
    set(&mut engine);
    let mut app = headless(engine, Mode::ThreeD, true);
    app.update();
    app.update();
    app
}

fn at(app: &App, actor: &str) -> Transform {
    let entity = app.world().non_send::<Engine>().entities[actor];
    app.world().get::<PhysicsPose>(entity).unwrap().0
}

/// Metres from an actor's middle down to the ground as grown.
fn over(app: &App, actor: &str) -> f64 {
    let planets = app.world().resource::<Planets>();
    let (live, over) = planets.nearest(at(app, actor).translation).unwrap();
    assert_eq!(live.stands, Stands::Here);
    over
}

fn up_at(p: Vec3) -> Vec3 {
    p.normalize()
}

fn grounded(actor: &str) -> bool {
    motor::state_of(actor).unwrap().grounded
}

/// Lets what just came settle down.
fn settle(app: &mut App, ticks: usize) {
    for _ in 0..ticks {
        app.update();
    }
}

#[test]
fn a_player_walks_half_round_over_every_seam_on_the_way() {
    let planet = little("seams");
    let mut app = stood(&planet, [62.0, 20.0], Vec::new());
    settle(&mut app, 90);
    assert!(grounded("Player"), "{}", over(&app, "Player"));
    let middle = over(&app, "Player");
    let speed = 9.0;
    // Over the pole and down the other side, across two faces' edges.
    let axis = {
        let here = up_at(at(&app, "Player").translation);
        here.cross((Vec3::Y - here * here.y).normalize())
            .normalize()
    };
    let (mut low, mut high, mut off) = (f64::MAX, f64::MIN, 0);
    let mut gone = 0.0;
    let mut last = at(&app, "Player").translation;
    let ticks = (R * std::f64::consts::PI / f64::from(speed) * 60.0) as usize;
    for tick in 0..ticks {
        let up = up_at(last);
        assert!(motor::walk("Player", (axis.cross(up) * speed).to_array()));
        app.update();
        let pose = at(&app, "Player");
        gone += pose.translation.distance(last);
        last = pose.translation;
        // Upright for where it is, whatever upright was where it started.
        let lean = (pose.rotation * Vec3::Y).angle_between(up_at(last));
        assert!(lean < 0.03, "leans {lean} at {tick}");
        let h = over(&app, "Player");
        (low, high) = (low.min(h), high.max(h));
        off += usize::from(!grounded("Player"));
    }
    // Nowhere through the ground, and nowhere held up off it.
    assert!(
        low > middle - 0.25 && high < middle + 1.5,
        "{low} {high} of {middle}"
    );
    assert!(off < ticks / 12, "in the air {off} of {ticks}");
    assert!(f64::from(gone) > R * 2.6, "only {gone} metres");
    let solid = app.world().resource::<Solid>();
    assert!(solid.stats.laid < 400, "{:?}", solid.stats);
    assert!(solid.stats.early > 0);
}

#[test]
fn a_jump_near_either_pole_lands_where_it_should() {
    for lat in [90.0, 89.6, -89.9, -90.0] {
        let mut planet = little("pole");
        level(&mut planet, [lat, 0.0], 30.0);
        let mut app = stood(&planet, [lat, 0.0], Vec::new());
        settle(&mut app, 60);
        assert!(grounded("Player"));
        let from = at(&app, "Player");
        let mut top = 0.0f32;
        for tick in 0..180 {
            jump(tick < 25);
            app.update();
            let up = up_at(from.translation);
            top = top.max((at(&app, "Player").translation - from.translation).dot(up));
            if tick > 20 && grounded("Player") {
                break;
            }
        }
        let to = at(&app, "Player");
        assert!(top > 0.5, "jumped {top} at {lat}");
        assert!(to.translation.distance(from.translation) < 0.05, "{lat}");
        // And looks the way it did.
        assert!(to.rotation.angle_between(from.rotation) < 0.02, "{lat}");
    }
}

#[test]
fn a_slope_is_stood_on_or_slid_down_by_how_steep_it_is_there() {
    let mut planet = little("slope");
    for (k, (lon, height)) in [(100.0, 15.0), (-100.0, 62.0)].into_iter().enumerate() {
        planet.features.push(Feature {
            id: format!("f{k}"),
            name: "Hill".into(),
            kind: Kind::Peak,
            at: [-20.0, lon],
            size: 34.0,
            height,
            ..Feature::default()
        });
    }
    let ground = blockloom_core::planet::kernel::Ground::new(std::sync::Arc::new(planet.clone()));
    let lean = |at: [f64; 2]| {
        let up = from_lat_lon(at);
        let spot = up * (R + ground.height(up));
        ground.normal_at(spot).angle_between(up).to_degrees()
    };
    // Up the side of each hill, where up in the scene is along no axis.
    let find = |lon: f64, low: f64, high: f64| {
        let side: Vec<[f64; 2]> = (0..160)
            .map(|k| [-20.0, lon + f64::from(k) * 0.05])
            .collect();
        let even = |w: &[[f64; 2]]| w.iter().all(|at| (low..high).contains(&lean(*at)));
        side.windows(7).find(|w| even(w)).map(|w| w[3])
    };
    let gentle = find(100.0, 15.0, 36.0).expect("a gentle part");
    let steep = find(-100.0, 54.0, 89.0).expect("a steep part");

    let mut app = stood(&planet, gentle, Vec::new());
    settle(&mut app, 60);
    assert!(grounded("Player"));
    let was = at(&app, "Player").translation;
    settle(&mut app, 120);
    let now = at(&app, "Player").translation;
    assert!(
        now.distance(was) < 0.02,
        "slid {} on {}",
        now.distance(was),
        lean(gentle)
    );
    // Up it goes at a walk.
    let top = from_lat_lon([-20.0, 100.0]).as_vec3();
    for _ in 0..60 {
        let up = up_at(at(&app, "Player").translation);
        let way = (top - up * top.dot(up)).normalize() * 2.0;
        assert!(motor::walk("Player", way.to_array()));
        app.update();
    }
    let higher = at(&app, "Player").translation.length() - now.length();
    assert!(higher > 0.3, "only {higher} up");

    let mut app = stood(&planet, steep, Vec::new());
    settle(&mut app, 20);
    let was = at(&app, "Player").translation.length();
    settle(&mut app, 120);
    let fell = was - at(&app, "Player").translation.length();
    assert!(fell > 0.5, "stood on {} degrees, {fell}", lean(steep));
}

/// Holds the player's jump button down, or lets go of it.
fn jump(held: bool) {
    let mut sensors = Sensors::default();
    if held {
        let press = ActionSense {
            held,
            value: 1.0,
            ..Default::default()
        };
        sensors.actions.insert("Jump".into(), press);
    }
    sense::publish(sensors);
}

fn ball(id: &str, at: Vec3) -> Actor {
    let mut actor = blank(id);
    actor.components.placement_mut().position = at.to_array();
    actor
}

fn speed(app: &App, actor: &str) -> Vec3 {
    let entity = app.world().non_send::<Engine>().entities[actor];
    app.world().get::<rp::Velocity>(entity).unwrap().linear
}

#[test]
fn loose_things_fall_to_the_ground_on_every_side_and_once() {
    let mut planet = little("fall");
    let sides = [[0.0, 0.0], [0.0, 120.0], [-90.0, 0.0], [35.3, 45.0]];
    for side in sides {
        level(&mut planet, side, 20.0);
    }
    let balls = (sides.iter().enumerate())
        .map(|(k, side)| {
            ball(
                &format!("b{k}"),
                (from_lat_lon(*side) * (R + 12.0)).as_vec3(),
            )
        })
        .collect();
    let mut app = stood(&planet, [60.0, 200.0], balls);
    let before: Vec<Vec3> = (0..4).map(|k| speed(&app, &format!("b{k}"))).collect();
    let n = 30;
    settle(&mut app, n);
    for (k, side) in sides.iter().enumerate() {
        let gained = speed(&app, &format!("b{k}")) - before[k];
        let down = -from_lat_lon(*side).as_vec3();
        let want = 9.81 * n as f32 / 60.0;
        // One weight, not two, and straight down.
        assert!(
            (gained.dot(down) / want - 1.0).abs() < 0.02,
            "{side:?} {gained}"
        );
        assert!(gained.reject_from(down).length() < 0.01);
    }
    settle(&mut app, 400);
    for (k, side) in sides.iter().enumerate() {
        let name = format!("b{k}");
        assert!(
            (over(&app, &name) - 0.5).abs() < 0.06,
            "{side:?} {}",
            over(&app, &name)
        );
        assert!(speed(&app, &name).length() < 0.05);
    }
}

#[test]
fn no_pull_is_not_the_same_as_nobody_knowing() {
    // Far up there is none: a thing goes on as it went.
    let planet = little("free");
    let far = Vec3::X * (R as f32 + 400.0);
    let mut app = stood(&planet, [50.0, 0.0], vec![ball("free", far)]);
    let entity = app.world().non_send::<Engine>().entities["free"];
    app.world_mut()
        .get_mut::<rp::Velocity>(entity)
        .unwrap()
        .linear = Vec3::Z * 3.0;
    settle(&mut app, 60);
    assert!((speed(&app, "free") - Vec3::Z * 3.0).length() < 1e-3);
    let gone = at(&app, "free").translation - far;
    assert!((gone.z - 3.0).abs() < 0.1, "{gone}");

    // A planet that should be going round something that isn't there has no
    // place, and nobody knows which way is down.
    let mut lost = little("lost");
    lost.motion = Motion {
        year: 900.0,
        distance: f64::NAN,
        ..Motion::default()
    };
    let mut app = stood_anyway(&lost, vec![ball("held", Vec3::X * (R as f32 + 9.0))]);
    let (body, player) = (at(&app, "held"), at(&app, "Player"));
    let going = speed(&app, "held");
    settle(&mut app, 60);
    assert_eq!(at(&app, "held").translation, body.translation);
    assert_eq!(at(&app, "Player").translation, player.translation);
    // It goes on as it went once somebody knows.
    assert_eq!(speed(&app, "held"), going);
}

/// The same with a planet that checks would refuse, as a broken answer from
/// outside would leave it.
fn stood_anyway(planet: &Planet, others: Vec<Actor>) -> App {
    let whole = Planet {
        motion: Motion::default(),
        ..planet.clone()
    };
    let mut app = stood(&whole, [50.0, 0.0], others);
    app.world_mut().resource_mut::<Planets>().lose(&planet.body);
    app
}

#[test]
fn what_is_dug_is_gone_underfoot_and_comes_back_when_filled() {
    let mut planet = little("dig");
    level(&mut planet, [10.0, 10.0], 40.0);
    planet.sites.push(Site {
        id: "s1".into(),
        at: [10.0, 10.0],
        cells: 24,
        down: 12.0,
        up: 8.0,
        ..Site::default()
    });
    let mut app = stood(&planet, [10.0, 10.0], Vec::new());
    settle(&mut app, 60);
    let was = over(&app, "Player");
    let hole = |id: u64, fill: bool| Edit::Dig {
        site: "s1".into(),
        dig: Dig {
            id,
            fill,
            from: [0.0, 1.0, 0.0],
            to: [0.0, -5.0, 0.0],
            size: 3.0,
        },
    };
    let mut planets = app.world_mut().resource_mut::<Planets>();
    let news = News {
        body: "dig".into(),
        from: 0,
        edits: vec![hole(1, false)],
    };
    planets.take(&news).unwrap();
    // The same news again changes nothing.
    let revision = planets.revision;
    planets.take(&news).unwrap();
    assert_eq!(planets.revision, revision);
    // News with a gap before it is no news.
    let early = News {
        from: 5,
        ..news.clone()
    };
    assert!(planets.take(&early).is_err());
    settle(&mut app, 150);
    let fell = was - over(&app, "Player");
    assert!((6.5..8.5).contains(&fell), "fell {fell}");
    assert!(grounded("Player"));
    // A wall of the pit is a wall.
    let here = at(&app, "Player").translation;
    let side = up_at(here).any_orthonormal_vector();
    let filter = QueryFilter {
        exclude_actors: vec!["Player".into()],
        ..default()
    };
    let ray = QueryRequest::Ray {
        from: here.to_array(),
        to: (here + side * 9.0).to_array(),
        all: false,
    };
    let hits = app
        .world_mut()
        .run_system_once(move |world: World3| world.service().run(&ray, &filter, 1))
        .unwrap()
        .hits;
    assert!(
        (1.0..4.0).contains(&hits[0].distance),
        "{}",
        hits[0].distance
    );
}

#[test]
fn a_brush_moves_the_ground_under_a_body() {
    let mut planet = little("brush");
    level(&mut planet, [0.0, 0.0], 40.0);
    let start = (from_lat_lon([0.0, 0.0]) * (R + 4.0)).as_vec3();
    let mut app = stood(&planet, [0.0, 30.0], vec![ball("rock", start)]);
    settle(&mut app, 200);
    let low = at(&app, "rock").translation.length();
    let up = from_lat_lon([0.0, 0.0]).to_array();
    let edits = vec![Edit::Stroke(blockloom_core::planet::kernel::doc::Stroke {
        id: 1,
        act: Act::Raise,
        size: 12.0,
        amount: -3.0,
        along: vec![up],
    })];
    let news = News {
        body: "brush".into(),
        from: 0,
        edits,
    };
    app.world_mut()
        .resource_mut::<Planets>()
        .take(&news)
        .unwrap();
    settle(&mut app, 240);
    let now = at(&app, "rock").translation.length();
    assert!((2.5..3.3).contains(&(low - now)), "{low} {now}");
}

#[test]
fn a_moving_floor_carries_a_player_on_the_side_of_a_planet() {
    let mut planet = little("lift");
    level(&mut planet, [0.0, 90.0], 40.0);
    let up = from_lat_lon([0.0, 90.0]).as_vec3();
    let mut floor = blank("floor");
    floor.components.set_visual(Visual::Cuboid {
        size: [0.5, 6.0, 6.0],
        color: "#808080".into(),
    });
    let high = up * (R as f32 + 6.0);
    floor.components.placement_mut().position = high.to_array();
    let mut app = stood(&planet, [0.0, 90.0], vec![floor]);
    // Up is +X here, so the floor lies across it.
    assert!(up.x > 0.999);
    let entity = app.world().non_send::<Engine>().entities["Player"];
    let on = high + up * 1.6;
    app.world_mut()
        .get_mut::<Transform>(entity)
        .unwrap()
        .translation = on;
    app.world_mut()
        .get_mut::<PhysicsPose>(entity)
        .unwrap()
        .0
        .translation = on;
    settle(&mut app, 60);
    assert!(grounded("Player"));
    let start = at(&app, "Player").translation;
    let floor = app.world().non_send::<Engine>().entities["floor"];
    for _ in 0..120 {
        let step = Vec3::new(0.0, 0.0, 2.0 / 60.0);
        app.world_mut()
            .get_mut::<Transform>(floor)
            .unwrap()
            .translation += step;
        app.world_mut()
            .get_mut::<PhysicsPose>(floor)
            .unwrap()
            .0
            .translation += step;
        app.update();
    }
    let gone = at(&app, "Player").translation - start;
    assert!((gone.z - 4.0).abs() < 0.3, "carried {gone}");
    assert!(grounded("Player"));
}

#[test]
fn a_sky_body_is_seen_and_neither_pulls_nor_stands() {
    let home = little("home");
    let mut moon = little("moon");
    moon.motion = Motion {
        day: 400.0,
        year: 800.0,
        distance: 5.0e6,
        ..Motion::default()
    };
    let mut app = {
        let mut project = {
            let app = stood(&home, [0.0, 0.0], Vec::new());
            app.world().non_send::<Engine>().project.clone()
        };
        project.planets.push(moon.clone());
        let mut seen = actor_for(&moon);
        seen.id = "moon".into();
        seen.components.insert(ActorComponent::Planet {
            planet: PlanetSpec {
                body: "moon".into(),
                stands: Stands::Sky,
                ..PlanetSpec::default()
            },
        });
        project.add_actor(seen);
        run(project)
    };
    let first = app.world().resource::<Planets>().seen("moon").unwrap();
    settle(&mut app, 60);
    let planets = app.world().resource::<Planets>();
    let then = planets.seen("moon").unwrap();
    assert!(first.at.distance(then.at) > 1.0);
    let down = planets.fall(Vec3::X * (R as f32 + 2.0)).unwrap();
    let Fall::Pulled(g) = down else {
        panic!("{down:?}");
    };
    assert!((g - DVec3::NEG_X * 9.81).length() < 1e-6);
}

/// A made up mover for the boundary to whatever works out real orbits: a
/// body that swings and turns as prescribed, and only for so long.
struct Swing {
    generation: u64,
    bodies: Vec<String>,
    until: i64,
}

impl Mover for Swing {
    fn generation(&self) -> u64 {
        self.generation
    }

    fn bodies(&self) -> Vec<String> {
        self.bodies.clone()
    }

    fn sample(&self, body: &str, epoch: Epoch) -> Answer {
        if epoch.step > self.until {
            return Answer::OutOfRange {
                from: Epoch::new(0, epoch.rate),
                to: Epoch::new(self.until, epoch.rate),
            };
        }
        let Some(k) = self.bodies.iter().position(|b| b == body) else {
            return Answer::Unknown("nobody has seen it".into());
        };
        let t = epoch.seconds();
        let (wide, pace) = (4.0e7 * (k + 1) as f64, 0.01);
        let (sin, cos) = (t * pace).sin_cos();
        let at = DVec3::new(3.0e9 * k as f64 + wide * sin, 0.0, 1.0e9 + wide * cos);
        Answer::Known(Box::new(Sample {
            body: body.into(),
            epoch,
            generation: self.generation,
            at: Place::from_metres(at).unwrap(),
            turn: DQuat::from_rotation_y(t * 0.02),
            velocity: DVec3::new(wide * pace * cos, 0.0, -wide * pace * sin),
            spin: DVec3::Y * 0.02,
        }))
    }
}

fn two_bodies() -> Project {
    let home = little("home");
    let moon = little("moon");
    let app = stood(&home, [0.0, 0.0], Vec::new());
    let mut project = app.world().non_send::<Engine>().project.clone();
    project.planets.push(moon.clone());
    let mut seen = actor_for(&moon);
    seen.id = "moon".into();
    seen.components.insert(ActorComponent::Planet {
        planet: PlanetSpec {
            body: "moon".into(),
            stands: Stands::Sky,
            ..PlanetSpec::default()
        },
    });
    project.add_actor(seen);
    project
}

#[test]
fn two_observers_have_the_one_sky_that_was_accepted() {
    let project = two_bodies();
    let (mut host, mut guest) = (run(project.clone()), run(project));
    let guide = Swing {
        generation: 7,
        bodies: vec!["home".into(), "moon".into()],
        until: 1_000_000,
    };
    host.world_mut()
        .resource_mut::<Planets>()
        .guided_by(Some(std::sync::Arc::new(guide)));
    let mut ticks = Vec::new();
    let mut before = None;
    for _ in 0..40 {
        settle(&mut host, 1);
        let told = host.world_mut().resource_mut::<Planets>().tell().unwrap();
        // As it goes over the wire.
        ticks.push(serde_json::to_string(&told).unwrap());
    }
    for text in &ticks {
        let told: Told = serde_json::from_str(text).unwrap();
        guest.world_mut().resource_mut::<Planets>().follow(told);
    }
    let see = |app: &App| {
        let planets = app.world().resource::<Planets>();
        let frame = planets.seen("moon").unwrap();
        (planets.sky.epoch(), frame, planets.star())
    };
    let now = see(&host);
    assert_eq!(now, see(&guest), "bit for bit");
    // Its own clock never moves what it was sent.
    settle(&mut guest, 5);
    assert_eq!(now, see(&guest));
    // One that took the long way round is left out.
    let late: Told = serde_json::from_str(&ticks[3]).unwrap();
    guest.world_mut().resource_mut::<Planets>().follow(late);
    assert_eq!(now, see(&guest));
    for _ in 0..3 {
        settle(&mut host, 1);
        let moved = see(&host);
        assert_ne!(Some(moved.1), before);
        before = Some(moved.1);
    }
}

#[test]
fn a_sky_nobody_knows_holds_everyone_and_never_throws_them() {
    let project = two_bodies();
    let (mut host, mut guest) = (run(project.clone()), run(project));
    settle(&mut host, 90);
    let tick = host.world().non_send::<Engine>().contact_ticks as i64;
    let guide = Swing {
        generation: 1,
        bodies: vec!["home".into(), "moon".into()],
        until: tick + 10,
    };
    host.world_mut()
        .resource_mut::<Planets>()
        .guided_by(Some(std::sync::Arc::new(guide)));
    settle(&mut host, 5);
    let told = host.world_mut().resource_mut::<Planets>().tell().unwrap();
    guest.world_mut().resource_mut::<Planets>().follow(*told);
    let stood = at(&host, "Player").translation;
    settle(&mut host, 20);
    let told = host.world_mut().resource_mut::<Planets>().tell().unwrap();
    assert!(matches!(told.sky, Some(Err(_))));
    guest.world_mut().resource_mut::<Planets>().follow(*told);
    let spot = Vec3::X * (R as f32 + 3.0);
    for app in [&host, &guest] {
        let planets = app.world().resource::<Planets>();
        assert!(!planets.sky.trouble().is_empty());
        assert!(planets.sky.body("moon").is_none());
        assert_eq!(planets.fall(spot), Some(Fall::Unknown));
    }
    // Whoever stood there still does: not falling, and not weightless.
    assert!(at(&host, "Player").translation.distance(stood) < 0.02);
    // The authors' own sky is there again the moment the guide goes.
    host.world_mut().resource_mut::<Planets>().guided_by(None);
    settle(&mut host, 2);
    let planets = host.world().resource::<Planets>();
    assert!(planets.sky.trouble().is_empty());
}

#[test]
fn a_long_shot_ends_on_ground_that_nobody_stands_near() {
    let mut planet = little("home");
    level(&mut planet, [0.0, 0.0], 20.0);
    level(&mut planet, [0.0, 170.0], 20.0);
    let app = &mut stood(&planet, [0.0, 0.0], Vec::new());
    settle(app, 30);
    let far = from_lat_lon([0.0, 170.0]);
    let ask = |from: DVec3, to: DVec3, all| {
        let request = QueryRequest::Ray {
            from: from.as_vec3().to_array(),
            to: to.as_vec3().to_array(),
            all,
        };
        move |world: World3| world.service().run(&request, &QueryFilter::default(), 8)
    };
    // From high over the other side, where no ground is laid.
    for all in [false, true] {
        let shot = ask(far * (R + 150.0), far * (R - 20.0), all);
        let out = app.world_mut().run_system_once(shot).unwrap();
        assert_eq!(out.hits.len(), 1, "{out:?}");
        let hit = &out.hits[0];
        assert_eq!(hit.actor, "home");
        assert!((hit.distance - 148.0).abs() < 0.3, "{hit:?}");
        assert!(Vec3::from(hit.normal).dot(far.as_vec3()) > 0.99);
    }
    // Underfoot the piece that is stood on answers, and only once.
    let here = from_lat_lon([0.0, 0.3]);
    let shot = ask(here * (R + 30.0), here * (R - 5.0), true);
    let out = app.world_mut().run_system_once(shot).unwrap();
    let ground: Vec<_> = out.hits.iter().filter(|h| h.actor == "home").collect();
    assert_eq!(ground.len(), 1, "{out:?}");
    assert!(!ground[0].collider.to_string().ends_with("#far"));
}

#[test]
fn letting_go_stops_a_pushed_body_along_the_ground_and_not_its_fall() {
    let planet = little("home");
    let up = Vec3::X;
    let app = &mut stood(
        &planet,
        [60.0, 0.0],
        vec![ball("crate", up * (R as f32 + 40.0))],
    );
    let id = "crate".to_string();
    for _ in 0..20 {
        app.world_mut()
            .resource_mut::<PendingEffects>()
            .0
            .push(Effect::Move {
                actor: id.clone(),
                steps: 0.1,
            });
        settle(app, 1);
    }
    let going = speed(app, "crate");
    settle(app, 2);
    let left = speed(app, "crate");
    assert!(going.reject_from(up).length() > 1.0, "{going}");
    assert!(left.reject_from(up).length() < 0.2, "{left}");
    assert!(left.dot(up) < -1.0, "it goes on falling: {left}");
}

#[test]
fn what_was_changed_is_there_again_after_everything_was_closed() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("slot.json");
    let mut planet = little("home");
    level(&mut planet, [0.0, 0.0], 30.0);
    let project = {
        let app = stood(&planet, [0.0, 0.0], Vec::new());
        app.world().non_send::<Engine>().project.clone()
    };
    let open = |save: blockloom_core::save::SaveData| {
        let path = file.clone();
        run_with(project.clone(), move |engine| {
            engine.save_path = path;
            engine.save_data = save;
        })
    };
    let spot = from_lat_lon([0.0, 2.0]);
    let height = |app: &App| {
        let planets = app.world().resource::<Planets>();
        planets.home().unwrap().ground.height(spot)
    };
    let raise = |app: &mut App, metres: f64| {
        let [x, y, z] = (spot * R).to_array();
        let args = [x, y, z, metres, 12.0]
            .map(serde_json::Value::from)
            .to_vec();
        app.world_mut()
            .resource_mut::<PendingEffects>()
            .0
            .push(Effect::Verb {
                actor: "Player".into(),
                verb: "planet_raise".into(),
                args,
            });
        settle(app, 2);
    };
    let first = {
        let mut app = open(Default::default());
        let was = height(&app);
        raise(&mut app, 5.0);
        assert!(
            (height(&app) - was - 5.0).abs() < 0.2,
            "{} {was}",
            height(&app)
        );
        // A moment later it is on disk, with nobody pressing anything.
        settle(&mut app, 40);
        height(&app)
    };
    let saved = blockloom_core::save::read(&file).unwrap();
    assert_eq!(saved.planets["home"].all.len(), 1);
    let mut again = open(saved);
    assert_eq!(height(&again), first);
    // Another change goes after it. This one can't be written: what is on
    // disk stays whole, and the game goes on with both.
    std::fs::write(&file, "{\"globals\": ").unwrap();
    raise(&mut again, 2.0);
    settle(&mut again, 40);
    assert!(height(&again) > first + 1.5);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "{\"globals\": ");
    // The author's own planet was never touched.
    let engine = again.world().non_send::<Engine>();
    assert_eq!(engine.project.planets[0], planet);
}

#[test]
fn a_picture_that_loads_late_has_what_was_changed_before() {
    use crate::server::{ClientInput, Following, ServerLink, ServerTick};
    struct Own;
    impl ServerLink for Own {
        fn ticks(&mut self) -> Vec<ServerTick> {
            Vec::new()
        }
        fn send(&mut self, _: ClientInput) {}
        fn editor(&mut self, _: blockloom_protocol::EditorMessage) {}
        fn is_running(&self) -> bool {
            true
        }
    }
    let project = {
        let app = stood(&little("home"), [0.0, 0.0], Vec::new());
        app.world().non_send::<Engine>().project.clone()
    };
    let news = News {
        body: "home".into(),
        from: 0,
        edits: vec![Edit::Stroke(blockloom_core::planet::kernel::doc::Stroke {
            id: 1,
            act: Act::Raise,
            size: 12.0,
            amount: 5.0,
            along: vec![from_lat_lon([0.0, 2.0]).to_array()],
        })],
    };
    // The news comes before the planets were made, or after them but before
    // the picture's run began.
    for first in [true, false] {
        let (_sender, incoming) = std::sync::mpsc::channel();
        let mut engine = Engine::new(incoming, Mode::ThreeD);
        engine.project = project.clone();
        engine.running = false;
        let mut app = App::new();
        app.insert_engine(engine);
        app.insert_resource(Following::new(Box::new(Own)));
        app.init_resource::<Planets>();
        app.add_systems(Update, crate::planet::stand);
        if !first {
            app.update();
        }
        app.world_mut()
            .resource_mut::<Planets>()
            .hear(vec![news.clone()]);
        app.update();
        app.world_mut().non_send_mut::<Engine>().running = true;
        app.update();
        let planets = app.world().resource::<Planets>();
        assert_eq!(planets.home().unwrap().edits.all.len(), 1, "first: {first}");
        // When the run ends the author's own planet is there again.
        app.world_mut().non_send_mut::<Engine>().running = false;
        app.update();
        let planets = app.world().resource::<Planets>();
        assert!(planets.home().unwrap().edits.all.is_empty());
    }
}

#[test]
fn nobody_is_left_inside_ground_that_rose() {
    let mut planet = little("home");
    level(&mut planet, [0.0, 0.0], 30.0);
    let hill = |id, amount| {
        Edit::Stroke(blockloom_core::planet::kernel::doc::Stroke {
            id,
            act: Act::Raise,
            size: 14.0,
            amount,
            along: vec![from_lat_lon([0.0, 0.0]).to_array()],
        })
    };
    let rock = ball("rock", (from_lat_lon([0.0, 2.0]) * (R + 3.0)).as_vec3());
    let mut app = stood(&planet, [0.0, 0.0], vec![rock]);
    settle(&mut app, 60);
    let stands = over(&app, "Player");
    let project = app.world().non_send::<Engine>().project.clone();
    // Under their feet, higher than they are tall.
    app.world_mut()
        .resource_mut::<Planets>()
        .make("home", hill(1, 6.0))
        .unwrap();
    settle(&mut app, 30);
    assert!(over(&app, "rock") > 0.2, "{}", over(&app, "rock"));
    assert!((over(&app, "Player") - stands).abs() < 0.3);
    assert!(grounded("Player"));
    drop(app);

    // And where a run begins on a hill from an earlier one.
    let mut app = run_with(project, |engine| {
        let all = vec![hill(1, 6.0)];
        let edits = blockloom_core::planet::kernel::edit::Edits { all };
        engine.save_data.planets.insert("home".into(), edits);
    });
    settle(&mut app, 60);
    assert!((over(&app, "Player") - stands).abs() < 0.3);
    assert!(over(&app, "rock") > 0.2, "{}", over(&app, "rock"));
    assert!(grounded("Player"));
}
