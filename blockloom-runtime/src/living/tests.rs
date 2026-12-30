use super::*;
use crate::simulation::headless;
use blockloom_core::living::spec::LivingSpec;
use blockloom_core::living::state::Holder;
use blockloom_core::project::{Actor, Project};
use blockloom_core::scene::{Mode, Visual};
use serde_json::{Value, json};
use std::path::Path;

const STEPS: usize = 60;

/// Two villages far apart with a road between them, and a herd by the one.
fn villages() -> Value {
    json!({
        "enabled": true,
        "clock": {"tick_millis": 250, "day_ticks": 24, "seed": 5},
        "resources": [{"id": "grain"}, {"id": "tools"}, {"id": "deer"}],
        "kinds": [{"id": "farmer", "actor": "Farmer"}, {"id": "trader", "actor": "Farmer"}],
        "regions": [
            {"id": "ashford", "stock": {"grain": 40, "deer": 7}, "center": [0, 0, 0], "radius": 30, "spread": 4},
            {"id": "brook", "stock": {"tools": 6}, "center": [200, 0, 0], "radius": 30, "spread": 4},
        ],
        "routes": [{"id": "road", "from": "ashford", "to": "brook", "ticks": 20, "path": [[100, 0, 50]]}],
        "entities": [
            {"id": "mara", "kind": "farmer", "home": "ashford"},
            {"id": "tobin", "kind": "trader", "home": "ashford"},
            {"id": "ilse", "kind": "farmer", "home": "brook"},
        ],
        "crowds": [{"resource": "deer", "actor": "Deer", "each": 2, "most": 10}],
        "rules": [
            {"id": "harvest", "regions": ["ashford"], "trigger": {"on": "every", "ticks": 3}, "quiet": true,
                "steps": [{"do": "make", "resource": "grain", "amount": "5"}]},
            {"id": "market", "regions": ["ashford"], "trigger": {"on": "every", "ticks": 60, "offset": 8},
                "phase": "leave", "steps": [
                    {"do": "send", "resource": "grain", "amount": "15", "to": "brook", "with": "tobin"},
                    {"do": "tell", "message": "tobin left"}]},
            {"id": "pay", "regions": ["brook"], "trigger": {"on": "arrival", "resource": "grain"},
                "steps": [{"do": "send", "resource": "tools", "amount": "1", "to": "ashford", "with": "them"}]},
            {"id": "wolves", "regions": ["ashford"], "trigger": {"on": "random", "rate": "stock.deer * 3000"},
                "steps": [{"do": "use", "resource": "deer", "amount": "1"}]},
        ],
    })
}

/// A folder that goes away with the test.
struct Dir(std::path::PathBuf);

