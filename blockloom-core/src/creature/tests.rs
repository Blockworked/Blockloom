use super::heredity::{self, Birth};
use super::plan::{MOST_GROWN, Plan, Side};
use super::propose::{Bound, How, Is, Measure, Wish, propose};
use super::recipe::*;
use super::starters::{Starter, Stuff};
use super::state::Wanted;
use crate::living::creatures::BODIES;
use crate::living::provider::Providers;
use crate::living::spec::{CommandSpec, LivingSpec, StepSpec};
use crate::living::state::{Outcome, Place};
use crate::living::{Answer, World};
use serde_json::json;

fn plan(recipe: &Recipe) -> Plan {
    Plan::grown(recipe, &recipe.genes()).expect("it grows")
}

fn crawler() -> Recipe {
    Starter::Crawler
        .family("mossback", "mossback", &Stuff::default())
        .recipe
}

/// A glade where one family lives, with rules a test adds.
fn glade(family: impl FnOnce(&mut Family), rules: serde_json::Value) -> LivingSpec {
    let mut spec: LivingSpec = serde_json::from_value(json!({
        "enabled": true,
        "clock": {"tick_millis": 100, "seed": 7},
        "resources": [{"id": "nectar"}, {"id": "shell"}],
        "kinds": [{"id": "mossback"}, {"id": "keeper"}],
        "regions": [
            {"id": "glade", "stock": {"nectar": 500, "shell": 200}, "fields": {"light": 50}},
            {"id": "cave", "stock": {"nectar": 500, "shell": 200}, "fields": {"light": 0}},
        ],
        "routes": [{"id": "path", "from": "glade", "to": "cave", "ticks": 5}],
        "rules": rules,
    }))
    .unwrap();
    let mut one = Starter::Crawler.family("mossback", "mossback", &Stuff::default());
    one.starts = vec![Founders {
        id: "first".into(),
        region: "glade".into(),
        stock: [("nectar".to_string(), 400), ("shell".to_string(), 50)].into(),
        ..Default::default()
    }];
    family(&mut one);
    spec.creatures = Some(Box::new(CreatureSpec {
        families: vec![one],
        ..Default::default()
    }));
    spec
}

fn begin(spec: &LivingSpec) -> World {
    World::new(spec, &Providers::default()).unwrap_or_else(|p| panic!("{p:?}"))
}

fn ask_as(
    world: &mut World,
    from: &str,
    who: &str,
    steps: serde_json::Value,
) -> Result<(), String> {
    let answer = world.ask(CommandSpec {
        from: from.into(),
        region: "glade".into(),
        who: who.into(),
        steps: serde_json::from_value(steps).unwrap(),
        ..Default::default()
    });
    world.audit().expect("nothing goes missing");
    match answer {
        Answer::Did(receipt) => match receipt.outcome {
            Outcome::Done { .. } => Ok(()),
            Outcome::Refused { why, .. } => Err(why),
            Outcome::Waiting => Err("waiting".into()),
        },
        other => Err(format!("{other:?}")),
    }
}

fn ask(world: &mut World, steps: serde_json::Value) -> Result<(), String> {
    ask_as(world, "test", "mossback_1", steps)
}

fn go(world: &mut World, ticks: i64) {
    let mut left = ticks;
    while left > 0 {
        left -= world.pass(left);
        world.catch_up();
    }
    world.audit().expect("nothing goes missing");
}

fn first(world: &World) -> &super::state::Creature {
    world.creatures().unwrap().all.values().next().unwrap()
}

fn field(world: &World, who: &str, name: &str) -> i64 {
    let s = world.state();
    let who = s.entity(&crate::living::Id::parse(who).unwrap()).unwrap();
    let word = s
        .tables
        .words
        .find(&crate::living::Id::parse(name).unwrap())
        .unwrap();
    crate::living::state::field_of(&s.entities[who as usize].fields, word)
        .unwrap()
        .number()
}

// ─── Recipes and plans ──────────────────────────────────────────────────────

#[test]
fn every_starter_is_a_sound_family_that_could_walk() {
    for starter in Starter::ALL {
        let family = starter.family("one", "one", &Stuff::default());
        assert_eq!(family.recipe.check(), [], "{starter:?}");
        super::plan::worst(&family.recipe).unwrap_or_else(|why| panic!("{starter:?}: {why}"));
        let (measures, findings) =
            super::propose::look(&family.recipe, &family.recipe.genes(), &[]);
        assert!(
            findings.iter().all(|f| f.is != Is::Fail),
            "{starter:?}: {findings:?}"
        );
        assert!(measures[&Measure::Speed] > 200, "{starter:?}");
        // What nobody tried isn't called fine.
        assert!(findings.iter().any(|f| f.is == Is::Unknown), "{starter:?}");
    }
}

#[test]
fn how_a_recipe_is_listed_changes_nothing_that_grows() {
    let recipe = crawler();
    let mut other = recipe.clone();
    other.parts.reverse();
    for part in &mut other.parts {
        part.slots.reverse();
    }
    let paths = |r: &Recipe| -> Vec<(String, String, [i64; 3])> {
        plan(r)
            .parts
            .iter()
            .map(|p| (p.path.clone(), r.parts[p.part].id.clone(), p.at))
            .collect()
    };
    assert_eq!(paths(&recipe), paths(&other));
    let grown = plan(&recipe);
    // Everybody's holder comes first, and nobody is in two places.
    for (at, part) in grown.parts.iter().enumerate() {
        assert!(part.parent.is_none_or(|p| p < at));
        assert_eq!(grown.find(&part.path), Some(at));
    }
    assert_eq!(grown.parts[0].path, "");
    assert!(grown.find("tail.1/leg.0r/foot.0").is_some());
    let left = &grown.parts[grown.find("leg.0l").unwrap()];
    let right = &grown.parts[grown.find("leg.0r").unwrap()];
    assert_eq!((left.side, right.side), (Side::Left, Side::Right));
    assert_eq!(left.at[0], -right.at[0]);
}

