//! A star system in a running game: one clock for the sky, the pull, the
//! light and the blocks, and nobody moves it by looking.

use super::*;
use crate::engine::PhysicsPose;
use crate::planet::{Planets, Told};
use bevy::math::DVec3;
use bevy_rapier3d::prelude as rp;
use blockloom_core::celestial::kernel::doc::{Body, Orbit, Start};
use blockloom_core::celestial::sense::Now;
use blockloom_core::celestial::view::{Ask, Watch};
use blockloom_core::physics::sample::round_worlds::{EMBER, LANDING, SEABRIGHT};
use blockloom_core::physics::sample::star_system::{FAR_SHORE, SUN};
use blockloom_core::planet::kernel::gravity::Fall;
use blockloom_core::planet::kernel::place::Place;
use blockloom_core::planet::kernel::sphere::from_lat_lon;
use blockloom_core::save::SaveData;
use blockloom_core::sense;
use blockloom_core::vm::{Effect, Event};
use std::sync::Arc;

fn sample() -> Project {
    blockloom_core::physics::sample::build("star-system", "Star", Mode::ThreeD).unwrap()
}

/// The same with nobody's keys: a pod that only falls.
fn adrift() -> Project {
    let mut project = sample();
    for scene in &mut project.scenes {
        for actor in &mut scene.actors {
            actor.graph.strands.clear();
        }
    }
    project
}