impl Dir {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("blockloom-living-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn actor(name: &str) -> Actor {
    Actor::new(
        name,
        Visual::Rect {
            color: "#FFFFFF".to_string(),
            size: [1.0, 1.0],
        },
    )
}

fn project(living: Value) -> Project {
    let mut project = Project::starter("villages", Mode::ThreeD);
    let mut player = actor("Player");
    player.components.insert(
        blockloom_core::registry::default_component("Camera", Mode::ThreeD).expect("a camera"),
    );
    project.actors = vec![player, actor("Farmer"), actor("Deer")];
    project.living = serde_json::from_value(living).unwrap();
    project
}

/// A game running `project`, keeping its save at `save` if one is named.
fn game(project: Project, save: Option<&Path>) -> App {
    blockloom_core::value::register_blockloom_operators();
    let (_sender, incoming) = std::sync::mpsc::channel();
    let mut engine = Engine::new(incoming, Mode::ThreeD);
    engine.project = project;
    let loaded = engine.project.clone();
    engine.vm.load(&loaded);
    if let Some(save) = save {
        engine.save_path = save.to_path_buf();
    }
    let mut app = headless(engine, Mode::ThreeD, true);
    // The first frame has no time in it.
    app.update();
    app
}

fn run(app: &mut App, ticks: usize) {
    // Four world ticks a second at 60 steps.
    for _ in 0..ticks * STEPS / 4 {
        app.update();
    }
}

fn move_player(app: &mut App, to: Vec3) {
    let actor = {
        let engine = app.world().non_send::<Engine>();
        engine.project.actors[0].id.clone()
    };
    app.world_mut()
        .resource_mut::<PendingEffects>()
        .0
        .push(Effect::GoTo {
            actor,
            position: to.to_array(),
        });
}

fn world<R>(app: &App, f: impl FnOnce(&mut LivingWorld) -> R) -> R {
    let living = app.world().resource::<Living>();
    f(&mut lock(living.world().expect("it runs")))
}

fn digest(app: &App) -> String {
    world(app, |w| w.digest())
}

/// The same world with no game around it.
fn alone(living: Value, ticks: i64) -> LivingWorld {
    let spec: LivingSpec = serde_json::from_value(living).unwrap();
    let mut world = LivingWorld::new(&spec, &Providers::default()).unwrap();
    for _ in 0..ticks {
        world.pass(1);
        world.catch_up();
    }
    world
}

/// Who stands in for whom, and where.
fn on_screen(app: &App) -> Vec<(String, Vec3)> {
    let living = app.world().resource::<Living>();
    let engine = app.world().non_send::<Engine>();
    let world = lock(living.world().unwrap());
    living
        .near()
        .unwrap()
        .leases
        .iter()
        .filter_map(|(part, lease)| {
            let entity = engine.entities.get(&lease.actor)?;
            let at = app.world().get::<Transform>(*entity).unwrap().translation;
            let name = match part {
                near::Part::Person(who) => {
                    world.state().entities[*who as usize].id.short().to_string()
                }
                near::Part::Crowd(..) => "deer".to_string(),
            };
            Some((name, at))
        })
        .collect()
}

fn verb(app: &mut App, actor: &str, verb: &str, args: Value) {
    let args = args.as_array().unwrap().clone();
    app.world_mut()
        .resource_mut::<PendingEffects>()
        .0
        .push(Effect::Verb {
            actor: actor.to_string(),
            verb: verb.to_string(),
            args,
        });
    app.update();
}

fn answer(actor: &str) -> String {
    sense::update(|sense| sense.answers.get(actor).cloned().unwrap_or_default())
}

/// Watched from close by, from far away, from both in turn or not at all,
/// it is the same world. Only who is on screen differs.
#[test]
fn watching_changes_nothing() {
    let expected = alone(villages(), 100).digest();
    let mut near = game(project(villages()), None);
    let mut far = game(project(villages()), None);
    let mut both = game(project(villages()), None);
    move_player(&mut far, Vec3::new(0.0, 0.0, 900.0));
    let mut seen = 0;
    for turn in 0..20 {
        run(&mut near, 5);
        run(&mut far, 5);
        let at = if turn % 2 == 0 { 0.0 } else { 200.0 };
        move_player(&mut both, Vec3::new(at, 0.0, 0.0));
        run(&mut both, 5);
        assert!(on_screen(&far).is_empty());
        seen = seen.max(on_screen(&near).len());
    }
    assert!(seen >= 5, "two people and some deer stand near: {seen}");
    assert_eq!(digest(&near), expected);
    assert_eq!(digest(&far), expected);
    assert_eq!(digest(&both), expected);
}

/// Somebody keeps their actor as they set out, walk the road and arrive.
#[test]
fn a_traveller_walks_the_road_as_one_actor() {
    let mut value = villages();
    for region in value["regions"].as_array_mut().unwrap() {
        region["radius"] = 0.into();
    }
    let mut app = game(project(value), None);
    run(&mut app, 7);
    let find = |app: &App| {
        let at = on_screen(app)
            .into_iter()
            .find(|(name, _)| name == "tobin")
            .unwrap()
            .1;
        let living = app.world().resource::<Living>();
        let lease = living.near().unwrap().leases[&near::Part::Person(1)].clone();
        (at, lease.actor)
    };
    let (start, actor) = find(&app);
    assert!(start.length() <= 4.0);
    let mut last = start;
    let mut furthest = 0.0_f32;
    for _ in 0..22 * STEPS / 4 {
        app.update();
        let (at, same) = find(&app);
        assert_eq!(same, actor);
        assert!(at.distance(last) < 2.0, "jumped from {last} to {at}");
        furthest = furthest.max(at.z);
        last = at;
    }
    assert!(furthest > 45.0, "went past the bend: {furthest}");
    assert!(last.distance(Vec3::new(200.0, 0.0, 0.0)) <= 15.0, "{last}");
}

/// A traveller is stopped where they stand, by a block on the one who stands
/// in for them, and goes on from there. Nobody has to be near for that.
#[test]
fn a_traveller_can_be_stopped_on_the_road() {
    let mut app = game(project(villages()), None);
    run(&mut app, 10);
    let tobin = |app: &App| {
        on_screen(app)
            .into_iter()
            .find_map(|(who, at)| (who == "tobin").then_some(at))
    };
    assert!(tobin(&app).is_some());
    let actor = sense::update(|sense| {
        let mut standing = sense.standing.iter();
        let found = standing.find(|(_, s)| s.who.short() == "tobin");
        found.unwrap().0.clone()
    });
    verb(&mut app, &actor, "living_hold", json!(["me", 0]));
    assert_eq!(answer(&actor), "");
    app.update();
    let there = tobin(&app).unwrap();
    run(&mut app, 30);
    assert!(tobin(&app).unwrap().distance(there) < 0.01);
    // The player leaves, and he is still held.
    move_player(&mut app, Vec3::new(0.0, 0.0, 900.0));
    run(&mut app, 30);
    assert_eq!(tobin(&app), None);
    let ahead = |app: &App| {
        world(app, |w| {
            let now = w.tick();
            let mut trips = w.state().events.iter().filter_map(|e| match &e.what {
                blockloom_core::living::state::What::Trip(trip) => Some(trip.ahead(now)),
                _ => None,
            });
            trips.next().unwrap()
        })
    };
    let left = ahead(&app);
    assert!((10..20).contains(&left), "{left}");
    verb(&mut app, "p", "living_release", json!(["tobin"]));
    assert_eq!(answer("p"), "");
    run(&mut app, 4);
    assert!((left - 5..=left - 3).contains(&ahead(&app)));
    world(&app, |w| w.audit()).unwrap();
}

/// A crowded place comes into sight a few actors at a time, the nearest
/// first, and never more than the limit.
#[test]
fn a_crowded_place_appears_bit_by_bit() {
    let shown = |most: usize| {
        let mut value = villages();
        value["limits"] = json!({"near": most});
        value["entities"] = (0..60)
            .map(|n| json!({"id": format!("p{n}"), "kind": "farmer", "home": "ashford"}))
            .collect();
        value["regions"][0]["spread"] = 25.into();
        value["crowds"] = json!([]);
        value["rules"] = json!([]);
        let mut app = game(project(value), None);
        let mut before = 0;
        for _ in 0..90 {
            app.update();
            let now = on_screen(&app).len();
            assert!(now <= before + 8, "{} at once", now - before);
            before = now;
        }
        let mut far: Vec<f32> = on_screen(&app).iter().map(|(_, at)| at.length()).collect();
        far.sort_by(f32::total_cmp);
        far
    };
    let (some, all) = (shown(20), shown(100));
    assert_eq!((some.len(), all.len()), (20, 60));
    assert_eq!(some, all[..20]);
}

/// People are shown once the world knows where they are now, not where they
/// were before the time away.
#[test]
fn nobody_is_shown_where_they_used_to_be() {
    let mut value = villages();
    value["clock"]["away"] = true.into();
    value["clock"]["away_limit"] = 200_000.into();
    // Slow enough to see it catch up.
    value["limits"] = json!({"step_micros": 1});
    let mut app = game(project(value.clone()), None);
    run(&mut app, 1);
    frames_of(&mut app, 60_000.0);
    app.update();
    frames_of(&mut app, 1.0 / 60.0);
    // As if it had just been opened.
    app.world_mut().resource_mut::<Living>().look_again();
    let mut waited = 0;
    while world(&app, |w| w.behind()) > 100 {
        assert!(on_screen(&app).is_empty());
        app.update();
        waited += 1;
    }
    assert!(waited > 100, "{waited}");
    for _ in 0..12 {
        app.update();
    }
    assert!(!on_screen(&app).is_empty());
}

/// Leaving takes the actors away, coming back brings the same people, and
/// one the game took away isn't put back under its nose.
#[test]
fn actors_come_and_go_and_people_stay() {
    let mut app = game(project(villages()), None);
    run(&mut app, 2);
    let mut names: Vec<String> = on_screen(&app).into_iter().map(|(name, _)| name).collect();
    names.sort();
    assert_eq!(names, ["deer", "deer", "deer", "deer", "mara", "tobin"]);
    let count = |app: &App| app.world().non_send::<Engine>().entities.len();
    assert_eq!(count(&app), 3 + 6);
    move_player(&mut app, Vec3::new(500.0, 0.0, 0.0));
    run(&mut app, 1);
    assert_eq!(count(&app), 3);
    move_player(&mut app, Vec3::ZERO);
    run(&mut app, 1);
    let mara = app.world().resource::<Living>().near().unwrap().leases[&near::Part::Person(0)]
        .actor
        .clone();
    app.world_mut()
        .resource_mut::<PendingEffects>()
        .0
        .push(Effect::DeleteActor {
            actor: mara.clone(),
        });
    run(&mut app, 2);
    assert!(!on_screen(&app).iter().any(|(name, _)| name == "mara"));
    assert!(world(&app, |w| w.state().regions[0].here.contains(&0)));
    // Out of sight and back, she is there again.
    move_player(&mut app, Vec3::new(500.0, 0.0, 0.0));
    run(&mut app, 1);
    move_player(&mut app, Vec3::ZERO);
    run(&mut app, 1);
    assert!(on_screen(&app).iter().any(|(name, _)| name == "mara"));
}

/// Blocks ask, get an answer, and an actor made for somebody who has moved
/// on since can't speak for them.
#[test]
fn blocks_ask_and_are_answered() {
    let mut app = game(project(villages()), None);
    run(&mut app, 1);
    verb(
        &mut app,
        "p",
        "living_change",
        json!(["grain", "ashford", 7]),
    );
    assert_eq!(answer("p"), "");
    verb(
        &mut app,
        "p",
        "living_change",
        json!(["grain", "ashford", -500]),
    );
    assert_eq!(answer("p"), "Ashford has 47 grain and it takes 500");
    verb(
        &mut app,
        "p",
        "living_change",
        json!(["gold", "ashford", 1]),
    );
    assert!(answer("p").contains("gold"), "{}", answer("p"));
    verb(
        &mut app,
        "p",
        "living_change",
        json!(["grain", "ashford", 0.5]),
    );
    assert!(answer("p").contains("whole numbers"));
    verb(
        &mut app,
        "p",
        "living_move",
        json!([4, "grain", "ashford", "mara"]),
    );
    assert_eq!(answer("p"), "");
    verb(
        &mut app,
        "p",
        "living_set",
        json!(["mood", "mara", "very glad"]),
    );
    verb(&mut app, "p", "living_route", json!(["close", "road"]));
    verb(&mut app, "p", "living_travel", json!(["mara", "brook"]));
    assert_eq!(answer("p"), "The route Road is closed");
    verb(&mut app, "p", "living_route", json!(["open", "road"]));

    let read = |name: &str, args: Value| {
        let spec = blockloom_core::verbs::find(name).unwrap();
        let blockloom_core::verbs::Shape::Reporter { read, .. } = spec.shape else {
            panic!("{name} reads nothing")
        };
        let args = blockloom_core::verbs::args_of(args.as_array().unwrap());
        read("p", &args).unwrap().as_text()
    };
    assert_eq!(read("living_stock", json!(["grain", "mara"])), "4");
    assert_eq!(read("living_field", json!(["mood", "mara"])), "very glad");
    assert_eq!(read("living_about", json!(["region", "mara"])), "ashford");
    assert_eq!(read("living_count", json!(["any", "ashford"])), "2");

    // Her stand-in speaks for her only while she is still here.
    let stand_in = read("living_actor", json!(["mara"]));
    assert_eq!(read("living_who", json!([stand_in])), "mara");
    verb(
        &mut app,
        &stand_in,
        "living_change",
        json!(["tools", "me", 1]),
    );
    assert_eq!(answer(&stand_in), "");
    let old = sense::update(|sense| sense.standing[&stand_in].clone());
    verb(&mut app, "p", "living_travel", json!(["mara", "brook"]));
    sense::update(|sense| sense.standing.insert("ghost".to_string(), old));
    verb(
        &mut app,
        "ghost",
        "living_change",
        json!(["tools", "me", 1]),
    );
    assert!(answer("ghost").contains("moved on"), "{}", answer("ghost"));
    assert_eq!(read("living_about", json!(["going to", "mara"])), "brook");
    world(&app, |w| w.audit().unwrap());
}

/// What a rule tells arrives as a broadcast, with what it is about.
#[test]
fn news_arrives_as_a_broadcast() {
    let mut app = game(project(villages()), None);
    run(&mut app, 7);
    let heard = |app: &App| {
        app.world()
            .non_send::<Engine>()
            .vm
            .pending_events()
            .iter()
            .any(|e| matches!(e, Event::Message(m) if m == "tobin left"))
    };
    let mut times = 0;
    for _ in 0..5 * STEPS / 4 {
        app.update();
        if heard(&app) {
            times += 1;
            assert_eq!(sense::update(|s| s.news.0.clone()), "ashford");
        }
    }
    assert_eq!(times, 1);
}

/// Closed and opened again at any moment, in as many sittings as you like,
/// it comes to the same world as one long one.
#[test]
fn it_goes_on_in_the_next_sitting() {
    let dir = Dir::new();
    let save = dir.0.join("game.json");
    for ticks in [3, 9, 1, 40, 17] {
        let mut app = game(project(villages()), Some(&save));
        run(&mut app, ticks);
    }
    let mut app = game(project(villages()), Some(&save));
    app.update();
    assert_eq!(world(&app, |w| w.tick()), 70);
    assert_eq!(digest(&app), alone(villages(), 70).digest());
    // Another game can't open it meanwhile, and this one goes on.
    let second = {
        let mut second = game(project(villages()), Some(&save));
        second.update();
        second.world().resource::<Living>().trouble.clone()
    };
    assert!(second.contains("open"), "{second}");
    run(&mut app, 5);
    assert_eq!(world(&app, |w| w.tick()), 75);
}

/// The ways time can pass: with the game, with the machine, and while away.
#[test]
fn time_passes_as_the_project_says() {
    let mut app = game(project(villages()), None);
    run(&mut app, 4);
    let set_paused = |app: &mut App, paused| {
        let mut engine = app.world_mut().non_send_mut::<Engine>();
        crate::world::set_paused(&mut engine, paused, 0.0);
    };
    set_paused(&mut app, true);
    run(&mut app, 10);
    assert_eq!(world(&app, |w| w.tick()), 4);
    set_paused(&mut app, false);
    run(&mut app, 2);
    assert_eq!(world(&app, |w| w.tick()), 6);

    let mut value = villages();
    value["clock"]["policy"] = "host".into();
    let mut app = game(project(value), None);
    run(&mut app, 4);
    set_paused(&mut app, true);
    run(&mut app, 10);
    assert!((13..=14).contains(&world(&app, |w| w.tick())));

    let dir = Dir::new();
    let save = dir.0.join("game.json");
    let mut value = villages();
    value["clock"]["away"] = true.into();
    value["clock"]["away_limit"] = 50.into();
    {
        let mut app = game(project(value.clone()), Some(&save));
        run(&mut app, 4);
    }
    // An hour ago, by the clock on the wall.
    {
        let folder = blockloom_core::living::store::dir_for(&save);
        let (mut store, opened) =
            blockloom_core::living::store::Store::open(&folder, &Providers::default()).unwrap();
        let mut world = opened.unwrap().world;
        let now = wall();
        world.see(now - 3600);
        store.keep(vec![], &world.save()).unwrap();
    }
    let mut app = game(project(value.clone()), Some(&save));
    app.update();
    assert_eq!(world(&app, |w| (w.tick(), w.behind())), (54, 0));
    assert_eq!(digest(&app), alone(value, 54).digest());
}

/// How long a frame lasts from here on.
fn frames_of(app: &mut App, seconds: f64) {
    app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
        std::time::Duration::from_secs_f64(seconds),
    ));
}

