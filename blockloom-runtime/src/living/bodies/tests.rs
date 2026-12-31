pub(crate) mod baked;
mod dressed;

use super::*;
use crate::simulation::headless;
use blockloom_core::creature::recipe::{BodyNeed, CreatureSpec, Family, Founders};
use blockloom_core::creature::starters::{Starter, Stuff};
use blockloom_core::living::spec::LivingSpec;
use blockloom_core::project::Project;
use blockloom_core::value::Evaluated;
use serde_json::{Value, json};
use std::path::Path;

fn watcher() -> Visual {
    Visual::Sphere {
        color: "#FFFFFF".into(),
        radius: 0.1,
    }
}

fn slab(name: &str, lo: [f32; 3], hi: [f32; 3]) -> Actor {
    let (lo, hi) = (Vec3::from(lo), Vec3::from(hi));
    let mut actor = Actor::new(
        name,
        Visual::Cuboid {
            color: "#888888".into(),
            size: (hi - lo).to_array(),
        },
    );
    actor.components.placement_mut().position = ((lo + hi) / 2.0).to_array();
    actor.components.insert(ActorComponent::Collider {
        collider: ColliderSpec::new(ColliderShape::Box {
            size: (hi - lo).to_array(),
        }),
    });
    actor
}

fn family(starter: Starter, change: impl FnOnce(&mut Family)) -> Family {
    let mut family = starter.family("mossback", "mossback", &Stuff::default());
    family.starts = vec![Founders {
        id: "first".into(),
        region: "glade".into(),
        stock: [("nectar".to_string(), 400), ("shell".to_string(), 50)].into(),
        grown: 99,
        ..Default::default()
    }];
    change(&mut family);
    family
}

/// A floor with one region over it and another far away.
fn meadow(family: Family, rules: Value) -> Project {
    blockloom_core::init();
    let mut project = Project::starter("meadow", Mode::ThreeD);
    let mut player = Actor::new("Player", watcher());
    player.components.insert(
        blockloom_core::registry::default_component("Camera", Mode::ThreeD).expect("a camera"),
    );
    player.components.placement_mut().position = [0.0, 6.0, 12.0];
    project.actors = vec![
        player,
        slab("Floor", [-20.0, -1.0, -20.0], [20.0, 0.0, 20.0]),
    ];
    let mut spec: LivingSpec = serde_json::from_value(json!({
        "enabled": true,
        "clock": {"tick_millis": 250, "seed": 5},
        "resources": [{"id": "nectar"}, {"id": "shell"}],
        "kinds": [{"id": "mossback"}],
        "regions": [
            {"id": "glade", "stock": {"nectar": 500, "shell": 200}, "fields": {"light": 50},
             "center": [0, 0, 0], "radius": 30, "spread": 2},
            {"id": "cave", "center": [500, 0, 0], "radius": 30, "spread": 2},
        ],
        "rules": rules,
    }))
    .unwrap();
    spec.creatures = Some(Box::new(CreatureSpec {
        families: vec![family],
        ..Default::default()
    }));
    project.living = spec;
    project.physics.stamp();
    project
}

fn game(project: Project, save: Option<&Path>) -> App {
    let (_sender, incoming) = std::sync::mpsc::channel();
    let mut engine = Engine::new(incoming, Mode::ThreeD);
    engine.vm.load(&project);
    engine.project = project;
    if let Some(save) = save {
        engine.save_path = save.to_path_buf();
    }
    let mut app = headless(engine, Mode::ThreeD, true);
    app.update();
    app
}

fn wait(app: &mut App, seconds: f32) {
    for _ in 0..(seconds * 60.0) as usize {
        app.update();
    }
}

fn world<R>(app: &App, f: impl FnOnce(&mut LivingWorld) -> R) -> R {
    let living = app.world().resource::<Living>();
    f(&mut lock(living.world().expect("it runs")))
}

fn ask(app: &App, steps: Value) -> Result<(), String> {
    world(app, |w| {
        said(&w.ask(CommandSpec {
            from: "test".into(),
            region: "glade".into(),
            who: "mossback_1".into(),
            steps: serde_json::from_value(steps).unwrap(),
            ..Default::default()
        }))
    })
}

fn shown(app: &App) -> Vec<Shown> {
    let living = app.world().resource::<Living>();
    living.open.as_ref().unwrap().bodies.shown()
}

