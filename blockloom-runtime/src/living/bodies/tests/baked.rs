//! Bodies that wear a real kit: painted, baked and read from the project's own files.
//! `dressed` has the finer questions, with looks it makes up.
use super::dressed::*;
use super::*;
use blockloom_core::creature::recipe::{KitRef, Wears};
use blockloom_core::creature_kit::surface::{SheetSlot, Template, load};
use blockloom_core::creature_kit::{Function, Profile};
use blockloom_core::living::spec::RuleChanges;

fn function(role: Role) -> Function {
    match role {
        Role::Trunk | Role::Mark => Function::Body,
        Role::Limb => Function::Limb,
        Role::Foot => Function::Support,
        Role::Eye => Function::Eye,
        Role::Mouth => Function::Contact,
        Role::Leaf => Function::Wing,
    }
}

/// Paints a look for every kind of part, as big as the family grows it now, and lets the
/// family wear it.
pub(crate) fn dress(dir: &Path, family: &mut Family, paint: [u8; 3]) {
    let recipe = &mut family.recipe;
    let plan = Plan::grown(recipe, &recipe.genes()).unwrap();
    let mut book = None;
    for (at, part) in recipe.parts.iter_mut().enumerate() {
        let Some(grown) = plan.parts.iter().find(|p| p.part == at) else {
            continue;
        };
        let size = grown.size.map(|n| n as u16);
        let function = function(part.role);
        let slot = match &mut book {
            None => {
                let first = Template {
                    name: part.name.clone(),
                    function,
                    profile: Profile::Smooth,
                    diameter: 140,
                };
                let made = book.insert(first.begin().unwrap());
                let first = made.parts.get_mut("part/1").unwrap();
                first.resize(size).unwrap();
                first.right = true;
                "part/1".to_string()
            }
            Some(book) => {
                let name = part.name.clone();
                book.add_slot(SheetSlot { name, function }, size).unwrap()
            }
        };
        part.wears = Some(Wears {
            slot,
            function: format!("{function:?}"),
        });
    }
    let mut book = book.unwrap();
    for surface in book.parts.values_mut() {
        surface.materials[0].base = paint;
    }
    let (game, rig) = book.lay_out("Mossback", None).unwrap();
    book.bake(&game, &rig).unwrap().write(&book, dir).unwrap();
    recipe.kit = Some(adopted(dir));
}

/// What somebody copies in the kit's editor.
fn adopted(dir: &Path) -> KitRef {
    serde_json::from_slice(&std::fs::read(dir.join("looks.json")).unwrap()).unwrap()
}

/// The same slots in another colour.
pub(crate) fn repaint(dir: &Path, paint: [u8; 3]) -> KitRef {
    let mut book = load(dir).unwrap();
    for surface in book.parts.values_mut() {
        surface.materials[0].base = paint;
    }
    let (game, rig) = book.lay_out("Mossback", None).unwrap();
    book.bake(&game, &rig).unwrap().write(&book, dir).unwrap();
    adopted(dir)
}

fn play(dir: &Path, project: Project, save: Option<&Path>) -> App {
    let (_sender, incoming) = std::sync::mpsc::channel();
    let mut engine = Engine::new(incoming, Mode::ThreeD);
    engine.vm.load(&project);
    engine.project = project;
    engine.project_dir = Some(dir.into());
    if let Some(save) = save {
        engine.save_path = save.to_path_buf();
    }
    let mut app = headless(engine, Mode::ThreeD, true);
    app.update();
    app
}

fn model(look: &Visual) -> Option<&str> {
    match look {
        Visual::Model { path, .. } => Some(path),
        _ => None,
    }
}

/// The family without its kit, to see that a kit changes nothing else.
fn bare(family: &Family) -> Family {
    let mut family = family.clone();
    family.recipe.kit = None;
    family.recipe.parts.iter_mut().for_each(|p| p.wears = None);
    family
}

/// Who lives, all their parts and genes, without the recipes.
fn alive(app: &App) -> Vec<Value> {
    world(app, |w| {
        (w.creatures().unwrap().all.values())
            .map(|c| serde_json::to_value(c).unwrap())
            .collect()
    })
}