/// The number of the newest whole copy in a save's folder.
fn copies(save: &Path) -> u64 {
    let folder = blockloom_core::living::store::dir_for(save);
    std::fs::read_dir(folder)
        .unwrap()
        .flatten()
        .filter_map(|file| {
            let name = file.file_name();
            name.to_str()?.strip_prefix("world-")?.parse().ok()
        })
        .max()
        .unwrap()
}

/// Saving goes by the time that passed, whatever a frame is long: with
/// several steps in each frame it isn't sooner, and with a step only every
/// few frames it isn't later.
#[test]
fn saving_keeps_its_own_time() {
    for (name, frame) in [
        ("slow", 4.0 / 60.0),
        ("even", 1.0 / 60.0),
        ("fast", 1.0 / 240.0),
    ] {
        let dir = Dir::new();
        let save = dir.0.join("game.json");
        let mut app = game(project(villages()), Some(&save));
        frames_of(&mut app, frame);
        let after = |app: &mut App, seconds: f64| {
            for _ in 0..(seconds / frame) as usize {
                app.update();
            }
            // The disk is on its own thread.
            std::thread::sleep(std::time::Duration::from_millis(200));
            copies(&save)
        };
        assert_eq!(after(&mut app, 110.0), 1, "{name}: before two minutes");
        let ticks = world(&app, |w| w.tick());
        assert!((430..=441).contains(&ticks), "{name}: {ticks} ticks");
        // What is written down is never more than a few seconds old.
        let folder = blockloom_core::living::store::dir_for(&save);
        let journal = std::fs::read_to_string(folder.join("since-1")).unwrap();
        let marks = journal.lines().count() - 1;
        assert!((18..=23).contains(&marks), "{name}: {marks} marks");
        assert_eq!(after(&mut app, 20.0), 2, "{name}: after two minutes");
        assert_eq!(after(&mut app, 100.0), 2, "{name}: and not again so soon");
    }
}