fn run(project: Project, set: impl FnOnce(&mut Engine)) -> App {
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

fn settle(app: &mut App, ticks: usize) {
    for _ in 0..ticks {
        app.update();
    }
}

fn now(app: &App) -> Arc<Now> {
    let planets = app.world().resource::<Planets>();
    planets.system.clone().expect("a system that is known")
}

fn seconds(app: &App) -> f64 {
    now(app).epoch.unwrap().seconds()
}

fn ask(app: &mut App, ask: Ask) {
    app.world_mut()
        .non_send_mut::<Engine>()
        .system_asks
        .push(ask);
}

fn verb(app: &mut App, verb: &str, args: &[serde_json::Value]) {
    let effect = Effect::Verb {
        actor: id(app, "Pod"),
        verb: verb.into(),
        args: args.to_vec(),
    };
    app.world_mut()
        .resource_mut::<PendingEffects>()
        .0
        .push(effect);
}

fn id(app: &App, name: &str) -> String {
    let engine = app.world().non_send::<Engine>();
    let all = engine.project.scenes.iter().flat_map(|s| &s.actors);
    let found = all.into_iter().find(|a| a.name == name);
    found.expect("somebody of that name").id.clone()
}

fn pose(app: &App, name: &str) -> (Transform, rp::Velocity) {
    let id = id(app, name);
    let entity = app.world().non_send::<Engine>().entities[&id];
    let world = app.world();
    (
        world.get::<PhysicsPose>(entity).unwrap().0,
        *world.get::<rp::Velocity>(entity).unwrap(),
    )
}

fn throw(app: &mut App, name: &str, at: Vec3, speed: Vec3) {
    let id = id(app, name);
    let entity = app.world().non_send::<Engine>().entities[&id];
    let world = app.world_mut();
    world.get_mut::<PhysicsPose>(entity).unwrap().0.translation = at;
    world.get_mut::<Transform>(entity).unwrap().translation = at;
    world.get_mut::<rp::Velocity>(entity).unwrap().linear = speed;
}

/// Where something of the scene is in the system and how fast it goes.
fn through(app: &App, at: DVec3, speed: DVec3) -> (Place, DVec3) {
    let planets = app.world().resource::<Planets>();
    let (now, home) = (planets.system.as_ref().unwrap(), planets.home().unwrap());
    let sample = &now.bodies[now.index(&home.body).unwrap()].sample;
    let way = sample.turn * home.frame.local(at);
    let speed = sample.turn * (home.frame.turn.inverse() * speed);
    (
        sample.at.offset(way).unwrap(),
        sample.velocity + sample.spin.cross(way) + speed,
    )
}

#[test]
fn the_sky_the_pull_the_light_and_the_blocks_are_of_one_moment() {
    let mut app = run(adrift(), |_| {});
    settle(&mut app, 30);
    for _ in 0..5 {
        settle(&mut app, 1);
        let planets = app.world().resource::<Planets>();
        let now = planets.system.as_ref().unwrap();
        let epoch = planets.sky.epoch();
        assert!(now.bodies.iter().all(|b| Some(b.sample.epoch) == epoch));
        assert!(
            now.bodies
                .iter()
                .all(|b| b.sample.generation == now.generation)
        );
        sense::read(|s| {
            let seen = s.system.now.as_ref().unwrap();
            assert_eq!(seen.epoch, epoch);
            assert!(Arc::ptr_eq(seen, now));
        });
        // The same for two who look at once from two sides of the planet.
        let star = now.named("Sun").unwrap().sample.at;
        for at in [LANDING, FAR_SHORE] {
            let way = from_lat_lon(at);
            let home = &now.bodies[now.index(SEABRIGHT).unwrap()].sample;
            let here = home.at.offset(home.turn * (way * 2050.0)).unwrap();
            let (_, _, towards) = now.brightest(&here).unwrap();
            let scene = planets.seen_body(SUN).unwrap().at;
            let frame = planets.home().unwrap().frame;
            let eye = frame.point(way * 2050.0);
            let back = home.turn * (frame.turn.inverse() * (scene - eye));
            assert!(towards.distance(back) < 1e-3, "{towards} {back}");
            assert!(star.from(&here, f64::MAX).unwrap().distance(back) < 1e-3);
        }
    }
    let before = seconds(&app);
    // Looking moves nothing, however often and at whatever time.
    for k in 0..200 {
        let planets = app.world().resource::<Planets>();
        let _ = planets.seen_body(if k % 2 == 0 { EMBER } else { SUN });
        let _ = planets.fall(Vec3::new(k as f32, 9000.0, 0.0));
    }
    assert_eq!(seconds(&app), before);
    settle(&mut app, 60);
    assert!((seconds(&app) - before - 1.0).abs() < 1e-9);
}

#[test]
fn a_body_pulls_by_its_mass_and_once() {
    let mut app = run(adrift(), |_| {});
    let high = Vec3::new(0.0, 500.0, 0.0);
    throw(&mut app, "Pod", high, Vec3::ZERO);
    settle(&mut app, 1);
    let (from, _) = pose(&app, "Pod");
    settle(&mut app, 60);
    let (_, speed) = pose(&app, "Pod");
    let planets = app.world().resource::<Planets>();
    let Some(Fall::Pulled(g)) = planets.fall(from.translation) else {
        panic!("nothing pulls");
    };
    let far = 2000.0 + 57.0 + 500.0;
    let wanted = 9.81 * (2000.0f64 * 2000.0) / (far * far);
    assert!((g.length() - wanted).abs() < 0.02, "{g} {wanted}");
    // Twice as much would be somebody pulling it too. The turning of the
    // ground takes a little off.
    let fell = f64::from(-speed.linear.y);
    assert!((fell - wanted).abs() < 0.25, "{fell} {wanted}");
    // A heavier planet pulls harder at once.
    verb(
        &mut app,
        "system_change",
        &["mass".into(), "Seabright".into(), 1.18e18.into()],
    );
    settle(&mut app, 2);
    let planets = app.world().resource::<Planets>();
    let Some(Fall::Pulled(heavy)) = planets.fall(from.translation) else {
        panic!("nothing pulls");
    };
    assert!((heavy.length() / g.length() - 2.0).abs() < 0.02, "{heavy}");
}

/// Somebody who falls freely near the planet goes the way one body more in
/// the solver would.
#[test]
fn a_free_fall_is_the_one_the_solver_works_out() {
    let mut app = run(adrift(), |_| {});
    throw(
        &mut app,
        "Pod",
        Vec3::new(300.0, 2500.0, 0.0),
        Vec3::new(20.0, 0.0, 30.0),
    );
    settle(&mut app, 2);
    let (at, speed) = pose(&app, "Pod");
    let start = now(&app);
    let (place, velocity) = through(&app, at.translation.as_dvec3(), speed.linear.as_dvec3());
    settle(&mut app, 600);
    let (there, _) = pose(&app, "Pod");
    let (ended, _) = through(&app, there.translation.as_dvec3(), DVec3::ZERO);
    let long = seconds(&app) - start.epoch.unwrap().seconds();

    let mut system = blockloom_core::celestial::System {
        centered: false,
        ..Default::default()
    };
    let origin = start.bodies[0].sample.at;
    let mut put = |id: &str, mass, radius, at: &Place, velocity: DVec3| {
        system.bodies.push(Body {
            id: id.into(),
            name: id.into(),
            mass,
            radius,
            start: Start::Placed {
                at: at.from(&origin, f64::MAX).unwrap().to_array(),
                velocity: velocity.to_array(),
            },
            ..Body::default()
        });
    };
    for body in &start.bodies {
        put(
            &body.about.id,
            body.about.mass,
            body.about.radius,
            &body.sample.at,
            body.sample.velocity,
        );
    }
    put("pod", 1.0, 1.0, &place, velocity);
    let mut solver =
        blockloom_core::celestial::kernel::run::Run::new(Arc::new(system), Vec::new()).unwrap();
    solver.go((long * 1200.0).round() as i64, u64::MAX / 4);
    use blockloom_core::planet::kernel::motion::Answer;
    let Answer::Known(pod) = solver.sample("pod", solver.epoch()) else {
        panic!("the pod is gone");
    };
    let wanted = pod.at.from(&Place::ZERO, f64::MAX).unwrap();
    let found = ended.from(&origin, f64::MAX).unwrap();
    // Half a kilometre of fall in ten seconds, by steps of a sixtieth.
    assert!(wanted.distance(found) < 1.5, "{} m", wanted.distance(found));
}

#[test]
fn time_is_held_stepped_and_sped_up_and_the_game_can_wait() {
    let mut app = run(adrift(), |_| {});
    settle(&mut app, 30);
    ask(&mut app, Ask::Pause(true));
    settle(&mut app, 2);
    let held = seconds(&app);
    settle(&mut app, 30);
    assert_eq!(seconds(&app), held);
    ask(&mut app, Ask::Step(25.0));
    settle(&mut app, 30);
    assert_eq!(seconds(&app), held + 25.0);
    ask(&mut app, Ask::Pause(false));
    ask(&mut app, Ask::Speed(60));
    settle(&mut app, 1);
    let from = seconds(&app);
    settle(&mut app, 60);
    assert!((seconds(&app) - from - 60.0).abs() < 1e-9);
    // A paused game pauses it.
    crate::world::set_paused(&mut app.world_mut().non_send_mut::<Engine>(), true, 0.0);
    settle(&mut app, 1);
    let still = seconds(&app);
    settle(&mut app, 20);
    assert_eq!(seconds(&app), still);
}

#[test]
fn nonsense_changes_nothing_and_a_change_makes_what_was_seen_old() {
    let mut app = run(adrift(), |_| {});
    settle(&mut app, 5);
    let before = now(&app).generation;
    for args in [
        ["mass", "Nobody", "1e17"],
        ["mass", "Ember", "-5"],
        ["power", "Ember", "1e12"],
    ] {
        let value: f64 = args[2].parse().unwrap();
        let args = [args[0].into(), args[1].into(), value.into()];
        verb(&mut app, "system_change", &args);
        settle(&mut app, 1);
    }
    verb(
        &mut app,
        "system_change",
        &["mass".into(), "Ember".into(), "x".into()],
    );
    settle(&mut app, 1);
    assert_eq!(now(&app).generation, before);
    use blockloom_core::celestial::kernel::run::Change;
    let dim = |seen| Ask::Change {
        seen,
        change: Change::Power {
            body: SUN.into(),
            watts: 1e15,
        },
    };
    ask(&mut app, dim(before));
    settle(&mut app, 2);
    let after = now(&app);
    assert!(after.generation > before);
    assert_eq!(after.named("Sun").unwrap().about.shine.unwrap()[0], 1e15);
    // One made for the system as it was before that is turned down.
    ask(
        &mut app,
        Ask::Change {
            seen: before,
            change: Change::Remove {
                body: "body-2".into(),
            },
        },
    );
    settle(&mut app, 2);
    assert!(now(&app).named("Watchtower").is_some());
}

#[test]
fn whoever_follows_has_the_same_system_and_never_half_of_two() {
    let project = adrift();
    let mut host = run(project.clone(), |_| {});
    let mut guest = run(project, |engine| engine.authority = false);
    // Nobody told it yet: it makes nothing up.
    settle(&mut guest, 5);
    let planets = guest.world().resource::<Planets>();
    assert!(planets.system.is_none());
    assert_eq!(planets.fall(Vec3::new(0.0, 50.0, 0.0)), Some(Fall::Unknown));

    settle(&mut host, 20);
    let tell = |host: &mut App| -> Told {
        let told = host.world_mut().resource_mut::<Planets>().tell().unwrap();
        serde_json::from_str(&serde_json::to_string(&told).unwrap()).unwrap()
    };
    let told = tell(&mut host);
    guest.world_mut().resource_mut::<Planets>().follow(told);
    let same = |a: &App, b: &App| {
        let (a, b) = (now(a), now(b));
        assert_eq!(a.epoch, b.epoch);
        assert_eq!(a.generation, b.generation);
        for (x, y) in a.bodies.iter().zip(&b.bodies) {
            assert_eq!((&x.sample, &x.about), (&y.sample, &y.about));
        }
    };
    same(&host, &guest);
    let spot = Vec3::new(40.0, 900.0, -10.0);
    let pull = |app: &App| app.world().resource::<Planets>().fall(spot);
    assert_eq!(pull(&host), pull(&guest));
    // Its own clock never moves what it was sent.
    settle(&mut guest, 7);
    same(&host, &guest);

    let old = tell(&mut host);
    verb(
        &mut host,
        "system_change",
        &["mass".into(), "Ember".into(), 1e15.into()],
    );
    settle(&mut host, 3);
    let fresh = tell(&mut host);
    // Places of one revision with the masses of another are nobody's sky.
    let mut mixed: Told = serde_json::from_str(&serde_json::to_string(&fresh).unwrap()).unwrap();
    mixed.system = old.system.clone();
    guest.world_mut().resource_mut::<Planets>().follow(mixed);
    let seen = now(&guest);
    assert_eq!(seen.generation, old.system.as_ref().unwrap().generation);
    guest.world_mut().resource_mut::<Planets>().follow(fresh);
    settle(&mut host, 1);
    let next = tell(&mut host);
    guest.world_mut().resource_mut::<Planets>().follow(next);
    same(&host, &guest);
    // What comes late is left out.
    guest.world_mut().resource_mut::<Planets>().follow(old);
    same(&host, &guest);
}

/// Every eclipse of the landing is seen there, not at the far shore, and it
/// is gone the moment the moon is.
#[test]
fn an_eclipse_is_seen_where_it_falls_and_ends_with_the_moon() {
    let mut app = run(adrift(), |_| {});
    ask(&mut app, Ask::Step(67.0));
    settle(&mut app, 60);
    ask(&mut app, Ask::Pause(true));
    settle(&mut app, 2);
    let share = |app: &App, who: &str| {
        let (at, _) = {
            let id = id(app, who);
            let entity = app.world().non_send::<Engine>().entities[&id];
            (app.world().get::<PhysicsPose>(entity).unwrap().0, ())
        };
        let light = sense::read(|s| s.system.light(at.translation.to_array()));
        (light[0] / light[1], light[1])
    };
    let (camp, clear) = share(&app, "Camp observer");
    assert!(clear > 900.0, "{clear}");
    assert!(camp < 0.2, "{camp}");
    let (far, clear) = share(&app, "Far observer");
    assert!(clear > 200.0, "{clear}");
    assert_eq!(far, 1.0);
    // The picture's light says the same as the blocks'.
    let planets = app.world().resource::<Planets>();
    let eye = Vec3::new(-12.0, 1.0, -9.0);
    let lamp = planets.lamp_at(eye, planets.home().unwrap(), 1.0).unwrap();
    assert!(
        (f64::from(lamp.share) - camp).abs() < 0.02,
        "{} {camp}",
        lamp.share
    );

    verb(
        &mut app,
        "system_change",
        &["mass".into(), "Ember".into(), 1e13.into()],
    );
    settle(&mut app, 2);
    assert!(share(&app, "Camp observer").0 < 0.2, "weight hides nothing");
    verb(
        &mut app,
        "system_change",
        &["power".into(), "Sun".into(), 0.0.into()],
    );
    settle(&mut app, 2);
    let planets = app.world().resource::<Planets>();
    let lamp = planets.lamp_at(eye, planets.home().unwrap(), 1.0).unwrap();
    assert_eq!(lamp.gain, Vec3::ZERO, "no light is left over from before");
}

/// What goes on after a close is what would have gone on without one.
#[test]
fn a_run_goes_on_where_it_was_saved() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("slot.json");
    let open = |project: Project, save: SaveData| {
        let path = file.clone();
        run(project, move |engine| {
            engine.save_path = path;
            engine.save_data = save;
        })
    };
    let mut whole = open(adrift(), SaveData::default());
    ask(&mut whole, Ask::Speed(20));
    verb(
        &mut whole,
        "system_change",
        &["mass".into(), "Ember".into(), 3e16.into()],
    );
    // Written down every so often, with nobody pressing anything.
    settle(&mut whole, 300);
    let saved = blockloom_core::save::read(&file).unwrap();
    let kept = saved.celestial.as_ref().expect("it is in the save");
    let from = kept.clock as f64 / 1200.0;
    assert!(from > 10.0, "{from}");
    let mut again = open(adrift(), saved.clone());
    let start = seconds(&again);
    assert!(start >= from && start < from + 2.0, "{start} {from}");
    assert!((now(&again).named("Ember").unwrap().about.mass - 3e16).abs() < 1.0);
    // The same place at the same moment, to the last bit.
    while seconds(&again) < seconds(&whole) {
        settle(&mut again, 1);
    }
    while seconds(&whole) < seconds(&again) {
        settle(&mut whole, 1);
    }
    assert_eq!(seconds(&again), seconds(&whole));
    for (a, b) in now(&again).bodies.iter().zip(&now(&whole).bodies) {
        assert_eq!(a.sample.at, b.sample.at, "{}", a.about.name);
        assert_eq!(a.sample.velocity, b.sample.velocity);
    }
    // What was seen before the close is of an older revision.
    assert!(now(&again).generation > now(&whole).generation);

    // Another system starts over and says so, and the old one is kept.
    let mut other = adrift();
    let system = other.celestial.as_mut().unwrap();
    let Start::Orbit(Orbit { size, .. }) = &mut system.bodies[2].start else {
        panic!()
    };
    *size = 12_000.0;
    let app = open(other, saved.clone());
    assert!(seconds(&app) < 1.0);
    let engine = app.world().non_send::<Engine>();
    assert_eq!(engine.save_data.celestial_before, saved.celestial);

    // One from a newer version holds still until somebody gives it up.
    let mut newer = saved;
    newer.celestial.as_mut().unwrap().format += 1;
    let mut app = open(adrift(), newer.clone());
    settle(&mut app, 200);
    let planets = app.world().resource::<Planets>();
    assert!(planets.system.is_none());
    assert!(!planets.sky.trouble().is_empty());
    assert_eq!(planets.fall(Vec3::new(0.0, 99.0, 0.0)), Some(Fall::Unknown));
    let engine = app.world().non_send::<Engine>();
    assert_eq!(engine.save_data.celestial, newer.celestial, "not touched");
    ask(&mut app, Ask::StartOver);
    settle(&mut app, 3);
    assert!(seconds(&app) < 1.0);
}