fn at(app: &App, actor: &str) -> Vec3 {
    let entity = app.world().non_send::<Engine>().entities[actor];
    app.world().get::<Transform>(entity).unwrap().translation
}

fn actor_of(shown: &Shown, path: &str) -> String {
    let found = shown.actors.iter().find(|(p, _)| p == path);
    found
        .unwrap_or_else(|| panic!("no {path} in {shown:?}"))
        .1
        .clone()
}

/// Everything a body should be: whole, held together, and near the ground.
fn sound(app: &App, one: &Shown) {
    assert!(one.sound, "{one:?}");
    let parts = world(app, |w| w.creatures().unwrap().all[&one.who].parts.len());
    assert_eq!(one.actors.len(), parts);
    let root = at(app, &actor_of(one, ""));
    assert!((0.05..3.0).contains(&root.y), "it is at {root}");
    for (path, actor) in &one.actors {
        let off = (at(app, actor) - root).length();
        assert!(off < 3.5, "{path} is {off} m away");
    }
}

#[test]
fn every_starter_stands_and_really_walks() {
    for starter in Starter::ALL {
        let mut app = game(meadow(family(starter, |_| {}), json!([])), None);
        wait(&mut app, 1.0);
        let all = shown(&app);
        assert_eq!(all.len(), 1, "{starter:?}");
        sound(&app, &all[0]);
        let root = actor_of(&all[0], "");
        let (mut far, mut was) = (0.0f32, at(&app, &root));
        for _ in 0..24 {
            wait(&mut app, 0.5);
            let now = at(&app, &root);
            far += (now - was).with_y(0.0).length();
            was = now;
            let gone = shown(&app);
            for (path, actor) in &gone[0].actors {
                let p = at(&app, actor);
                assert!(
                    p.is_finite() && p.y > -0.5 && p.y < 4.0,
                    "{starter:?} {path} is at {p}"
                );
            }
        }
        assert!(far > 1.5, "{starter:?} went {far} m");
        let all = shown(&app);
        sound(&app, &all[0]);
        // What it says it walked is what it did.
        assert!(
            (all[0].walked - far).abs() < far * 0.4,
            "{} {far}",
            all[0].walked
        );
    }
}

#[test]
fn a_leg_that_is_hit_falls_off_and_another_grows_back() {
    let mut app = game(meadow(family(Starter::Crawler, |_| {}), json!([])), None);
    wait(&mut app, 1.0);
    let before = shown(&app).remove(0);
    let (leg, foot) = (
        actor_of(&before, "leg.0l"),
        actor_of(&before, "leg.0l/foot.0"),
    );
    // Blocks may ask about somebody by the actor they see.
    let asks = |what: &str| {
        let words = [what, &before.actors[0].1].map(|t| Evaluated::Text(t.into()));
        sense::read_field("", &words).unwrap()
    };
    assert_eq!(asks("grown"), Evaluated::Number(100.0));
    assert_eq!(asks("parts"), Evaluated::Number(before.actors.len() as f64));
    // By the actor that was hit, as a block would.
    app.world_mut()
        .resource_mut::<PendingEffects>()
        .0
        .push(Effect::Verb {
            actor: before.actors[0].1.clone(),
            verb: "living_hurt".into(),
            args: vec![json!(leg), json!("any"), json!(99)],
        });
    wait(&mut app, 0.5);
    let after = shown(&app).remove(0);
    assert_eq!(after.actors.len(), before.actors.len() - 2);
    // It lies there for a while, and holds onto nothing.
    let engine = app.world().non_send::<Engine>();
    assert!(engine.entities.contains_key(&leg) && engine.entities.contains_key(&foot));
    let held = app.world().resource::<Constraints>();
    assert!(held.held(&leg, JOINT).is_none_or(|h| h.broken));
    assert!(held.held(&foot, JOINT).is_some_and(|h| !h.broken));
    sound(&app, &after);
    assert_eq!(world(&app, |w| w.creatures().unwrap().remains.len()), 1);

    ask(
        &app,
        json!([{"do": "mend"}, {"do": "salvage", "heaps": "9"}]),
    )
    .unwrap();
    ask(&app, json!([{"do": "mend"}])).unwrap();
    wait(&mut app, 3.0);
    let whole = shown(&app).remove(0);
    assert_eq!(whole.actors.len(), before.actors.len(), "{whole:?}");
    sound(&app, &whole);
    assert_ne!(actor_of(&whole, "leg.0l"), leg);
    let engine = app.world().non_send::<Engine>();
    assert!(
        !engine.entities.contains_key(&leg),
        "what was taken up is gone"
    );
}