/// A full journal asks for one whole copy, not for one each step until the
/// disk is done.
#[test]
fn a_full_journal_makes_one_copy() {
    let dir = Dir::new();
    let save = dir.0.join("game.json");
    let mut app = game(project(villages()), Some(&save));
    let asks: Vec<Effect> = (0..100)
        .map(|_| Effect::Verb {
            actor: "p".into(),
            verb: "living_change".into(),
            args: vec![json!("tools"), json!("brook"), json!(1)],
        })
        .collect();
    for _ in 0..45 {
        app.world_mut()
            .resource_mut::<PendingEffects>()
            .0
            .extend(asks.iter().cloned());
        app.update();
    }
    for _ in 0..20 {
        app.update();
    }
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert_eq!(copies(&save), 2);
    drop(app);
    let mut app = game(project(villages()), Some(&save));
    app.update();
    let brook = |w: &mut LivingWorld| w.stock(Holder::Region(1), 1);
    assert_eq!(world(&app, brook), 4506);
}

/// A machine that slept with the game open was away: that counts where time
/// away does, up to its limit, and nowhere else.
#[test]
fn sleeping_is_time_away() {
    let slept = |policy: &str, away: bool| {
        let mut value = villages();
        value["clock"]["policy"] = policy.into();
        value["clock"]["away"] = away.into();
        value["clock"]["away_limit"] = 50.into();
        let mut app = game(project(value.clone()), None);
        run(&mut app, 4);
        frames_of(&mut app, 3600.0);
        app.update();
        frames_of(&mut app, 1.0 / 60.0);
        for _ in 0..30 {
            app.update();
        }
        let (tick, behind) = world(&app, |w| (w.tick(), w.behind()));
        assert_eq!(behind, 0);
        assert_eq!(digest(&app), alone(value, tick).digest());
        tick
    };
    // What the steps themselves add is under two seconds.
    for policy in ["play", "host"] {
        let (counted, not) = (slept(policy, true), slept(policy, false));
        assert!((54..62).contains(&counted), "{policy}: {counted}");
        assert!((4..12).contains(&not), "{policy}: {not}");
    }
}