/// Nothing about a flight changes when the ground under it does: not where
/// it is between the stars, and not how fast it goes.
#[test]
fn a_flight_goes_on_over_the_other_ground() {
    let mut app = run(adrift(), |_| {});
    settle(&mut app, 2);
    let planets = app.world().resource::<Planets>();
    let (moon, home) = (planets.seen_body(EMBER).unwrap(), planets.home().unwrap());
    let way = (moon.at - home.frame.at).normalize();
    let at = (moon.at - way * 4000.0).as_vec3();
    throw(
        &mut app,
        "Pod",
        at,
        (way * 120.0).as_vec3() + Vec3::new(3.0, 0.0, -7.0),
    );
    settle(&mut app, 3);
    let scene = |app: &App| {
        let engine = app.world().non_send::<Engine>();
        engine.project.active_scene().name.clone()
    };
    assert_eq!(scene(&app), "Seabright");
    verb(&mut app, "system_cross", &["Ember".into()]);
    let see = |app: &App| {
        let (pose, speed) = pose(app, "Pod");
        let (place, velocity) = through(app, pose.translation.as_dvec3(), speed.linear.as_dvec3());
        (seconds(app), place, velocity)
    };
    let mut last = see(&app);
    let mut came = false;
    for _ in 0..40 {
        settle(&mut app, 1);
        if app.world().non_send::<Engine>().rebuild
            || app.world().non_send::<Engine>().crossing.is_some() && scene(&app) == "Ember"
        {
            continue;
        }
        let next = see(&app);
        let went = next.1.from(&last.1, f64::MAX).unwrap();
        let wanted = (last.2 + next.2) * 0.5 * (next.0 - last.0);
        assert!(
            went.distance(wanted) < 0.05,
            "{went} {wanted} at {}",
            next.0
        );
        assert!(next.2.distance(last.2) < 0.6, "{} {}", last.2, next.2);
        came |= scene(&app) == "Ember";
        last = next;
    }
    assert!(came);
    let planets = app.world().resource::<Planets>();
    assert_eq!(planets.home().unwrap().body, EMBER);
    let (pod, _) = pose(&app, "Pod");
    let high = planets.nearest(pod.translation).unwrap().1;
    assert!((3000.0..3700.0).contains(&high), "{high}");
}