#[test]
fn a_real_family_is_born_only_where_there_is_room() {
    let real = |f: &mut Family| {
        f.body = BodyNeed::Real;
        f.recipe.breeding.rest = 0;
    };
    // Boxed in on every side, right at its own width.
    let mut project = meadow(family(Starter::Reed, real), json!([]));
    for (name, lo, hi) in [
        ("North", [-3.0, 0.0, -3.0], [3.0, 3.0, -0.8]),
        ("South", [-3.0, 0.0, 0.8], [3.0, 3.0, 3.0]),
        ("West", [-3.0, 0.0, -0.8], [-0.8, 3.0, 0.8]),
        ("East", [0.8, 0.0, -0.8], [3.0, 3.0, 0.8]),
    ] {
        project.actors.push(slab(name, lo, hi));
    }
    project.living.regions[0].spread = 0.0;
    project.living.creatures.as_mut().unwrap().families[0]
        .recipe
        .mind
        .moods
        .clear();
    let mut app = game(project, None);
    wait(&mut app, 1.0);
    let alive = |app: &App| world(app, |w| w.state().entities.len());
    let first = shown(&app);
    assert!(first[0].sound, "{first:?}");
    ask(&app, json!([{"do": "breed"}])).unwrap();
    let stock = world(&app, |w| w.state().entities[0].stock.clone());
    wait(&mut app, 1.0);
    assert_eq!(alive(&app), 1, "nobody is born into a wall");
    world(&app, |w| {
        assert!(w.creatures().unwrap().wants.is_empty());
        assert_eq!(w.state().entities[0].stock, stock, "and nothing is paid");
        w.audit().unwrap();
    });
    // Nothing that was built to try it out is left over.
    let count = app.world().non_send::<Engine>().entities.len();
    assert_eq!(count, 6 + shown(&app)[0].actors.len());

    // The same family in the open.
    let mut app = game(meadow(family(Starter::Reed, real), json!([])), None);
    wait(&mut app, 1.0);
    ask(&app, json!([{"do": "breed"}])).unwrap();
    assert_eq!(alive(&app), 1);
    wait(&mut app, 1.0);
    assert_eq!(alive(&app), 2);
    let all = shown(&app);
    assert_eq!(all.len(), 2);
    let young = &all[1];
    assert!(young.sound && young.actors.len() == 1, "{young:?}");
    // It grows part by part, each only once it holds.
    for more in 0..3 {
        world(&app, |w| {
            said(
                &w.ask(CommandSpec {
                    from: "test".into(),
                    region: "glade".into(),
                    who: "mossback_2".into(),
                    steps: serde_json::from_value(json!([
                        {"do": "move", "resource": "nectar", "amount": "20", "to": "them"},
                        {"do": "move", "resource": "shell", "amount": "2", "to": "them"},
                        {"do": "grow"},
                    ]))
                    .unwrap(),
                    ..Default::default()
                }),
            )
            .unwrap();
        });
        wait(&mut app, 1.0);
        let all = shown(&app);
        assert_eq!(all[1].actors.len(), 2 + more, "{:?}", all[1]);
        sound(&app, &all[1]);
    }
}

#[test]
fn a_saved_creature_comes_back_as_itself() {
    let dir = tempfile::tempdir().unwrap();
    let save = dir.path().join("slot.json");
    let project = meadow(family(Starter::Strider, |_| {}), json!([]));
    let mut app = game(project.clone(), Some(&save));
    wait(&mut app, 1.0);
    let whole = shown(&app)[0].actors.len();
    ask(
        &app,
        json!([{"do": "hurt", "part": "leg.1r", "amount": "99"}]),
    )
    .unwrap();
    wait(&mut app, 2.0);
    let before = world(&app, |w| w.creatures().unwrap().all.clone());
    drop(app);

    let mut app = game(project, Some(&save));
    wait(&mut app, 1.0);
    assert_eq!(world(&app, |w| w.creatures().unwrap().all.clone()), before);
    let one = shown(&app).remove(0);
    assert_eq!(one.actors.len(), whole - 3);
    sound(&app, &one);
}