/// Each save slot has its own world. Starting over begins a new one and
/// keeps the old files, and a world saved on request goes back to that.
#[test]
fn each_save_has_its_own_world() {
    let dir = Dir::new();
    let save = dir.0.join("game.json");
    let mut app = game(project(villages()), Some(&save));
    run(&mut app, 10);
    let switch = |app: &mut App, name: &str| {
        let mut engine = app.world_mut().non_send_mut::<Engine>();
        engine.save_slot = name.to_string();
        engine.save_serial += 1;
        engine.save_path = dir.0.join(format!("{name}.json"));
    };
    switch(&mut app, "second");
    run(&mut app, 3);
    assert_eq!(world(&app, |w| w.tick()), 3);
    switch(&mut app, "game");
    run(&mut app, 1);
    assert_eq!(world(&app, |w| w.tick()), 11);
    verb(&mut app, "p", "living_restart", json!([]));
    run(&mut app, 2);
    assert_eq!(world(&app, |w| w.tick()), 2);
    drop(app);
    // The old one is all there, to the last tick.
    let old = blockloom_core::living::store::Store::open(
        &dir.0.join("game.living.aside-1"),
        &Providers::default(),
    );
    assert_eq!(old.unwrap().1.unwrap().world.tick(), 11);

    let mut value = villages();
    value["saves"] = "asked".into();
    let save = dir.0.join("asked.json");
    {
        let mut app = game(project(value.clone()), Some(&save));
        run(&mut app, 6);
        verb(&mut app, "p", "living_save", json!([]));
        run(&mut app, 20);
    }
    // Starting over without saving after it leaves the save alone.
    {
        let mut app = game(project(value.clone()), Some(&save));
        verb(&mut app, "p", "living_restart", json!([]));
        run(&mut app, 3);
        assert_eq!(world(&app, |w| w.tick()), 3);
    }
    let mut app = game(project(value.clone()), Some(&save));
    app.update();
    assert_eq!(world(&app, |w| w.tick()), 6);
    verb(&mut app, "p", "living_restart", json!([]));
    run(&mut app, 2);
    verb(&mut app, "p", "living_save", json!([]));
    drop(app);
    let mut app = game(project(value), Some(&save));
    app.update();
    assert_eq!(world(&app, |w| w.tick()), 2);
}