const FOOT: &str = "leg.0r/foot.0";

fn regrow(app: &mut App) {
    ask(
        app,
        json!([{"do": "hurt", "part": "leg.0r", "amount": "99"}]),
    )
    .unwrap();
    wait(app, 0.5);
    ask(app, json!([{"do": "mend"}])).unwrap();
    ask(app, json!([{"do": "mend"}])).unwrap();
    wait(app, 2.0);
}

#[test]
fn a_birth_on_trial_keeps_the_real_look_it_was_given() {
    let dir = tempfile::tempdir().unwrap();
    let family = family(Starter::Reed, |f| {
        f.body = BodyNeed::Real;
        f.recipe.breeding.rest = 0;
        f.recipe.breeding.change = 0;
        still(f);
        dress(dir.path(), f, [200, 60, 40]);
    });
    let mut app = play(dir.path(), meadow(family, json!([])), None);
    wait(&mut app, 1.0);
    steps(&app, "mossback_1", json!([{"do": "breed"}]));
    let mut on_trial = None;
    for _ in 0..60 {
        app.update();
        if people(&app) > 1 {
            break;
        }
        let living = app.world().resource::<Living>();
        let trials = &living.open.as_ref().unwrap().bodies.trials;
        if let Some(trial) = trials.values().next() {
            let actor = trial.actors[0].clone();
            on_trial = Some((actor.clone(), file(&app, &actor)));
        }
    }
    assert_eq!(people(&app), 2);
    let (actor, worn) = on_trial.expect("it is tried first");
    assert!(dir.path().join(&worn).is_file());
    wait(&mut app, 3.0);
    let young = shown(&app).remove(1);
    assert_eq!(actor_of(&young, ""), actor);
    assert_eq!(file(&app, &actor), worn);
}

#[test]
fn a_regrown_foot_wears_the_real_look_and_the_others_stay() {
    let dir = tempfile::tempdir().unwrap();
    let family = family(Starter::Crawler, |f| {
        still(f);
        dress(dir.path(), f, [200, 60, 40]);
    });
    let mut app = play(dir.path(), meadow(family, json!([])), None);
    wait(&mut app, 1.0);
    let (before, was) = (shown(&app).remove(0), wardrobe(&app));
    assert!(was.values().all(|l| model(l).is_some()), "{was:?}");
    assert_ne!(
        was[&(0, FOOT.into())],
        was[&(0, "leg.0l/foot.0".into())],
        "each side has its own"
    );
    let old = number(&app, 0, FOOT);
    regrow(&mut app);
    let after = shown(&app).remove(0);
    assert!(number(&app, 0, FOOT).0 > old.0);
    for (path, actor) in &before.actors {
        let same = actor_of(&after, path) == *actor;
        assert_eq!(same, !path.starts_with("leg.0r"), "{path}");
    }
    assert_eq!(wardrobe(&app), was);
    sound(&app, &after);
}

#[test]
fn both_ends_of_the_gene_are_worn_in_play() {
    for long in [180, 420] {
        let dir = tempfile::tempdir().unwrap();
        let family = family(Starter::Crawler, |f| {
            still(f);
            let gene = f.recipe.gene("leg_length").unwrap();
            f.recipe.genes[gene].value = long;
            dress(dir.path(), f, [200, 60, 40]);
        });
        let mut app = play(dir.path(), meadow(family.clone(), json!([])), None);
        let mut plain = play(dir.path(), meadow(bare(&family), json!([])), None);
        wait(&mut app, 1.0);
        wait(&mut plain, 1.0);
        let worn = wardrobe(&app);
        for (path, size, mirrored) in [
            ("leg.0l", [90, long, 90], false),
            ("leg.0r", [90, long, 90], true),
            ("leg.0l/foot.0", [140; 3], false),
            (FOOT, [140; 3], true),
        ] {
            world(&app, |w| {
                let plan = &w.creatures().unwrap().all[&0].plan;
                let at = plan.find(path).unwrap();
                assert_eq!((plan.parts[at].size, plan.reflected(at)), (size, mirrored));
            });
            assert!(model(&worn[&(0, path.into())]).is_some(), "{path}");
        }
        assert_ne!(worn[&(0, "leg.0l".into())], worn[&(0, "leg.0r".into())]);
        assert_eq!(solids(&mut app), solids(&mut plain));
        assert_eq!(alive(&app), alive(&plain));
    }
}