#[test]
fn bodies_come_and_go_with_whoever_looks() {
    let mut app = game(
        meadow(
            family(Starter::Crawler, |f| {
                f.starts[0].count = 3;
            }),
            json!([]),
        ),
        None,
    );
    wait(&mut app, 1.0);
    let all = shown(&app);
    assert_eq!(all.iter().filter(|s| s.sound).count(), 3, "{all:?}");
    let player = app.world().non_send::<Engine>().project.actors[0]
        .id
        .clone();
    let go = |app: &mut App, to: [f32; 3]| {
        app.world_mut()
            .resource_mut::<PendingEffects>()
            .0
            .push(Effect::GoTo {
                actor: player.clone(),
                position: to,
            });
        wait(app, 2.0);
    };
    go(&mut app, [900.0, 3.0, 0.0]);
    assert!(shown(&app).is_empty());
    let engine = app.world().non_send::<Engine>();
    assert_eq!(engine.entities.len(), 2, "nothing of them stays behind");
    assert!(engine.spawned.is_empty());
    go(&mut app, [0.0, 6.0, 12.0]);
    assert_eq!(shown(&app).iter().filter(|s| s.sound).count(), 3);

    // Somebody's leg is deleted by the game. The world still has it, so it
    // is there again.
    let one = shown(&app).remove(0);
    let leg = actor_of(&one, "leg.0r");
    app.world_mut()
        .resource_mut::<PendingEffects>()
        .0
        .push(Effect::DeleteActor { actor: leg.clone() });
    wait(&mut app, 1.5);
    let again = shown(&app).remove(0);
    assert_eq!(again.actors.len(), one.actors.len());
    sound(&app, &again);
}

#[test]
fn a_mind_goes_where_there_is_food_and_the_world_hears_of_it() {
    let mut project = meadow(
        family(Starter::Strider, |f| {
            f.starts[0].stock.insert("nectar".into(), 20);
            f.starts[0].stock.insert("shell".into(), 9);
            f.starts[0].grown = 99;
        }),
        json!([{"id": "feed", "trigger": {"on": "signal", "signal": "feed"},
                "steps": [{"do": "move", "resource": "nectar", "amount": "100", "to": "them"}]}]),
    );
    let mut feeder = slab("Feeder", [6.0, 0.0, 6.0], [6.4, 0.6, 6.4]);
    feeder.components.placement_mut().position = [7.0, 0.3, 7.0];
    project.actors.push(feeder);
    let mut app = game(project, None);
    wait(&mut app, 1.0);
    let had = world(&app, |w| w.state().entities[0].stock.clone());
    let root = actor_of(&shown(&app)[0], "");
    let mut moods = std::collections::BTreeSet::new();
    let mut nearest = f32::INFINITY;
    for _ in 0..60 {
        wait(&mut app, 0.5);
        moods.insert(shown(&app)[0].mood.clone());
        nearest = nearest.min(
            (at(&app, &root) - Vec3::new(7.0, 0.0, 7.0))
                .with_y(0.0)
                .length(),
        );
        if world(&app, |w| w.state().entities[0].stock.clone()) != had {
            break;
        }
    }
    assert!(moods.contains("forage"), "{moods:?}");
    assert_ne!(
        world(&app, |w| w.state().entities[0].stock.clone()),
        had,
        "it got {nearest} m near and went {moods:?}"
    );
    assert!(nearest < 2.0, "it ate from {nearest} m away");
}

#[test]
fn every_starter_and_many_of_its_kin_hold_up_when_they_are_tried() {
    for starter in Starter::ALL {
        let family = family(starter, |_| {});
        let tried = trial::play(&family.recipe).unwrap();
        assert!(tried.ok, "{starter:?}: {tried:?}");
        assert_eq!(tried.regrew, Some(true));
        let wish = blockloom_core::creature::propose::Wish {
            count: 3,
            seed: 11,
            ..Default::default()
        };
        let found = blockloom_core::creature::propose::propose(&family.recipe, &wish).unwrap();
        for offer in found.offers {
            let mut recipe = family.recipe.clone();
            for (gene, value) in recipe.genes.iter_mut().zip(&offer.genes) {
                gene.value = *value;
            }
            let tried = trial::play(&recipe).unwrap();
            assert!(tried.ok, "{starter:?} {:?}: {tried:?}", offer.genes);
        }
    }
}