fn material_project() -> Project {
    project(json!({
        "enabled": true, "saves": "asked", "clock": {"tick_millis": 50},
        "materials": blockloom_core::matter::FieldSpec::demo(),
        "regions": [{"id":"yard","fields":{"valve":0,"heat":0,"dig":0,"return":0}}]
    }))
}

#[test]
fn material_switch_in_the_vm_refuses_the_batch_and_projects_the_new_slot() {
    use blockloom_core::blocks::{Instruction, InstructionKind as K, Strand};
    use blockloom_core::matter::Binding;
    use blockloom_core::value::Value as V;
    let dir = Dir::new();
    let first = dir.0.join("first.json");
    let second = dir.0.join("other.json");
    let mut p = material_project();
    let actor = p.actors[0].id.clone();
    let lift = p.actors[1].id.clone();
    let base = p.actors[1].placement().position[1];
    p.living.materials.as_mut().unwrap().bindings.push(Binding {
        actor: lift.clone(),
        cell: "right".into(),
        full: 120,
        travel_mm: [0, 1000, 0],
        ..Default::default()
    });
    let set = |name: &str| K::Verb {
        verb: "living_set".into(),
        args: vec![V::text(name), V::text("yard"), V::number(1.)],
    };
    let blocks = [
        K::WhenKeyPressed { key: "s".into() },
        set("heat"),
        K::SwitchSaveSlot {
            slot: V::text("other"),
        },
        set("dig"),
        K::Verb {
            verb: "living_save".into(),
            args: vec![],
        },
        K::Verb {
            verb: "living_restart".into(),
            args: vec![],
        },
    ];
    p.actors[0].push_strand(Strand::with_instructions(
        0,
        0,
        blocks.into_iter().map(Instruction::new).collect::<Vec<_>>(),
    ));
    let mut app = game(p, Some(&first));
    // Only redirect disk access. The VM selects the slot and increments its serial.
    app.add_systems(
        FixedUpdate,
        (move |mut engine: NonSendMut<Engine>, living: Res<Living>| {
            if engine.save_slot == "other" && engine.save_path != second {
                assert!(living.world_for(&engine).is_none());
                engine.save_path.clone_from(&second);
            }
        })
        .in_set(SimStep::Scripts),
    );
    let height = |app: &App| {
        let w = app.world();
        w.get::<Transform>(w.non_send::<Engine>().entities[&lift])
            .unwrap()
            .translation
            .y
    };
    verb(&mut app, "p", "living_set", json!(["valve", "yard", 1]));
    for _ in 0..3 {
        app.update();
    }
    verb(&mut app, "p", "living_save", json!([]));
    assert_eq!(height(&app), base + 1.);
    let old = app.world().resource::<Living>().world().unwrap().clone();
    let before = digest(&app);
    press(&mut app, "s");
    app.update();
    assert!(
        answer(&actor).contains("Save slot changed"),
        "{}",
        answer(&actor)
    );
    assert_eq!(lock(&old).digest(), before);
    assert_eq!(copies(&first), 1);
    assert_eq!(height(&app), base);
    assert_eq!(world(&app, |w| (w.tick(), w.state().commands)), (0, 0));
    verb(&mut app, &actor, "living_set", json!(["valve", "yard", 1]));
    assert_eq!(answer(&actor), "");
    app.update();
    app.update();
    assert_eq!(height(&app), base + 1.);
    assert_eq!(world(&app, |w| (w.tick(), w.state().commands)), (1, 1));
    drop(app);
    assert!(!dir.0.join("other.living/world-1").exists());
}

#[test]
fn material_asked_repairs_the_last_explicit_save_without_later_changes() {
    use blockloom_core::living::store::dir_for;
    let dir = Dir::new();
    let save = dir.0.join("yard.json");
    let expected = {
        let mut app = game(material_project(), Some(&save));
        verb(&mut app, "p", "living_save", json!([]));
        for key in ["valve", "dig", "heat"] {
            verb(&mut app, "p", "living_set", json!([key, "yard", 1]));
            assert_eq!(answer("p"), "");
            app.update();
        }
        for _ in 0..32 {
            app.update();
        }
        let expected = digest(&app);
        verb(&mut app, "p", "living_save", json!([]));
        verb(&mut app, "p", "living_set", json!(["return", "yard", 1]));
        app.update();
        assert_ne!(digest(&app), expected);
        expected
    };
    assert_eq!(copies(&save), 2);
    std::fs::write(dir_for(&save).join("world-2"), b"damaged").unwrap();
    let mut app = game(material_project(), Some(&save));
    app.update();
    assert!(!app.world().resource::<Living>().repaired.is_empty());
    assert_eq!(digest(&app), expected);
    world(&app, |w| {
        assert_eq!(w.state().commands, 3);
        assert!(w.material_value("bank", "heat").unwrap() > 0);
        assert!(w.material_value("bank", "water").unwrap() > 0);
        w.audit().unwrap();
    });
}