#[test]
fn a_body_past_its_limits_is_refused_whole() {
    let mut recipe = crawler();
    recipe.genes[0].most = 32;
    recipe.genes[0].value = 32;
    assert_eq!(recipe.check(), []);
    let why = Plan::grown(&recipe, &recipe.genes()).unwrap_err();
    assert!(why.contains("chain shorter"), "{why}");
    let why = super::plan::worst(&recipe).unwrap_err();
    assert!(why.contains(&MOST_GROWN.to_string()), "{why}");
}

#[test]
fn a_wrong_recipe_says_what_to_do() {
    let wrong = |change: fn(&mut Recipe)| {
        let mut recipe = crawler();
        change(&mut recipe);
        let found = recipe.check();
        assert!(!found.is_empty());
        found[0].1.clone()
    };
    let ring = wrong(|r| {
        let head = r.root.clone();
        let foot = r.part("foot").unwrap();
        r.parts[foot].slots.push(Slot {
            id: "again".into(),
            grows: vec![head],
            ..Default::default()
        });
    });
    assert!(ring.contains("growing on itself"), "{ring}");
    // A path is made of these, so nothing that parts one may be in them.
    for bad in ["leg/0", "leg.0", "Leg", "", "a#1"] {
        let mut recipe = crawler();
        recipe.parts[0].slots[0].id = bad.into();
        assert!(!recipe.check().is_empty(), "{bad}");
    }
    let loose = wrong(|r| {
        let leg = r.part("leg").unwrap();
        r.parts[leg].hold.strength = 0;
    });
    assert!(loose.contains("strength"), "{loose}");
    let nobody = wrong(|r| r.parts[0].slots[0].grows = vec!["wing".into()]);
    assert!(nobody.contains("no part \"wing\""), "{nobody}");
}

// ─── Heredity ───────────────────────────────────────────────────────────────

const BIRTH: Birth = Birth {
    seed: 7,
    event: (3, 9),
    parent: 11,
    nth: 2,
};

#[test]
fn one_more_gene_moves_no_other() {
    let mut recipe = crawler();
    recipe.breeding.change = 1000;
    let own = recipe.genes();
    let before = heredity::child(&recipe, &BIRTH, &own, None);
    assert_ne!(before, own);
    let mut more = recipe.clone();
    more.genes.insert(
        0,
        Gene {
            id: "new".into(),
            value: 5,
            most: 9,
            step: 2,
            ..Default::default()
        },
    );
    let after = heredity::child(&more, &BIRTH, &more.genes(), None);
    assert_eq!(after[1..], before);
    // Moves only with heredity::VERSION.
    assert_eq!(before, PINNED);
    for nth in 0..200 {
        let child = heredity::child(&recipe, &Birth { nth, ..BIRTH }, &own, None);
        for (gene, value) in recipe.genes.iter().zip(&child) {
            assert!((gene.least..=gene.most).contains(value));
            assert!((value - gene.value).abs() <= gene.step);
        }
    }
}
const PINNED: [i64; 4] = [3, 235, 393, 240];

#[test]
fn a_child_of_two_has_each_gene_from_one_of_them() {
    let mut recipe = crawler();
    recipe.breeding.change = 0;
    let first: Vec<i64> = recipe.genes.iter().map(|g| g.least).collect();
    let second: Vec<i64> = recipe.genes.iter().map(|g| g.most).collect();
    let mut both = [false; 2];
    for nth in 0..40 {
        let child = heredity::child(&recipe, &Birth { nth, ..BIRTH }, &first, Some(&second));
        for ((value, a), b) in child.iter().zip(&first).zip(&second) {
            assert!(value == a || value == b);
            both[usize::from(value == b)] = true;
        }
    }
    assert_eq!(both, [true; 2]);
}

// ─── Living ─────────────────────────────────────────────────────────────────

#[test]
fn a_founder_grows_by_what_it_holds_and_where_it_is() {
    let spec = glade(|_| {}, json!([]));
    let mut world = begin(&spec);
    world.audit().unwrap();
    assert_eq!(field(&world, "mossback_1", "parts"), 1);
    let whole = first(&world).plan.parts.len();
    // Nothing grown now holds up anything grown now: feet come after legs.
    ask(&mut world, json!([{"do": "grow", "parts": "99"}])).unwrap();
    let after = first(&world);
    assert!(after.part("leg.0l").is_some() && after.part("leg.0l/foot.0").is_none());
    for _ in 0..6 {
        ask(&mut world, json!([{"do": "grow", "parts": "99"}])).unwrap();
    }
    assert_eq!(first(&world).parts.len(), whole);
    assert_eq!(field(&world, "mossback_1", "grown"), 100);
    assert_eq!(field(&world, "mossback_1", "feet"), 6);
    assert_eq!(field(&world, "mossback_1", "trait_speed"), 120 + 6 * 170);
    assert_eq!(field(&world, "mossback_1", "gene_segments"), 2);
    // The same genes in the dark never grow a spike.
    let dark = glade(|f| f.starts[0].region = "cave".into(), json!([]));
    let mut world = begin(&dark);
    for _ in 0..8 {
        ask(&mut world, json!([{"do": "grow", "parts": "99"}])).unwrap();
    }
    let here = first(&world);
    assert_eq!(here.parts.len(), whole - 2);
    assert!(here.parts.iter().all(|p| !p.path.contains("spike")));
    // A body says what it is like. Nothing else does.
    let why = ask(
        &mut world,
        json!([{"do": "set", "field": "grown", "of": "them", "value": "5"}]),
    )
    .unwrap_err();
    assert!(why.contains("only its body"), "{why}");
}