/// The sample's own blocks know where everybody is from the first step on.
#[test]
fn the_pod_of_the_sample_waits_on_its_pad() {
    let mut app = run(sample(), |_| {});
    settle(&mut app, 120);
    let engine = app.world().non_send::<Engine>();
    assert_eq!(engine.project.active_scene().name, "Seabright");
    let (at, speed) = pose(&app, "Pod");
    assert!(at.translation.length() < 4.0, "{}", at.translation);
    assert!(speed.linear.length() < 0.5, "{}", speed.linear);
}

/// And it goes up while Space is held, and not before.
#[test]
fn the_pod_of_the_sample_flies_by_its_keys() {
    let mut app = run(sample(), |_| {});
    settle(&mut app, 30);
    let high = |app: &App| {
        let planets = app.world().resource::<Planets>();
        planets.nearest(pose(app, "Pod").0.translation).unwrap().1
    };
    let low = high(&app);
    for _ in 0..240 {
        let mut all = sense::read(|s| s.clone());
        all.keys.insert("space".into());
        sense::publish(all);
        settle(&mut app, 1);
    }
    assert!(high(&app) > low + 15.0, "{low} {}", high(&app));
}

/// With no key held it stays where it is in the air, and after a save and a
/// restart it is back there, with its system going on.
#[test]
fn the_pod_of_the_sample_stays_put_and_comes_back_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("slot.json");
    let project = sample();
    let open = |save: SaveData| {
        let path = file.clone();
        run(project.clone(), move |engine| {
            engine.save_path = path;
            save.apply(&engine.project, &engine.variables);
            engine.save_data = save;
        })
    };
    let mut app = open(SaveData::default());
    settle(&mut app, 30);
    for _ in 0..300 {
        let mut all = sense::read(|s| s.clone());
        all.keys.insert("space".into());
        sense::publish(all);
        settle(&mut app, 1);
    }
    let mut all = sense::read(|s| s.clone());
    all.keys.clear();
    sense::publish(all);
    settle(&mut app, 360);
    let (left, _) = pose(&app, "Pod");
    settle(&mut app, 600);
    let (later, speed) = pose(&app, "Pod");
    let drift = later.translation.distance(left.translation);
    assert!(
        drift < 0.3 && speed.linear.length() < 0.1,
        "{drift} {}",
        speed.linear
    );
    {
        let mut engine = app.world_mut().non_send_mut::<Engine>();
        engine.fire(Event::Key("j".into()));
    }
    settle(&mut app, 10);
    let was = seconds(&app);
    // Long enough for the system to write itself down too.
    settle(&mut app, 300);
    drop(app);
    let saved = blockloom_core::save::read(&file).unwrap();
    let kept = saved.actors.values().any(|v| v.contains_key("kept scene"));
    assert!(kept, "{:?}", saved.actors.keys());
    let mut again = open(saved);
    settle(&mut again, 300);
    let (back, _) = pose(&again, "Pod");
    assert!(seconds(&again) >= was, "{} {was}", seconds(&again));
    let off = back.translation.distance(later.translation);
    assert!(off < 0.5, "{off}");
}