#[test]
fn a_repaint_waits_for_a_new_recipe_and_an_old_save_keeps_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let save = dir.path().join("slot.json");
    let first = family(Starter::Crawler, |f| {
        f.recipe.breeding.rest = 0;
        f.recipe.breeding.change = 0;
        still(f);
        dress(dir.path(), f, [200, 60, 40]);
    });
    let project = |family: Family| {
        let mut project = meadow(family, json!([]));
        project.living.changes = RuleChanges::Adopt;
        project
    };
    let mut app = play(dir.path(), project(first.clone()), Some(&save));
    wait(&mut app, 1.0);
    let was = wardrobe(&app);
    // A repaint reaches nobody who plays, not even what they grow.
    let old = first.recipe.kit.clone().unwrap();
    let new = repaint(dir.path(), [40, 90, 200]);
    assert_ne!(old.digest, new.digest);
    regrow(&mut app);
    assert_eq!(wardrobe(&app), was);
    drop(app);

    let mut second = first;
    second.recipe.kit = Some(new);
    let mut app = play(dir.path(), project(second.clone()), Some(&save));
    wait(&mut app, 1.0);
    assert_eq!(wardrobe(&app), was, "the save has its own look");
    let looks = |app: &App, who: u32| -> BTreeMap<String, Visual> {
        let all = wardrobe(app).into_iter().filter(|((of, _), _)| *of == who);
        all.map(|((_, path), look)| (path, look)).collect()
    };
    steps(&app, "mossback_1", json!([{"do": "breed"}]));
    wait(&mut app, 1.0);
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
    let (a, young, hatched) = (looks(&app, 0), looks(&app, 1), looks(&app, 2));
    assert!(!young.is_empty() && !hatched.is_empty());
    let same = |one: &BTreeMap<String, Visual>| one.iter().all(|(p, l)| a.get(p) == Some(l));
    assert!(same(&young), "a child goes by its parent's recipe");
    for (path, look) in &hatched {
        assert!(model(look).is_some() && a.get(path) != Some(look), "{path}");
    }
    steps(&app, "mossback_1", json!([{"do": "remodel"}]));
    wait(&mut app, 1.0);
    let now = looks(&app, 0);
    assert!(hatched.iter().all(|(path, look)| now[path] == *look));
    drop(app);

    // The old look goes missing. Only who was made with it is plain.
    let index = format!("assets/creatures/editions/{}.json", old.digest);
    std::fs::remove_file(dir.path().join(index)).unwrap();
    let mut app = play(dir.path(), project(second), Some(&save));
    wait(&mut app, 1.0);
    let still_dressed = |who| looks(&app, who).values().all(|l| model(l).is_some());
    assert!(!still_dressed(1));
    assert!(still_dressed(2));
}

/// With one file of its look gone a game plays, plain, with a reason. Put back, it is
/// there the next time.
#[test]
fn a_missing_index_or_model_costs_only_the_looks() {
    let dir = tempfile::tempdir().unwrap();
    let family = family(Starter::Crawler, |f| {
        still(f);
        dress(dir.path(), f, [200, 60, 40]);
    });
    let digest = &family.recipe.kit.as_ref().unwrap().digest;
    let index = format!("assets/creatures/editions/{digest}.json");
    let mut bare = play(dir.path(), meadow(bare(&family), json!([])), None);
    wait(&mut bare, 1.0);
    regrow(&mut bare);
    let mut app = play(dir.path(), meadow(family.clone(), json!([])), None);
    wait(&mut app, 1.0);
    let dressed = wardrobe(&app);
    let foot = model(&dressed[&(0, FOOT.into())]).unwrap().to_string();
    drop(app);
    for lost in [index, foot] {
        let file = dir.path().join(&lost);
        let bytes = std::fs::read(&file).unwrap();
        std::fs::remove_file(&file).unwrap();
        let mut app = play(dir.path(), meadow(family.clone(), json!([])), None);
        wait(&mut app, 1.0);
        regrow(&mut app);
        assert_eq!(wardrobe(&app), wardrobe(&bare));
        assert_eq!(solids(&mut app), solids(&mut bare));
        assert_eq!(alive(&app), alive(&bare));
        sound(&app, &shown(&app)[0]);
        let plain = &report(&app, "mossback_1").families[0].plain;
        assert!(!plain.is_empty());
        for why in plain {
            assert!(why.contains(&lost) && why.contains("restore"), "{why}");
        }
        drop(app);
        std::fs::write(&file, bytes).unwrap();
        let mut app = play(dir.path(), meadow(family.clone(), json!([])), None);
        wait(&mut app, 1.0);
        assert_eq!(wardrobe(&app), dressed);
    }
}