#[test]
fn what_it_cannot_pay_for_does_not_grow() {
    let spec = glade(
        |f| f.starts[0].stock = [("nectar".to_string(), 2)].into(),
        json!([]),
    );
    let mut world = begin(&spec);
    // Its eyes cost nothing. Its first leg does.
    ask(&mut world, json!([{"do": "grow", "parts": "2"}])).unwrap();
    let before = world.digest();
    let why = ask(&mut world, json!([{"do": "grow"}])).unwrap_err();
    assert!(why.contains("has 2 nectar and it takes"), "{why}");
    assert_eq!(first(&world).parts.len(), 3);
    assert_ne!(before, world.digest(), "the answer is on record");
}

#[test]
fn a_lost_leg_falls_with_its_foot_is_taken_up_once_and_grows_back_as_another() {
    let spec = glade(|f| f.starts[0].grown = 99, json!([]));
    let mut world = begin(&spec);
    let whole = first(&world).parts.len();
    let old = first(&world).part("leg.0l").unwrap().number;
    ask(
        &mut world,
        json!([{"do": "hurt", "part": "leg.0l", "amount": "3"}]),
    )
    .unwrap();
    assert_eq!(first(&world).part("leg.0l").unwrap().health, 5);
    ask(
        &mut world,
        json!([{"do": "hurt", "part": format!("leg.0l#{old}"), "amount": "9"}]),
    )
    .unwrap();
    let now = first(&world);
    assert_eq!(now.parts.len(), whole - 2);
    assert!(now.part("leg.0l/foot.0").is_none());
    assert_eq!(field(&world, "mossback_1", "lost"), 2);
    let heaps = &world.creatures().unwrap().remains;
    assert_eq!(heaps.len(), 1);
    assert_eq!(heaps.values().next().unwrap().holds[0].1, 4);

    // Growing isn't growing back.
    ask(&mut world, json!([{"do": "grow", "parts": "9"}])).unwrap();
    assert_eq!(first(&world).parts.len(), whole - 2);
    ask(&mut world, json!([{"do": "mend"}])).unwrap();
    ask(&mut world, json!([{"do": "mend"}])).unwrap();
    let back = first(&world).part("leg.0l").unwrap();
    assert!(back.number > old);
    assert_eq!(first(&world).parts.len(), whole);
    // What was meant for the old leg doesn't find the new one.
    let why = ask(
        &mut world,
        json!([{"do": "hurt", "part": format!("leg.0l#{old}"), "amount": "9"}]),
    )
    .unwrap_err();
    assert!(why.contains("has no leg.0l"), "{why}");

    // The heap goes to somebody whole, and only once.
    let glade = |world: &World| world.state().regions[0].stock[0];
    let had = glade(&world);
    ask(&mut world, json!([{"do": "salvage", "heaps": "5"}])).unwrap();
    assert_eq!(glade(&world), had + 4);
    ask(&mut world, json!([{"do": "salvage", "heaps": "5"}])).unwrap();
    assert_eq!(glade(&world), had + 4);

    // It comes back as often as the recipe says and no more.
    for _ in 0..3 {
        ask(
            &mut world,
            json!([{"do": "hurt", "part": "leg.0l", "amount": "9"}]),
        )
        .unwrap();
        ask(&mut world, json!([{"do": "mend"}])).unwrap();
        ask(&mut world, json!([{"do": "mend"}])).unwrap();
    }
    assert!(first(&world).part("leg.0l").is_none());
}

#[test]
fn losing_the_first_part_is_the_end_and_leaves_everything_behind() {
    let spec = glade(|f| f.starts[0].grown = 99, json!([]));
    let mut world = begin(&spec);
    ask(
        &mut world,
        json!([{"do": "hurt", "part": "head", "amount": "99", "why": "a fall"}]),
    )
    .unwrap();
    let s = world.state();
    assert!(matches!(s.entities[0].place, Place::Gone(0)));
    assert!(first(&world).parts.is_empty());
    // What it carried is the glade's. What it was made of lies there.
    assert_eq!(world.creatures().unwrap().remains.len(), 1);
    let why = ask(&mut world, json!([{"do": "grow"}])).unwrap_err();
    assert!(why.contains("is gone"), "{why}");
}