#[test]
fn material_asked_overflow_keeps_both_snapshots_without_claiming_a_repair() {
    use blockloom_core::living::store::{Store, Trouble, dir_for};
    let dir = Dir::new();
    let save = dir.0.join("yard.json");
    let folder = dir_for(&save);
    let mut app = game(material_project(), Some(&save));
    app.update();
    let first = digest(&app);
    verb(&mut app, "p", "living_save", json!([]));
    // Each valve command has a preceding event cursor. Cross 4000 lines.
    for _ in 0..21 {
        app.world_mut()
            .resource_mut::<PendingEffects>()
            .0
            .extend((0..100).map(|_| Effect::Verb {
                actor: "p".into(),
                verb: "living_set".into(),
                args: vec![json!("valve"), json!("yard"), json!(1)],
            }));
        app.update();
    }
    assert_eq!(world(&app, |w| w.state().commands), 2100);
    let second = digest(&app);
    verb(&mut app, "p", "living_save", json!([]));
    drop(app);
    assert_eq!(copies(&save), 2);
    let providers = Providers::default();
    let read = || {
        Store::open(&folder, &providers)
            .unwrap()
            .1
            .unwrap()
            .world
            .digest()
    };
    assert_eq!(read(), second);
    let latest = folder.join("world-2");
    std::fs::write(&latest, b"damaged").unwrap();
    assert!(matches!(Store::open(&folder, &providers),
        Err(Trouble::Broken(why)) if why.contains("doesn't lead")));
    std::fs::remove_file(latest).unwrap();
    std::fs::remove_file(folder.join("since-2")).unwrap();
    assert_eq!(read(), first);
}

/// A damaged save stops the living world and says so. The game goes on and
/// the files stay as they were.
#[test]
fn a_damaged_save_is_not_replaced() {
    let dir = Dir::new();
    let save = dir.0.join("game.json");
    {
        let mut app = game(project(villages()), Some(&save));
        run(&mut app, 10);
    }
    let folder = blockloom_core::living::store::dir_for(&save);
    for file in std::fs::read_dir(&folder).unwrap().flatten() {
        if file.file_name().to_string_lossy().starts_with("world-") {
            std::fs::write(file.path(), b"nonsense").unwrap();
        }
    }
    let mut app = game(project(villages()), Some(&save));
    run(&mut app, 3);
    let living = app.world().resource::<Living>();
    assert!(living.world().is_none());
    assert!(
        living.trouble.contains("left as it is"),
        "{}",
        living.trouble
    );
    assert_eq!(
        std::fs::read(folder.join("world-2")).unwrap_or_else(|_| b"nonsense".to_vec()),
        b"nonsense"
    );
    // Asking for a new one is what makes a new one.
    verb(&mut app, "p", "living_restart", json!([]));
}

/// A follower of a server never runs a world of its own.
#[test]
fn a_guest_runs_nothing() {
    use crate::server::{ClientInput, Following, ServerLink, ServerTick};
    struct Guest;
    impl ServerLink for Guest {
        fn ticks(&mut self) -> Vec<ServerTick> {
            Vec::new()
        }
        fn send(&mut self, _: ClientInput) {}
        fn editor(&mut self, _: blockloom_protocol::EditorMessage) {}
        fn is_running(&self) -> bool {
            true
        }
        fn remote(&self) -> bool {
            true
        }
        fn seat(&self) -> u8 {
            1
        }
    }
    let mut app = game(project(villages()), None);
    app.insert_resource(Following::new(Box::new(Guest)));
    run(&mut app, 5);
    assert!(app.world().resource::<Living>().world().is_none());
}

/// Rules an engine plugin adds in Rust.
#[test]
fn an_engine_plugin_adds_rules() {
    struct Tide;
    impl Provider for Tide {
        fn id(&self) -> &str {
            "sea:tide"
        }
        fn version(&self) -> u32 {
            1
        }
        fn declare(
            &self,
            _: &Value,
            touches: &mut blockloom_core::living::provider::Declared,
        ) -> Result<(), String> {
            touches.writes("tools").map(drop)
        }
        fn run(
            &self,
            _: &Value,
            call: &mut blockloom_core::living::provider::Call,
        ) -> Result<(), blockloom_core::living::tx::Refusal> {
            call.make("tools", 2, "here").map(drop)
        }
    }
    let mut value = villages();
    value["rules"] = json!([{"id": "tide", "regions": ["brook"], "provider": "sea:tide",
        "trigger": {"on": "every", "ticks": 1}}]);
    let mut app = game(project(value), None);
    app.add_living_rule(Tide);
    run(&mut app, 5);
    assert_eq!(world(&app, |w| w.state().regions[1].stock[1]), 16);
}

fn press(app: &mut App, key: &str) {
    app.world_mut()
        .non_send_mut::<Engine>()
        .fire(Event::Key(key.into()));
}