/// Genes come out in lengths nobody baked. Such a leg is plain and says so.
#[test]
fn a_child_of_another_size_is_plain_there_and_the_same_creature() {
    let dir = tempfile::tempdir().unwrap();
    let family = family(Starter::Crawler, |f| {
        f.recipe.breeding.rest = 0;
        still(f);
        dress(dir.path(), f, [200, 60, 40]);
    });
    let baked = family.recipe.genes();
    let leg = family.recipe.gene("leg_length").unwrap();
    let live = |app: &mut App| {
        wait(app, 1.0);
        for _ in 0..6 {
            steps(
                app,
                "mossback_1",
                json!([{"do": "move", "resource": "nectar", "amount": "60", "to": "them"}, {"do": "breed"}]),
            );
            wait(app, 1.0);
        }
        // They are born without legs.
        for _ in 0..8 {
            for young in 2..=people(app) {
                steps(
                    app,
                    &format!("mossback_{young}"),
                    json!([
                        {"do": "move", "resource": "nectar", "amount": "10", "to": "them"},
                        {"do": "grow"},
                    ]),
                );
            }
            wait(app, 0.5);
        }
    };
    let rich = |family| {
        let mut project = meadow(family, json!([]));
        let stock = &mut project.living.regions[0].stock;
        stock.insert("nectar".into(), 99_999);
        project
    };
    let mut app = play(dir.path(), rich(family.clone()), None);
    let mut plain = play(dir.path(), rich(bare(&family)), None);
    live(&mut app);
    live(&mut plain);
    assert_eq!(alive(&app), alive(&plain));
    assert_eq!(solids(&mut app), solids(&mut plain));
    let worn = wardrobe(&app);
    let others: Vec<(u32, i64)> = world(&app, |w| {
        let all = w.creatures().unwrap().all.iter();
        all.map(|(who, c)| (*who, c.genes[leg]))
            .filter(|(_, long)| *long != baked[leg])
            .collect()
    });
    assert!(!others.is_empty(), "somebody was born in between");
    let mut seen = 0;
    for (who, long) in others {
        for ((_, path), look) in worn.iter().filter(|((of, _), _)| *of == who) {
            if path.ends_with("foot.0") {
                assert!(model(look).is_some(), "a foot is always as big: {path}");
            } else if path.contains("leg.") {
                let Visual::Capsule { radius, height, .. } = look else {
                    panic!("{path}: {look:?}")
                };
                let whole = (height + radius * 2.0) * 1000.0;
                assert!((whole - long as f32).abs() < 0.5, "{whole} of {long}");
                seen += 1;
            }
        }
        let person = world(&app, |w| {
            w.state().entities[who as usize].id.short().to_string()
        });
        let told = report(&app, &person).person.unwrap().creature.unwrap();
        let legs = told
            .parts
            .iter()
            .filter(|p| p.path.ends_with("leg.0l") && p.number > 0);
        for part in legs {
            if !worn.contains_key(&(who, part.path.clone())) {
                // They stand in a crowd, and there is no room to show this one.
                assert!(!told.line.trouble.is_empty(), "{person}: {part:?}");
                continue;
            }
            assert!(
                part.plain.starts_with("Wrong size"),
                "{person} {long}: {part:?}"
            );
            assert!(part.plain.contains(&long.to_string()), "{part:?}");
        }
    }
    assert!(seen > 0);
}