fn herd() -> LivingSpec {
    glade(
        |f| {
            f.starts[0].count = 3;
            f.starts[0].varied = true;
            f.recipe.breeding = Breeding {
                parents: 2,
                grown: 50,
                rest: 20,
                change: 400,
            };
            f.most = 12;
        },
        json!([
            {"id": "sun", "trigger": {"on": "every", "ticks": 5}, "regions": ["glade"],
             "steps": [{"do": "make", "resource": "nectar", "amount": "40"}, {"do": "make", "resource": "shell", "amount": "4"}]},
            {"id": "feed", "trigger": {"on": "every", "ticks": 3}, "each": "mossback", "phase": "use",
             "steps": [{"do": "move", "resource": "nectar", "amount": "8", "to": "them", "up_to": true},
                       {"do": "move", "resource": "shell", "amount": "1", "to": "them", "up_to": true}]},
            {"id": "grow", "trigger": {"on": "every", "ticks": 4}, "each": "mossback", "phase": "finish",
             "steps": [{"do": "grow"}]},
            {"id": "mend", "trigger": {"on": "every", "ticks": 7}, "each": "mossback", "phase": "finish",
             "if": "field.lost@them > 0", "steps": [{"do": "mend", "health": "2"}]},
            {"id": "breed", "trigger": {"on": "every", "ticks": 11}, "each": "mossback", "phase": "finish",
             "steps": [{"do": "breed"}]},
            {"id": "bite", "trigger": {"on": "random", "rate": "60000"}, "phase": "interrupt",
             "steps": [{"do": "signal", "signal": "bitten"}]},
            {"id": "bitten", "trigger": {"on": "every", "ticks": 13}, "each": "mossback", "phase": "interrupt",
             "if": "chance(1, 3)", "steps": [{"do": "hurt", "amount": "roll(12)"}]},
            {"id": "age", "trigger": {"on": "every", "ticks": 50}, "each": "mossback", "phase": "interrupt",
             "if": "field.generation@them < day / 4 and chance(1, 2)", "steps": [{"do": "retire", "why": "old age"}]},
            {"id": "rot", "trigger": {"on": "every", "ticks": 17}, "steps": [{"do": "salvage", "heaps": "3"}]},
        ]),
    )
}

#[test]
fn a_herd_goes_on_the_same_through_saves_replays_and_any_pace() {
    let mut spec = herd();
    spec.clock.day_ticks = 60;
    let mut straight = begin(&spec);
    let mut stops = begin(&spec);
    let mut log = Vec::new();
    let mut start = Some(stops.save());
    go(&mut straight, 900);
    for step in 0..90 {
        go(&mut stops, 10);
        if step == 40 {
            // Through the disk, whole.
            let text = serde_json::to_string(&stops.save()).unwrap();
            stops =
                World::open(serde_json::from_str(&text).unwrap(), &Providers::default()).unwrap();
        }
        if step < 40 {
            log.extend(stops.take_log());
            log.push(stops.mark(true));
        }
    }
    assert_eq!(straight.digest(), stops.digest());
    let mut again = World::open(start.take().unwrap(), &Providers::default()).unwrap();
    again.replay(&log).unwrap();
    assert_eq!(again.tick(), 400);
    go(&mut again, 500);
    assert_eq!(straight.digest(), again.digest());

    let all = straight.creatures().unwrap();
    let oldest = all.all.values().map(|c| c.generation).max().unwrap();
    assert!(oldest >= 3, "only {oldest} generations");
    assert!(all.all.values().any(|c| !c.lost.is_empty()));
    let alive = |w: &World| {
        let s = w.state();
        s.entities
            .iter()
            .filter(|e| !matches!(e.place, Place::Gone(_)))
            .count()
    };
    assert!((1..=12).contains(&alive(&straight)));
    // Another seed is another story.
    spec.clock.seed = 8;
    let mut other = begin(&spec);
    go(&mut other, 900);
    assert_ne!(other.digest(), straight.digest());
}

#[test]
fn twins_are_two_and_nobody_changes_with_their_familys_recipe() {
    let mut spec = glade(
        |f| {
            f.starts[0].count = 2;
            f.starts[0].grown = 99;
        },
        json!([]),
    );
    let mut world = begin(&spec);
    let all = world.creatures().unwrap();
    assert_eq!(all.all[&0].genes, all.all[&1].genes);
    ask(
        &mut world,
        json!([{"do": "hurt", "part": "leg.0r", "amount": "99"}]),
    )
    .unwrap();
    let all = world.creatures().unwrap();
    assert_ne!(all.all[&0].parts, all.all[&1].parts);

    // A shorter tail, and a head that costs more.
    let recipe = &mut spec.creatures.as_mut().unwrap().families[0].recipe;
    recipe.genes[0].value = 1;
    recipe.parts[0].cost.insert("nectar".into(), 50);
    recipe.genes.push(Gene {
        id: "mood".into(),
        value: 3,
        ..Default::default()
    });
    let before = world.creatures().unwrap().all.clone();
    world.adopt(&spec).unwrap();
    let all = world.creatures().unwrap();
    assert_eq!(all.all, before);
    assert_eq!(all.lines[0].versions.len(), 2);
    // Its child is born under the parent's recipe, not the new one.
    ask(&mut world, json!([{"do": "breed"}])).unwrap();
    let child = world.creatures().unwrap().all[&2].clone();
    assert_eq!((child.version, child.genes.len()), (0, 4));
    assert_eq!(child.parents[0].who, 0);
    // Going over is asked for, and keeps what still fits.
    ask(&mut world, json!([{"do": "remodel"}])).unwrap();
    let now = first(&world).clone();
    assert_eq!((now.version, now.genes.len()), (1, 5));
    // Its own genes come along by name.
    assert_eq!(now.genes[0], 2);
    assert_eq!(now.genes[4], 3);
    // One hatched now is made the new way.
    ask(
        &mut world,
        json!([{"do": "hatch", "family": "mossback", "from": "here"}]),
    )
    .unwrap();
    assert_eq!(world.creatures().unwrap().all[&3].version, 1);
    // All of it survives the disk.
    let digest = world.digest();
    let text = serde_json::to_string(&world.save()).unwrap();
    let mut world =
        World::open(serde_json::from_str(&text).unwrap(), &Providers::default()).unwrap();
    assert_eq!(world.digest(), digest);
}