/// The sample, played: both villages go on with the player in the hills and
/// come out as they would have with nobody looking.
#[test]
fn the_two_villages_go_on_without_the_player() {
    let sample =
        blockloom_core::physics::sample::build("two-villages", "Villages", Mode::ThreeD).unwrap();
    let spec = serde_json::to_value(&sample.living).unwrap();
    let dir = Dir::new();
    let save = dir.0.join("save.json");
    let mut app = game(sample, Some(&save));
    let step = |app: &mut App, n: usize| (0..n).for_each(|_| app.update());
    step(&mut app, 120);
    assert!(on_screen(&app).iter().any(|(who, ..)| who == "mara"));
    let left = world(&app, |w| w.tick());

    press(&mut app, "m");
    step(&mut app, 120);
    let scene = app
        .world()
        .non_send::<Engine>()
        .project
        .active_scene
        .clone();
    assert_eq!(
        app.world()
            .non_send::<Engine>()
            .project
            .scenes
            .iter()
            .find(|s| s.id == scene)
            .unwrap()
            .name,
        "Hills"
    );
    assert!(on_screen(&app).is_empty(), "nobody is loaded in the hills");
    step(&mut app, 60 * 60);
    assert!(world(&app, |w| w.tick()) > left + 100);

    // Back again: the same people, wherever they got to.
    press(&mut app, "m");
    step(&mut app, 120);
    assert!(on_screen(&app).iter().any(|(who, ..)| who == "mara"));
    let ticks = world(&app, |w| w.tick());
    assert_eq!(digest(&app), alone(spec, ticks).digest());
    world(&app, |w| w.audit()).unwrap();
}

/// Everybody has something to do every `period` ticks, and there is a tick
/// each fixed step or three.
fn crowded(regions: usize, people: usize, period: usize) -> Value {
    json!({
        "enabled": true,
        "clock": {"tick_millis": 50},
        "resources": [{"id": "food"}, {"id": "goods"}],
        "kinds": [{"id": "person"}],
        "regions": (0..regions).map(|r| json!({"id": format!("r{r}"), "stock": {"food": 1000}}))
            .collect::<Vec<_>>(),
        "entities": (0..people).map(|p| json!({"id": format!("p{p}"), "kind": "person",
            "home": format!("r{}", p % regions)})).collect::<Vec<_>>(),
        "rules": [
            {"id": "start", "trigger": {"on": "every", "ticks": 1_000_000_000, "offset": 1}, "each": "person",
                "steps": [{"do": "signal", "signal": "up", "about": "them", "after": format!("1 + roll({period})")}]},
            {"id": "live", "trigger": {"on": "signal", "signal": "up"}, "steps": [
                {"do": "make", "resource": "goods", "amount": "1", "to": "them"},
                {"do": "set", "field": "mood", "of": "them", "value": "stock.food"},
                {"do": "signal", "signal": "up", "about": "them", "after": period.to_string()}]},
        ],
    })
}

/// What a living world adds to a frame, in a game that saves it, and how
/// many frames a block waits for its answer while the world is at work.
#[test]
#[ignore = "a measurement; run with --nocapture and optimized"]
fn what_a_frame_costs() {
    let frames = |app: &mut App, n: usize, ask: bool| {
        let (mut times, mut waits) = (vec![], vec![]);
        let mut asked: Option<(usize, f64)> = None;
        for frame in 0..n {
            if ask && asked.is_none() && frame % 20 == 0 {
                let before = world(app, |w| w.stock(Holder::Region(0), 0)) as f64;
                app.world_mut()
                    .resource_mut::<PendingEffects>()
                    .0
                    .push(Effect::Verb {
                        actor: "player".into(),
                        verb: "living_change".into(),
                        args: vec![json!("food"), json!("r0"), json!(1)],
                    });
                asked = Some((frame, before));
            }
            let start = Instant::now();
            app.update();
            times.push(start.elapsed().as_nanos() as f64 / 1e6);
            if let Some((since, before)) = asked
                && world(app, |w| w.stock(Holder::Region(0), 0)) as f64 > before
            {
                waits.push((frame - since) as f64);
                asked = None;
            }
        }
        times.sort_by(f64::total_cmp);
        waits.sort_by(f64::total_cmp);
        (times, waits)
    };
    let at = |list: &[f64], part: f64| {
        list.get(((list.len() as f64 * part) as usize).min(list.len().max(1) - 1))
            .copied()
            .unwrap_or(f64::NAN)
    };
    let say = |name: &str, times: &[f64], waits: &[f64]| {
        println!(
            "{name:<34} p50 {:.2} p95 {:.2} p99 {:.2} max {:.2} ms a frame, answers after {:.0} frames, p99 {:.0}",
            at(times, 0.5),
            at(times, 0.95),
            at(times, 0.99),
            at(times, 1.0),
            at(waits, 0.5),
            at(waits, 0.99),
        );
    };
    let mut idle = game(project(json!({"enabled": false})), None);
    frames(&mut idle, 120, false);
    let (times, _) = frames(&mut idle, 1200, false);
    say("no living world", &times, &[]);
    for (regions, people) in [(64, 128), (256, 2_000), (1_024, 20_000)] {
        for (due, period) in [("1%", 100), ("10%", 10), ("100%", 1)] {
            let dir = Dir::new();
            let save = dir.0.join("save.json");
            let mut app = game(project(crowded(regions, people, period)), Some(&save));
            frames(&mut app, 120, false);
            let (times, waits) = frames(&mut app, 1200, true);
            say(
                &format!("{regions} regions, {people}, {due} a tick"),
                &times,
                &waits,
            );
            let (behind, held) = world(&app, |w| (w.behind(), w.held()));
            if behind > 1 {
                println!(
                    "{:<34} {behind} ticks behind, its clock waited {held} of {}",
                    "",
                    world(&app, |w| w.clock()) + held
                );
            }
            // The frame a whole copy is taken in.
            let start = Instant::now();
            verb(&mut app, "player", "living_save", json!([]));
            let copied = start.elapsed().as_secs_f64() * 1000.0;
            println!("{:<34} {copied:.2} ms the frame it is saved in", "");
        }
    }
}