#[test]
fn nobody_flies_on_while_time_runs_away_from_them() {
    let mut app = run(adrift(), |_| {});
    ask(&mut app, Ask::Speed(60));
    settle(&mut app, 2);
    verb(&mut app, "system_cross", &["Ember".into()]);
    settle(&mut app, 10);
    let engine = app.world().non_send::<Engine>();
    assert_eq!(engine.project.active_scene().name, "Seabright");
    assert!(engine.crossing.is_none() && engine.pending_scene.is_none());
}

/// The camp far from anybody grows by the light of each beat, and none of
/// them counts twice when a run is closed in between.
#[test]
fn the_living_world_gets_each_beat_once() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("slot.json");
    let open = |save: SaveData| {
        let path = file.clone();
        let mut app = run(adrift(), move |engine| {
            engine.save_path = path;
            engine.save_data = save;
        });
        ask(&mut app, Ask::Speed(60));
        app
    };
    let camp = |app: &App| {
        let living = app.world().resource::<crate::living::Living>();
        let world = crate::living::lock(living.world().unwrap());
        let sent = world.state().senders.values().map(|s| s.next).max();
        (world.state().clock, sent.unwrap_or(1))
    };
    let mut app = open(SaveData::default());
    settle(&mut app, 400);
    let (clock, next) = camp(&app);
    // Ten of its ticks go by for each beat it heard of.
    assert!(next > 30, "{next}");
    assert_eq!(clock, (next as i64 - 1) * 10);
    drop(app);
    let saved = blockloom_core::save::read(&file).unwrap();
    let mut app = open(saved);
    settle(&mut app, 400);
    let (clock, after) = camp(&app);
    assert!(after > next, "{after} {next}");
    assert_eq!(clock, (after as i64 - 1) * 10);
}