#[test]
fn a_birth_is_paid_for_by_its_parents_or_does_not_happen() {
    let spec = glade(
        |f| {
            f.starts[0].grown = 99;
            f.starts[0].stock = [("nectar".to_string(), 12)].into();
            f.most = 2;
        },
        json!([]),
    );
    let mut world = begin(&spec);
    // The second step can't happen, so the first never did.
    let before = world.creatures().unwrap().clone();
    let why = ask(
        &mut world,
        json!([{"do": "breed"}, {"do": "use", "resource": "nectar", "amount": "99", "from": "them"}]),
    )
    .unwrap_err();
    assert!(why.contains("it takes 99"), "{why}");
    assert_eq!(*world.creatures().unwrap(), before);
    assert_eq!(world.state().entities.len(), 1);
    ask(&mut world, json!([{"do": "breed"}])).unwrap();
    assert_eq!(world.state().entities[0].stock, [(0, 2)]);
    let why = ask(&mut world, json!([{"do": "breed"}])).unwrap_err();
    assert!(why.contains("rests 60 more ticks"), "{why}");
    go(&mut world, 60);
    let why = ask(&mut world, json!([{"do": "breed"}])).unwrap_err();
    assert!(why.contains("2 is the most"), "{why}");
    // One too small has no young.
    let why = ask_as(&mut world, "test", "mossback_2", json!([{"do": "breed"}])).unwrap_err();
    assert!(why.contains("percent grown"), "{why}");
}

#[test]
fn the_same_command_twice_bears_one_child() {
    let spec = glade(|f| f.starts[0].grown = 99, json!([]));
    let mut world = begin(&spec);
    let command = CommandSpec {
        from: "player".into(),
        number: 1,
        region: "glade".into(),
        who: "mossback_1".into(),
        steps: vec![StepSpec::Breed {
            who: "them".into(),
            with: String::new(),
        }],
        ..Default::default()
    };
    assert!(matches!(world.ask(command.clone()), Answer::Did(_)));
    assert!(matches!(world.ask(command.clone()), Answer::Again(_)));
    assert_eq!(world.state().entities.len(), 2);
    let other = CommandSpec {
        steps: vec![StepSpec::Grow {
            who: "them".into(),
            parts: "1".into(),
        }],
        ..command
    };
    assert!(matches!(world.ask(other), Answer::Reused));
}

#[test]
fn a_family_that_needs_real_bodies_waits_for_physics() {
    let spec = glade(|f| f.body = BodyNeed::Real, json!([]));
    let mut world = begin(&spec);
    ask(&mut world, json!([{"do": "grow", "parts": "9"}])).unwrap();
    assert_eq!(first(&world).parts.len(), 1, "nothing grew yet");
    let (at, want) = {
        let wants = &world.creatures().unwrap().wants;
        let (at, want) = wants.iter().next().unwrap();
        (*at, want.clone())
    };
    let Wanted::Part { path, .. } = &want.what else {
        panic!("{want:?}")
    };
    let path = path.clone();
    // Only the engine can say a body is there.
    let forged = ask(&mut world, json!([{"do": "admit", "want": at}])).unwrap_err();
    assert!(forged.contains("Only the engine"), "{forged}");
    let had = world.state().entities[0].stock.clone();
    ask_as(
        &mut world,
        BODIES,
        "",
        json!([{"do": "balk", "want": at, "why": "a rock is in the way"}]),
    )
    .unwrap();
    assert_eq!(world.state().entities[0].stock, had, "nothing was paid");
    assert_eq!(first(&world).balked.as_ref().unwrap().times, 1);
    // The same answer can't count twice.
    assert!(ask_as(&mut world, BODIES, "", json!([{"do": "admit", "want": at}])).is_err());
    go(&mut world, 30);
    ask(&mut world, json!([{"do": "grow"}])).unwrap();
    let at = *world.creatures().unwrap().wants.keys().next().unwrap();
    ask_as(&mut world, BODIES, "", json!([{"do": "admit", "want": at}])).unwrap();
    assert!(first(&world).part(&path).is_some());
    assert!(first(&world).balked.is_none());

    // Something happened to it meanwhile: the body physics made is for
    // somebody it no longer is.
    ask(&mut world, json!([{"do": "grow"}])).unwrap();
    let at = *world.creatures().unwrap().wants.keys().next().unwrap();
    ask(
        &mut world,
        json!([{"do": "hurt", "part": path, "amount": "99"}]),
    )
    .unwrap();
    assert!(ask_as(&mut world, BODIES, "", json!([{"do": "admit", "want": at}])).is_err());

    // Nobody is born before there is a body, and nothing is paid.
    ask(
        &mut world,
        json!([{"do": "hatch", "family": "mossback", "from": "here"}]),
    )
    .unwrap();
    assert_eq!(world.state().entities.len(), 1);
    let at = *world.creatures().unwrap().wants.keys().next_back().unwrap();
    ask_as(&mut world, BODIES, "", json!([{"do": "admit", "want": at}])).unwrap();
    assert_eq!(world.state().entities.len(), 2);
}

