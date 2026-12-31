//! Bodies that wear a kit. A STAND-IN wardrobe writes down every question
//! and makes up the files, so these say when 515 asks and what it does with
//! an answer. That a real kit has the answer is for [`baked`](super::baked).
use super::*;
use blockloom_core::creature::body::Occasion;
use blockloom_core::creature::recipe::{KitRef, Wears};
use blockloom_core::living::spec::RuleChanges;
use blockloom_core::living::view::{Focus, Report};
use std::sync::Mutex;

#[derive(Debug, Clone, PartialEq)]
struct Asked {
    edition: String,
    family: String,
    version: String,
    who: Option<String>,
    revision: Option<u64>,
    path: String,
    number: Option<u64>,
    slot: String,
    reflected: bool,
    size: [i64; 3],
}

/// Has the editions it is given, and every slot of them at every size.
#[derive(Default)]
struct Rack {
    editions: Vec<KitRef>,
    /// A slot and side nobody made.
    without: Option<(&'static str, bool)>,
    /// Goes into every file's name, to tell answers of two moments apart.
    stamp: Mutex<u32>,
    asked: Mutex<Vec<Asked>>,
}

impl Rack {
    fn with(editions: &[&str]) -> Self {
        Self {
            editions: editions.iter().map(|e| kit(e)).collect(),
            ..Default::default()
        }
    }