/// The same asks at the same steps end in the same save, to the last bit.
#[test]
fn a_game_played_again_ends_the_same() {
    let play = || {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("slot.json");
        let path = file.clone();
        let mut app = run(sample(), move |engine| {
            engine.save_path = path;
            engine.save_data = SaveData::default();
        });
        for k in 0..360 {
            match k {
                20 => ask(&mut app, Ask::Speed(60)),
                70 => verb(
                    &mut app,
                    "system_change",
                    &["mass".into(), "Ember".into(), 3e16.into()],
                ),
                110 => ask(&mut app, Ask::Step(300.0)),
                190 => verb(
                    &mut app,
                    "system_push",
                    &["Ember".into(), 2.0.into(), 0.0.into(), 1.0.into()],
                ),
                _ => {}
            }
            settle(&mut app, 1);
        }
        let saved = blockloom_core::save::read(&file).unwrap();
        serde_json::to_string(&saved.celestial.expect("it is in the save")).unwrap()
    };
    assert_eq!(play(), play());
}

#[test]
fn the_editor_is_told_only_while_it_looks() {
    let mut app = run(adrift(), |_| {});
    settle(&mut app, 30);
    let report = |app: &App| app.world().resource::<Planets>().report.clone();
    assert!(report(&app).is_none());
    app.world_mut().non_send_mut::<Engine>().system_watch = Watch {
        on: true,
        ahead: 0.0,
    };
    settle(&mut app, 30);
    let report = report(&app).unwrap();
    assert_eq!(report.bodies.len(), 4);
    assert_eq!(report.posts.len(), 3);
    assert!(report.trouble.is_empty());
}