#[test]
fn records_are_let_go_of_out_loud_and_only_of_lines_that_ended() {
    let mut spec = glade(|f| f.starts[0].grown = 99, json!([]));
    spec.creatures.as_mut().unwrap().records = 4;
    let mut world = begin(&spec);
    for n in 0..8 {
        ask(
            &mut world,
            json!([{"do": "hatch", "family": "mossback", "id": format!("egg_{n}")}]),
        )
        .unwrap();
        ask_as(
            &mut world,
            "test",
            &format!("egg_{n}"),
            json!([{"do": "retire"}, {"do": "salvage", "heaps": "9"}]),
        )
        .unwrap();
    }
    let all = world.creatures().unwrap();
    assert_eq!(all.all.len(), 4);
    assert_eq!(all.lines[0].forgotten, 5);
    assert!(all.all.contains_key(&0), "somebody alive is never let go");
}

#[test]
fn a_world_without_families_is_written_as_it_always_was() {
    let mut spec = glade(|_| {}, json!([]));
    spec.creatures = None;
    let mut world = begin(&spec);
    go(&mut world, 5);
    let text = serde_json::to_string(&world.save()).unwrap();
    assert!(!text.contains("creatures"));
    assert_eq!(world.state().format, 1);
    let with = begin(&glade(|_| {}, json!([])));
    assert_eq!(with.state().format, 4);
    // Families that come later join a world that is running.
    world.adopt(&glade(|_| {}, json!([]))).unwrap();
    assert_eq!(world.state().format, 4);
    ask(&mut world, json!([{"do": "grow"}])).unwrap();
    let text = serde_json::to_string(&world.save()).unwrap();
    World::open(serde_json::from_str(&text).unwrap(), &Providers::default()).unwrap();
}

#[test]
fn a_meddled_save_is_refused() {
    let mut world = begin(&glade(|f| f.starts[0].grown = 99, json!([])));
    let good = serde_json::to_value(world.save()).unwrap();
    let open = |v: serde_json::Value| {
        World::open(serde_json::from_value(v).unwrap(), &Providers::default()).map(drop)
    };
    open(good.clone()).unwrap();
    let all = "/state/creatures";
    for (at, value) in [
        ("/lines/0/versions/0/recipe/genes/0/value", json!(3)),
        ("/all/0/genes/0", json!(99)),
        ("/all/0/parts/0/path", json!("nowhere")),
        ("/all/0/parts/3/holds/0/1", json!(500)),
        ("/all/0/family", json!(7)),
        ("/heredity", json!(9)),
        ("/format", json!(9)),
    ] {
        let mut bad = good.clone();
        *bad.pointer_mut(&format!("{all}{at}"))
            .unwrap_or_else(|| panic!("{at}")) = value;
        assert!(open(bad).is_err(), "{at}");
    }
}

// ─── Offers ─────────────────────────────────────────────────────────────────

#[test]
fn offers_keep_every_limit_or_say_why_there_are_none() {
    let recipe = crawler();
    let wish = Wish {
        how: How::Sample,
        count: 5,
        keep: vec!["width".into()],
        bounds: vec![
            Bound {
                measure: Measure::Feet,
                least: Some(8),
                most: None,
            },
            Bound {
                measure: Measure::Cost,
                least: None,
                most: Some(90),
            },
        ],
        ..Default::default()
    };
    let found = propose(&recipe, &wish).unwrap();
    assert_eq!(found.offers.len(), 5);
    for offer in &found.offers {
        assert!(offer.measures[&Measure::Feet] >= 8 && offer.measures[&Measure::Cost] <= 90);
        assert_eq!(offer.genes[2], recipe.genes[2].value);
        assert_eq!(offer.from, recipe.digest());
    }
    assert_eq!(
        propose(&recipe, &wish).unwrap(),
        found,
        "the same each time"
    );
    let none = propose(
        &recipe,
        &Wish {
            bounds: vec![Bound {
                measure: Measure::Feet,
                least: Some(40),
                most: None,
            }],
            ..Default::default()
        },
    )
    .unwrap();
    assert!(none.offers.is_empty());
    assert_eq!(none.failed["feet"], none.failed.values().sum::<u32>());
}

// ─── The lab ────────────────────────────────────────────────────────────────

#[test]
fn a_way_of_finding_is_fair_and_the_same_each_time() {
    use super::lab::{Way, find, sites, trial};
    let recipe = crawler();
    let food = ["nectar", "shell"];
    let sites = sites(1, 2);
    let once = trial(&recipe, &recipe.genes(), food, &sites[0], 5);
    assert_eq!(once, trial(&recipe, &recipe.genes(), food, &sites[0], 5));
    for way in Way::ALL {
        let found = find(&recipe, food, way, &sites, 6, 3);
        assert_eq!(found, find(&recipe, food, way, &sites, 6, 3));
        let looks = if way == Way::Fixed { 1 } else { 6 };
        assert_eq!(found.trials, looks * 2, "{way:?}");
        assert!(!found.kept.is_empty() && found.kept.len() <= 8);
    }
}