    fn take(&self) -> Vec<Asked> {
        std::mem::take(&mut self.asked.lock().unwrap())
    }
}

impl Wardrobe for Rack {
    fn wear(&self, on: &Occasion) -> Result<Visual, String> {
        self.asked.lock().unwrap().push(Asked {
            edition: on.kit.digest.clone(),
            family: on.family.into(),
            version: on.version.into(),
            who: on.who.map(Into::into),
            revision: on.revision,
            path: on.path.into(),
            number: on.number,
            slot: on.slot.into(),
            reflected: on.reflected,
            size: on.size,
        });
        if !self.editions.contains(on.kit) {
            return Err("That edition is gone: put its files back".into());
        }
        if self.without == Some((on.slot, on.reflected)) {
            return Err("Nobody made that side: bake it".into());
        }
        let (edition, stamp) = (&on.kit.digest[..1], self.stamp.lock().unwrap());
        let [wide, long, deep] = on.size;
        let side = if on.reflected { "right" } else { "left" };
        Ok(Visual::Model {
            path: format!(
                "{edition}{stamp}/{}-{side}-{wide}-{long}-{deep}.glb",
                on.slot
            ),
            tint: "#ffffff".into(),
            scale: [1.0; 3],
            animation: String::new(),
        })
    }
}

fn kit(digit: &str) -> KitRef {
    KitRef {
        family: "marsh".into(),
        profile: "Smooth".into(),
        digest: digit.repeat(64),
    }
}

/// Every part wears the slot that is called like it.
fn wearing(family: &mut Family, edition: &str) {
    family.recipe.kit = Some(kit(edition));
    for part in &mut family.recipe.parts {
        part.wears = Some(Wears {
            slot: part.id.clone(),
            function: "Support".into(),
        });
    }
}

fn play(project: Project, save: Option<&Path>, rack: &Arc<Rack>) -> App {
    let (_sender, incoming) = std::sync::mpsc::channel();
    let mut engine = Engine::new(incoming, Mode::ThreeD);
    engine.vm.load(&project);
    engine.project = project;
    if let Some(save) = save {
        engine.save_path = save.to_path_buf();
    }
    let mut app = headless(engine, Mode::ThreeD, true);
    app.world_mut().resource_mut::<Living>().dress(rack.clone());
    app.update();
    app
}

pub(super) fn look(app: &App, actor: &str) -> Visual {
    let engine = app.world().non_send::<Engine>();
    engine.actor(actor).unwrap().visual().unwrap().clone()
}

pub(super) fn file(app: &App, actor: &str) -> String {
    match look(app, actor) {
        Visual::Model { path, .. } => path,
        other => panic!("{actor} is plain: {other:?}"),
    }
}

/// What everybody on screen looks like, by who and by path.
pub(super) fn wardrobe(app: &App) -> BTreeMap<(u32, String), Visual> {
    let all = shown(app).into_iter();
    all.flat_map(|one| one.actors.into_iter().map(move |(p, a)| ((one.who, p), a)))
        .map(|(key, actor)| (key, look(app, &actor)))
        .collect()
}

/// The solids physics has, by who and by path: of the actor itself, or of
/// what hangs on it.
pub(super) fn solids(app: &mut App) -> BTreeMap<(u32, String), Vec<String>> {
    let all = shown(app);
    let mut found = app.world_mut().query::<(Entity, &rp::Collider)>();
    let shapes: Vec<(Entity, String)> = (found.iter(app.world()))
        .map(|(e, c)| (e, format!("{:?}", c.raw.compute_local_aabb())))
        .collect();
    let world = app.world();
    let engine = world.non_send::<Engine>();
    let mut out = BTreeMap::new();
    for one in all {
        for (path, actor) in one.actors {
            let own = engine.entities[&actor];
            let of = |e: &Entity| *e == own || world.get::<ChildOf>(*e).map(|c| c.0) == Some(own);
            let has = shapes.iter().filter(|(e, _)| of(e));
            let mut has: Vec<String> = has.map(|(_, shape)| shape.clone()).collect();
            has.sort();
            out.insert((one.who, path), has);
        }
    }
    out
}

pub(super) fn steps(app: &App, who: &str, steps: Value) {
    world(app, |w| {
        said(&w.ask(CommandSpec {
            from: "test".into(),
            region: "glade".into(),
            who: who.into(),
            steps: serde_json::from_value(steps).unwrap(),
            ..Default::default()
        }))
    })
    .unwrap();
}

pub(super) fn people(app: &App) -> usize {
    world(app, |w| w.state().entities.len())
}

pub(super) fn number(app: &App, who: u32, path: &str) -> (u64, u64) {
    world(app, |w| {
        let creature = &w.creatures().unwrap().all[&who];
        (creature.part(path).unwrap().number, creature.revision)
    })
}

pub(super) fn report(app: &App, who: &str) -> Report {
    let living = app.world().resource::<Living>();
    let open = living.open.as_ref().unwrap();
    let mut world = lock(&open.world);
    let mut report = world.report(&Focus {
        person: who.into(),
        ..Default::default()
    });
    open.bodies.tell(&world, &mut report);
    report
}

/// Nobody goes anywhere, so nothing depends on where they are.
pub(super) fn still(family: &mut Family) {
    family.recipe.mind.moods.clear();
}

#[test]
fn a_birth_on_trial_is_dressed_once_and_kept() {
    let rack = Arc::new(Rack::with(&["a"]));
    let family = family(Starter::Reed, |f| {
        f.body = BodyNeed::Real;
        f.recipe.breeding.rest = 0;
        still(f);
        wearing(f, "a");
    });
    let version = family.recipe.digest();
    let mut app = play(meadow(family, json!([])), None, &rack);
    wait(&mut app, 1.0);
    assert!(!rack.take().is_empty());
    steps(&app, "mossback_1", json!([{"do": "breed"}]));
    let mut asked = Vec::new();
    let mut on_trial = None;
    for _ in 0..60 {
        app.update();
        if people(&app) > 1 {
            break;
        }
        asked.extend(rack.take());
        let living = app.world().resource::<Living>();
        let trials = &living.open.as_ref().unwrap().bodies.trials;
        if let Some(trial) = trials.values().next() {
            assert!(matches!(trial.of, Of::Birth(_)));
            on_trial = Some((trial.actors[0].clone(), file(&app, &trial.actors[0])));
        }
    }
    assert_eq!(people(&app), 2);
    let [one] = &asked[..] else {
        panic!("{asked:?}")
    };
    assert_eq!(
        *one,
        Asked {
            edition: "a".repeat(64),
            family: "mossback".into(),
            version,
            who: None,
            revision: None,
            path: String::new(),
            number: None,
            slot: one.slot.clone(),
            reflected: false,
            size: [420; 3],
        }
    );
    let (actor, worn) = on_trial.unwrap();
    assert_eq!(actor_of(&shown(&app)[1], ""), actor);
    for _ in 0..180 {
        app.update();
    }
    assert_eq!(rack.take(), [], "nothing is asked again");
    assert_eq!(actor_of(&shown(&app)[1], ""), actor);
    assert_eq!(file(&app, &actor), worn);
    // What is on screen has the number the world gave it.
    let living = app.world().resource::<Living>();
    let stand = &living.open.as_ref().unwrap().bodies.all[&1];
    assert_eq!(stand.pieces[""].number, number(&app, 1, "").0);
}

#[test]
fn a_part_on_trial_has_an_owner_and_no_number() {
    let rack = Arc::new(Rack::with(&["a"]));
    let family = family(Starter::Crawler, |f| {
        f.body = BodyNeed::Real;
        f.recipe.breeding.rest = 0;
        still(f);
        wearing(f, "a");
    });
    let mut app = play(meadow(family, json!([])), None, &rack);
    wait(&mut app, 1.0);
    steps(&app, "mossback_1", json!([{"do": "breed"}]));
    wait(&mut app, 1.0);
    assert_eq!(people(&app), 2);
    let (mut lifted, mut grown) = (0, 0);
    let mut all = rack.take();
    for _ in 0..8 {
        steps(
            &app,
            "mossback_2",
            json!([
                {"do": "move", "resource": "nectar", "amount": "20", "to": "them"},
                {"do": "move", "resource": "shell", "amount": "2", "to": "them"},
                {"do": "grow"},
            ]),
        );
        let revision = number(&app, 1, "").1;
        let mut seen = false;
        for _ in 0..60 {
            app.update();
            let trial = {
                let living = app.world().resource::<Living>();
                let trials = &living.open.as_ref().unwrap().bodies.trials;
                trials.values().next().map(|trial| match &trial.of {
                    Of::Part { path, .. } => (path.clone(), false),
                    Of::Lift { path, .. } => (path.clone(), true),
                    Of::Birth(_) => panic!("nobody is born"),
                })
            };
            let asked = rack.take();
            if let Some((path, lifts)) = trial.filter(|_| !seen) {
                seen = true;
                let (new, old): (Vec<_>, Vec<_>) = asked.iter().partition(|a| a.path == path);
                let [new] = &new[..] else { panic!("{asked:?}") };
                assert_eq!(new.who.as_deref(), Some("mossback_2"));
                assert_eq!((new.revision, new.number), (Some(revision), None));
                if lifts {
                    // The whole body is put together anew, and the parts it
                    // has keep their numbers.
                    assert_eq!(old.len(), shown_parts(&app, 1));
                    for part in old {
                        assert_eq!(part.number, Some(number(&app, 1, &part.path).0));
                    }
                    lifted += 1;
                } else {
                    assert!(old.is_empty(), "{old:?}");
                    grown += 1;
                }
            } else {
                // Once it is let in nothing is asked again.
                assert_eq!(asked, []);
            }
            all.extend(asked);
        }
        assert!(seen);
        sound(&app, &shown(&app)[1]);
    }
    assert!(lifted > 0 && grown > 0, "{lifted} lifted, {grown} grown");
    assert!(all.iter().all(|a| a.number != Some(0)));
}

fn shown_parts(app: &App, who: u32) -> usize {
    world(app, |w| w.creatures().unwrap().all[&who].parts.len())
}

#[test]
fn a_regrown_foot_is_asked_for_and_the_others_are_not() {
    let rack = Arc::new(Rack::with(&["a"]));
    let family = family(Starter::Crawler, |f| {
        still(f);
        wearing(f, "a");
    });
    let mut app = play(meadow(family, json!([])), None, &rack);
    wait(&mut app, 1.0);
    let before = shown(&app).remove(0);
    let first = rack.take();
    assert_eq!(first.len(), before.actors.len(), "each part once");
    let old = number(&app, 0, "leg.0r/foot.0");
    ask(
        &app,
        json!([{"do": "hurt", "part": "leg.0r", "amount": "99"}]),
    )
    .unwrap();
    wait(&mut app, 0.5);
    assert_eq!(rack.take(), [], "a loss needs no look");
    ask(&app, json!([{"do": "mend"}])).unwrap();
    ask(&app, json!([{"do": "mend"}])).unwrap();
    wait(&mut app, 2.0);
    let asked = rack.take();
    let mut paths: Vec<&str> = asked.iter().map(|a| a.path.as_str()).collect();
    paths.sort_unstable();
    assert_eq!(paths, ["leg.0r", "leg.0r/foot.0"]);
    for one in &asked {
        let (new, revision) = number(&app, 0, &one.path);
        assert_eq!(one.number, Some(new));
        assert_eq!(one.revision, Some(revision));
        assert_eq!(one.who.as_deref(), Some("mossback_1"));
        assert!(one.reflected);
    }
    let new = number(&app, 0, "leg.0r/foot.0");
    assert!(new.0 > old.0 && new.1 > old.1);
    let after = shown(&app).remove(0);
    for (path, actor) in &before.actors {
        let same = actor_of(&after, path) == *actor;
        assert_eq!(same, !path.starts_with("leg.0r"), "{path}");
    }
    sound(&app, &after);
}

/// A foot is tried, the body changes under it, and another foot grows. What
/// was made for the first is never seen on the second.
#[test]
fn a_look_made_for_a_foot_that_never_was_is_not_worn_by_the_next() {
    let rack = Arc::new(Rack::with(&["a"]));
    let family = family(Starter::Crawler, |f| {
        f.body = BodyNeed::Real;
        still(f);
        wearing(f, "a");
    });
    let mut app = play(meadow(family, json!([])), None, &rack);
    wait(&mut app, 1.0);
    let hurt = |app: &App, part: &str| {
        ask(app, json!([{"do": "hurt", "part": part, "amount": "99"}])).unwrap();
    };
    hurt(&app, "leg.0r/foot.0");
    wait(&mut app, 0.5);
    rack.take();
    ask(&app, json!([{"do": "mend"}])).unwrap();
    app.update();
    let stale = {
        let living = app.world().resource::<Living>();
        let trials = &living.open.as_ref().unwrap().bodies.trials;
        trials.values().next().expect("it is tried").actors[0].clone()
    };
    let first = rack.take().remove(0);
    assert_eq!(first.path, "leg.0r/foot.0");
    assert!(file(&app, &stale).starts_with("a0/"));

    // The leg it hangs on goes before physics is asked about it.
    *rack.stamp.lock().unwrap() = 1;
    hurt(&app, "leg.0r");
    wait(&mut app, 1.0);
    let engine = app.world().non_send::<Engine>();
    assert!(!engine.entities.contains_key(&stale), "it was taken down");
    assert!(shown(&app)[0].actors.iter().all(|(_, a)| *a != stale));
    let mut again = Vec::new();
    for _ in 0..4 {
        let _ = ask(&app, json!([{"do": "mend"}]));
        wait(&mut app, 1.0);
        again.extend(rack.take());
    }
    let after = shown(&app).remove(0);
    let foot = actor_of(&after, "leg.0r/foot.0");
    assert_ne!(foot, stale);
    assert!(
        file(&app, &foot).starts_with("a1/"),
        "{}",
        file(&app, &foot)
    );
    assert!(file(&app, &actor_of(&after, "leg.0l/foot.0")).starts_with("a0/"));
    let next = again.iter().find(|a| a.path == "leg.0r/foot.0").unwrap();
    assert!(next.revision > first.revision);
    sound(&app, &after);
}

#[test]
fn an_old_save_asks_for_its_own_edition() {
    let dir = tempfile::tempdir().unwrap();
    let save = dir.path().join("slot.json");
    let project = |edition: &str| {
        let family = family(Starter::Crawler, |f| {
            f.recipe.breeding.rest = 0;
            f.recipe.breeding.change = 0;
            still(f);
            wearing(f, edition);
        });
        let mut project = meadow(family, json!([]));
        project.living.changes = RuleChanges::Adopt;
        project
    };
    let both = Arc::new(Rack::with(&["a", "b"]));
    let mut app = play(project("a"), Some(&save), &both);
    wait(&mut app, 1.0);
    let was = wardrobe(&app);
    drop(app);
    both.take();

    let mut app = play(project("b"), Some(&save), &both);
    wait(&mut app, 1.0);
    let editions = |asked: Vec<Asked>, who: &str| -> std::collections::BTreeSet<String> {
        let of = asked.iter().filter(|a| a.who.as_deref() == Some(who));
        of.map(|a| a.edition[..1].to_string()).collect()
    };
    let only = |edition: &str| std::collections::BTreeSet::from([edition.to_string()]);
    assert_eq!(editions(both.take(), "mossback_1"), only("a"));
    assert_eq!(wardrobe(&app), was, "the same looks as before the save");
    steps(&app, "mossback_1", json!([{"do": "breed"}]));
    wait(&mut app, 1.0);
    assert_eq!(editions(both.take(), "mossback_2"), only("a"));
    world(&app, |w| {
        said(&w.ask(CommandSpec {
            from: "test".into(),
            region: "glade".into(),
            steps: serde_json::from_value(json!([{"do": "hatch", "family": "mossback"}])).unwrap(),
            ..Default::default()
        }))
    })
    .unwrap();
    wait(&mut app, 1.0);
    assert_eq!(editions(both.take(), "mossback_3"), only("b"));
    steps(&app, "mossback_1", json!([{"do": "remodel"}]));
    wait(&mut app, 1.0);
    let asked = both.take();
    assert_eq!(asked.len(), shown_parts(&app, 0), "every part, once");
    assert_eq!(editions(asked, "mossback_1"), only("b"));
    drop(app);

    // Its own edition is gone and a newer one is there. Whoever was made
    // with the old one is plain, and says so.
    let newer = Arc::new(Rack::with(&["b"]));
    let mut app = play(project("b"), Some(&save), &newer);
    wait(&mut app, 1.0);
    for ((who, path), look) in wardrobe(&app) {
        match look {
            Visual::Model { path, .. } if who != 1 => assert!(path.starts_with('b')),
            Visual::Model { .. } => panic!("{path} of the old version wears a new edition"),
            _ => assert_eq!(who, 1, "{path}"),
        }
    }
    for one in shown(&app) {
        assert!(one.sound, "{one:?}");
    }
    let report = report(&app, "mossback_2");
    let young = report.person.unwrap().creature.unwrap();
    assert!((young.parts.iter()).all(|p| (p.number > 0) == p.plain.contains("edition is gone")));
}

/// A saved game of before there were kits opens under a family that has one
/// now, and only newcomers wear it.
#[test]
fn a_save_from_before_kits_goes_on_plain() {
    let dir = tempfile::tempdir().unwrap();
    let save = dir.path().join("slot.json");
    let project = |change: fn(&mut Family)| {
        let mut project = meadow(family(Starter::Crawler, change), json!([]));
        project.living.changes = RuleChanges::Adopt;
        project
    };
    let mut app = game(project(still), Some(&save));
    wait(&mut app, 1.0);
    let was = wardrobe(&app);
    drop(app);
    let rack = Arc::new(Rack::with(&["a"]));
    let dressed = |f: &mut Family| {
        still(f);
        wearing(f, "a");
    };
    let mut app = play(project(dressed), Some(&save), &rack);
    wait(&mut app, 1.0);
    assert_eq!(rack.take(), []);
    assert_eq!(wardrobe(&app), was);
    steps(&app, "mossback_1", json!([{"do": "remodel"}]));
    wait(&mut app, 1.0);
    assert_eq!(rack.take().len(), shown_parts(&app, 0));
}

#[test]
fn a_look_that_fails_costs_one_picture() {
    let live = |app: &mut App| {
        wait(app, 1.0);
        ask(
            app,
            json!([{"do": "hurt", "part": "leg.0l", "amount": "99"}]),
        )
        .unwrap();
        wait(app, 1.0);
        ask(app, json!([{"do": "mend"}])).unwrap();
        ask(app, json!([{"do": "mend"}])).unwrap();
        wait(app, 1.0);
        steps(app, "mossback_1", json!([{"do": "breed"}]));
        wait(app, 1.0);
    };
    let of = |edition: Option<&str>| {
        let family = family(Starter::Crawler, |f| {
            f.recipe.breeding.rest = 0;
            still(f);
            if let Some(edition) = edition {
                wearing(f, edition);
            }
        });
        meadow(family, json!([]))
    };
    let mut bare = game(of(None), None);
    live(&mut bare);
    let rack = Arc::new(Rack {
        without: Some(("foot", true)),
        ..Rack::with(&["a"])
    });
    let mut app = play(of(Some("a")), None, &rack);
    live(&mut app);

    for one in shown(&app) {
        assert!(one.sound, "{one:?}");
    }
    let (plain, worn) = (wardrobe(&bare), wardrobe(&app));
    assert_eq!(plain.len(), worn.len());
    for (key, look) in &worn {
        let is_foot = key.1.ends_with("foot.0");
        if is_foot && !matches!(look, Visual::Model { .. }) {
            assert!(key.1.contains('r'), "{key:?}");
            assert_eq!(look, &plain[key], "its own plain solid");
        } else {
            assert!(matches!(look, Visual::Model { .. }), "{key:?}");
        }
    }
    assert!(worn.values().any(|l| !matches!(l, Visual::Model { .. })));

    // Looks change nothing about who lives and what physics has.
    let saved = |app: &App| {
        world(app, |w| {
            let all: Vec<Value> = (w.creatures().unwrap().all.values())
                .map(|c| serde_json::to_value(c).unwrap())
                .collect();
            (all, w.state().entities.clone())
        })
    };
    assert_eq!(saved(&app), saved(&bare));
    let physics = solids(&mut app);
    assert!(physics.values().all(|has| has.len() == 1), "{physics:?}");
    assert_eq!(physics, solids(&mut bare));

    // Told once for the slot, and by every part that it is about.
    let report = report(&app, "mossback_1");
    assert_eq!(
        report.families[0].plain,
        ["foot: Nobody made that side: bake it"]
    );
    let living = app.world().resource::<Living>();
    assert_eq!(living.open.as_ref().unwrap().bodies.told.len(), 1);
    for part in report.person.unwrap().creature.unwrap().parts {
        let model = matches!(
            worn.get(&(0, part.path.clone())),
            Some(Visual::Model { .. })
        );
        assert_eq!(part.plain.is_empty(), model, "{part:?}");
    }
}

#[test]
fn coming_back_looks_the_same() {
    let rack = Arc::new(Rack::with(&["a"]));
    let family = family(Starter::Crawler, |f| {
        f.starts[0].count = 3;
        still(f);
        wearing(f, "a");
    });
    let mut app = play(meadow(family, json!([])), None, &rack);
    wait(&mut app, 1.0);
    let was = wardrobe(&app);
    assert!(was.values().all(|l| matches!(l, Visual::Model { .. })));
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
    go(&mut app, [0.0, 6.0, 12.0]);
    assert_eq!(wardrobe(&app), was);
}

/// A project that was never saved has no files to look in. It plays all the
/// same, plain, and says why.
#[test]
fn without_a_folder_a_kit_is_only_a_reason() {
    let family = family(Starter::Crawler, |f| wearing(f, "a"));
    let mut app = game(meadow(family, json!([])), None);
    wait(&mut app, 2.0);
    let one = shown(&app).remove(0);
    sound(&app, &one);
    assert!((wardrobe(&app).values()).all(|l| !matches!(l, Visual::Model { .. })));
    let plain = &report(&app, "").families[0].plain;
    assert!(plain[0].contains("save it first"), "{plain:?}");
}