/// The numbers in docs/architecture/creatures.md. Slow, so it is asked for:
/// `cargo test --release -p blockloom-core --lib lab_report -- --ignored --nocapture`.
#[test]
#[ignore = "a measurement, not a check"]
fn lab_report() {
    for starter in Starter::ALL {
        let recipe = starter.family("one", "one", &Stuff::default()).recipe;
        for looks in [32, 128] {
            println!("\n{} with {looks} looks", starter.name());
            println!("| Way | Trials | Kinds of body | Its best | Tried on site first | Seconds |");
            for row in super::lab::compare(&recipe, ["nectar", "shell"], looks, 5) {
                println!(
                    "| {} | {} | {} | {:.1}% | {:.1}% | {:.1} |",
                    row.way.name(),
                    row.trials,
                    row.kinds,
                    row.best as f64 / 100.0,
                    row.tried as f64 / 100.0,
                    row.millis as f64 / 1000.0
                );
            }
        }
        println!(
            "\n{}: lines still alive after {} ticks",
            starter.name(),
            super::lab::AGES
        );
        for change in [0, 50, 150, 400] {
            let lived = super::lab::lines(&recipe, ["nectar", "shell"], change, 3);
            println!("| {change} in 1000 | {:.1}% |", lived as f64 / 100.0);
        }
    }
}

// ─── Settling in ────────────────────────────────────────────────────────────

/// How each family did: alive, the furthest generation, everybody ever.
fn census(world: &World) -> Vec<(String, usize, u32, usize)> {
    let (s, all) = (world.state(), world.creatures().unwrap());
    (all.lines.iter().enumerate())
        .map(|(at, line)| {
            let kin = || all.all.iter().filter(|(_, c)| c.family == at as u32);
            let alive = kin()
                .filter(|(who, _)| !matches!(s.entities[**who as usize].place, Place::Gone(_)));
            (
                line.id.clone(),
                alive.count(),
                kin().map(|(_, c)| c.generation).max().unwrap_or(0),
                kin().count() + line.forgotten as usize,
            )
        })
        .collect()
}

#[test]
fn every_starter_settles_into_an_empty_world_and_lasts() {
    use super::settle::settle;
    let stuff = Stuff::default();
    let mut spec = LivingSpec::default();
    spec.clock.tick_millis = 250;
    for starter in Starter::ALL {
        let id = settle(&mut spec, starter, starter.name(), &stuff, None).unwrap();
        assert_eq!(id, starter.name().to_lowercase());
    }
    // Two of a name are two families, and share the rules of the place.
    let again = settle(&mut spec, Starter::Reed, "Reed", &stuff, Some("glade")).unwrap();
    assert_eq!(again, "reed_2");
    assert_eq!(spec.rules.len(), 4 + 4 * 8);
    let from = spec.creatures.as_ref().unwrap().families[0].clone();
    let mut two = spec.clone();
    super::settle::branch(&mut two, &from, "creeper", "Creeper").unwrap();
    assert_eq!(two.rules.len(), spec.rules.len() + 8);
    let text = serde_json::to_string(&two.rules[spec.rules.len()..]).unwrap();
    assert!(
        !text.contains("crawler") && text.contains("count.creeper < 1"),
        "{text}"
    );
    begin(&two);
    assert!(settle(&mut spec, Starter::Reed, "??", &stuff, None).is_err());
    assert!(settle(&mut spec, Starter::Reed, "Moss", &stuff, Some("moon")).is_err());
    for seed in 1..4 {
        spec.clock.seed = seed;
        let mut world = begin(&spec);
        go(&mut world, 6000);
        for (id, alive, generation, ever) in census(&world) {
            assert!(
                alive > 0 && generation >= 3,
                "seed {seed}: {id} has {alive} alive of {ever}, {generation} generations"
            );
        }
        let wrong: Vec<_> = (world.report(&Default::default()).overview.blocked)
            .into_iter()
            .filter(|b| b.fault)
            .collect();
        assert_eq!(wrong, []);
    }
}

#[test]
fn a_chain_goes_on_from_its_far_end() {
    let recipe = Starter::Crawler
        .family("moss", "moss", &Stuff::default())
        .recipe;
    let mut genes = recipe.genes();
    genes[0] = 5;
    let plan = Plan::grown(&recipe, &genes).unwrap();
    let poses = plan.poses();
    let joints: Vec<_> = (0..5)
        .map(|n| poses[plan.find(&format!("tail.{n}")).unwrap()])
        .collect();
    // Straight back, one segment after the other, all as high as the first.
    for (one, next) in joints.iter().zip(&joints[1..]) {
        let step = next.at - one.at;
        assert!((step.z - 0.38).abs() < 1e-3, "{step}");
        assert!(step.x.abs() + step.y.abs() < 1e-3, "{step}");
        assert!(one.turn.angle_between(next.turn) < 1e-3);
    }
    // Every foot is as deep as the others.
    let feet: Vec<f32> = (plan.parts.iter().zip(&poses))
        .filter(|(part, _)| part.path.ends_with("foot.0"))
        .map(|(_, pose)| pose.at.y)
        .collect();
    assert_eq!(feet.len(), 12);
    let (lo, hi) = feet
        .iter()
        .fold((f32::MAX, f32::MIN), |(lo, hi), y| (lo.min(*y), hi.max(*y)));
    assert!(hi - lo < 0.08, "{feet:?}");
}

#[test]
fn both_sides_are_each_other_in_a_mirror() {
    for starter in Starter::ALL {
        let recipe = starter.family("one", "one", &Stuff::default()).recipe;
        let plan = Plan::grown(&recipe, &recipe.genes()).unwrap();
        let poses = plan.poses();
        let mut pairs = 0;
        for (part, left) in plan.parts.iter().zip(&poses) {
            if !part.path.contains(".0l") && !part.path.contains(".1l") {
                continue;
            }
            let other = part.path.replace(".0l", ".0r").replace(".1l", ".1r");
            let right = &poses[plan.find(&other).unwrap()];
            let mirror = left.at * glam::Vec3::new(-1.0, 1.0, 1.0);
            assert!((right.at - mirror).length() < 1e-3, "{starter:?} {other}");
            pairs += 1;
        }
        assert!(pairs > 1);
    }
}

// ─── Kits ───────────────────────────────────────────────────────────────────

/// Fields that are left out when empty leave every saved recipe its name.
#[test]
fn recipes_without_a_kit_keep_their_digest() {
    let was = [
        (Starter::Crawler, "f8de8be6eeba640fcc92c70c3b7de778"),
        (Starter::Reed, "1e111887dd15f0b40dbb2f4e1743075b"),
        (Starter::Strider, "60be164e0dafcd214d347460b3c61a6b"),
    ];
    for (starter, digest) in was {
        let mut recipe = starter.family("one", "one", &Stuff::default()).recipe;
        assert_eq!(recipe.digest(), digest, "{starter:?}");
        // With one it is another version.
        recipe.kit = Some(edition("a"));
        let first = recipe.digest();
        assert_ne!(first, digest);
        recipe.kit = Some(edition("b"));
        assert_ne!(recipe.digest(), first);
    }
    let shown =
        crate::physics::sample::build("terrarium", "T", crate::scene::Mode::ThreeD).unwrap();
    let families = &shown.living.creatures.as_ref().unwrap().families;
    for (id, digest) in [
        ("mossback", was[0].1),
        ("lantern_reed", was[1].1),
        ("stilt", was[2].1),
    ] {
        let family = families.iter().find(|f| f.id == id).unwrap();
        assert_eq!(family.recipe.digest(), digest, "{id}");
    }
}

fn edition(digit: &str) -> KitRef {
    KitRef {
        family: "marsh".into(),
        profile: "Smooth".into(),
        digest: digit.repeat(64),
    }
}

#[test]
fn wrong_kits_are_refused_where_they_are_written() {
    let mut good = Starter::Crawler
        .family("one", "one", &Stuff::default())
        .recipe;
    let foot = good.part("foot").unwrap();
    good.kit = Some(edition("a"));
    good.parts[foot].wears = Some(Wears {
        slot: "part/1".into(),
        function: "Support".into(),
    });
    assert_eq!(good.check(), []);
    let place = format!("part \"{}\"", "foot");
    let refused = |change: &dyn Fn(&mut Recipe)| {
        let mut recipe = good.clone();
        change(&mut recipe);
        let wrong = recipe.check();
        assert_eq!(wrong.len(), 1, "{wrong:?}");
        wrong.into_iter().next().unwrap()
    };
    fn kit(recipe: &mut Recipe) -> &mut KitRef {
        recipe.kit.as_mut().unwrap()
    }
    let (at, why) = refused(&|r| r.kit = None);
    assert!(at.contains("foot"), "{at} is not {place}");
    assert!(why.contains("the family has none"), "{why}");
    let (_, why) = refused(&|r| r.parts[foot].look = "Boulder".into());
    assert!(why.contains("clear one of them"), "{why}");
    for wrong in [
        "a".repeat(63),
        "a".repeat(65),
        "A".repeat(64),
        "g".repeat(64),
    ] {
        let (at, why) = refused(&|r| kit(r).digest.clone_from(&wrong));
        assert_eq!(at, "kit");
        assert!(why.contains("64 small hex digits"), "{why}");
    }
    for wrong in ["Planar", "Blocks", "smooth", ""] {
        let (_, why) = refused(&|r| kit(r).profile = wrong.into());
        assert!(why.contains("Smooth or Cubic"), "{why}");
    }
    good.clone().kit.as_mut().unwrap().profile = "Cubic".into();
    let (_, why) = refused(&|r| kit(r).family = " ".into());
    assert!(why.contains("no kit family"), "{why}");
    for slot in [true, false] {
        let (at, why) = refused(&|r| {
            let wears = r.parts[foot].wears.as_mut().unwrap();
            let word = if slot {
                &mut wears.slot
            } else {
                &mut wears.function
            };
            word.clear();
        });
        assert!(at.contains("foot"));
        assert!(
            why.contains(if slot { "no slot" } else { "no function" }),
            "{why}"
        );
    }
}

/// `tests/fixtures/creatures-before-kits.json` was written by 9b9d0ddc, which
/// knew nothing of kits: the herd at tick 400, and what it came to 500 ticks on.
#[test]
fn a_save_from_before_kits_opens_and_goes_on_the_same() {
    let text = include_str!("../../tests/fixtures/creatures-before-kits.json");
    let old: serde_json::Value = serde_json::from_str(text).unwrap();
    let saved = serde_json::from_value(old["saved"].clone()).unwrap();
    let mut world = World::open(saved, &Providers::default()).unwrap();
    assert!(world.creatures().unwrap().all.len() > 3);
    assert_eq!(serde_json::to_value(world.save()).unwrap(), old["saved"]);
    go(&mut world, 500);
    assert_eq!(json!(world.digest()), old["digest_after_500_ticks"]);
}
