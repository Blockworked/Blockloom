//! The living world held to a slow, separate one that walks every tick, and
//! to itself: stopped, saved, reloaded, asked twice and worked out in any
//! number of goes, it has to come to the same thing.

#[path = "living/hour.rs"]
mod hour;
#[path = "living/reference.rs"]
mod reference;
#[path = "living/worlds.rs"]
mod worlds;

use blockloom_core::living::calendar::Strategy;
use blockloom_core::living::provider::{Call, Declared, Provider, Providers};
use blockloom_core::living::rng::Dice;
use blockloom_core::living::shelf::{self, Shelf, TextStore};
use blockloom_core::living::spec::*;
use blockloom_core::living::state::{Holder, Outcome, Place, Receipt, Wait};
use blockloom_core::living::store::{self, Keeper, Store, Trouble};
use blockloom_core::living::tx::Refusal;
use blockloom_core::living::view::{Focus, Report};
use blockloom_core::living::world::{Answer, Logged, Saved};
use blockloom_core::living::{Id, World};
use reference::{At, Reference};
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn spec(value: &Value) -> LivingSpec {
    serde_json::from_value(value.clone()).unwrap()
}

fn world(value: &Value) -> World {
    World::new(&spec(value), &Providers::default()).unwrap_or_else(|problems| {
        panic!(
            "{}\n{value:#}",
            problems
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("\n")
        )
    })
}

/// Everything a rule could notice, in words both worlds share.
fn seen(world: &mut World) -> Value {
    let s = world.look();
    let word = |w: u32| s.tables.words.get(w).short().to_string();
    let resource = |r: u32| s.tables.resources.get(r).short().to_string();
    let region = |r: u32| s.tables.regions.get(r).short().to_string();
    let who = |e: u32| s.entities[e as usize].id.short().to_string();
    let amounts = |list: &mut dyn Iterator<Item = (u32, i64)>| {
        list.filter(|(_, n)| *n != 0)
            .map(|(r, n)| (resource(r), n))
            .collect::<BTreeMap<_, _>>()
    };
    let fields = |list: &[(u32, Datum)]| {
        list.iter()
            .map(|(f, v)| (word(*f), v.clone()))
            .collect::<BTreeMap<_, _>>()
    };
    let ledger = |list: &[i64]| amounts(&mut list.iter().enumerate().map(|(r, n)| (r as u32, *n)));
    let mut trips: Vec<Value> = s
        .events
        .iter()
        .filter_map(|e| s.events.trip(e.id))
        .map(|(e, t)| {
            json!([
                e.id.from,
                e.id.number,
                region(t.from),
                region(t.to),
                t.ahead(s.tick),
                t.stopped(s.tick),
                t.who.map(who),
                t.cargo.map(|(r, n)| (resource(r), n)),
                t.back,
                matches!(t.waits, Some(Wait::Route | Wait::Room))
            ])
        })
        .collect();
    trips.sort_by_key(|t| (t[0].as_u64(), t[1].as_u64()));
    json!({
        "tick": s.tick,
        "regions": s.regions.iter().map(|r| json!({
            "stock": amounts(&mut r.stock.iter().enumerate().map(|(r, n)| (r as u32, *n))),
            "fields": fields(&r.fields),
            "made": r.made,
        })).collect::<Vec<_>>(),
        "people": s.entities.iter().map(|e| json!({
            "id": e.id.short(),
            "at": match e.place {
                Place::In(r) => region(r),
                Place::Road(_) => "road".into(),
                Place::Gone(_) => "gone".into(),
            },
            "owner": e.owner,
            "stock": amounts(&mut e.stock.iter().copied()),
            "fields": fields(&e.fields),
            "relations": e.relations.iter()
                .map(|((to, r), n)| (format!("{} {}", who(*to), word(*r)), *n))
                .collect::<BTreeMap<_, _>>(),
            "known": e.known.iter().map(|k| (
                format!("{} {}", word(k.field), match k.of {
                    Holder::Region(r) => region(r),
                    Holder::Entity(e) => who(e),
                }),
                (k.value.clone(), k.tick),
            )).collect::<BTreeMap<_, _>>(),
        })).collect::<Vec<_>>(),
        "trips": trips,
        "open": s.routes.iter().map(|r| r.open).collect::<Vec<_>>(),
        "made": ledger(&s.ledger.made),
        "used": ledger(&s.ledger.used),
    })
}

fn expected(reference: &Reference, spec: &Value) -> Value {
    let w = &reference.w;
    let region = |r: usize| spec["regions"][r]["id"].clone();
    let real = |map: &BTreeMap<String, i64>| -> BTreeMap<String, i64> {
        map.iter()
            .filter(|(_, n)| **n != 0)
            .map(|(k, n)| (k.clone(), *n))
            .collect()
    };
    let mut trips: Vec<Value> = w
        .trips
        .iter()
        .map(|t| {
            json!([
                t.id.0,
                t.id.1,
                region(t.from),
                region(t.to),
                t.ahead,
                t.held.is_some_and(|until| until > w.tick),
                (t.who != reference::NONE).then(|| w.people[t.who].id.clone()),
                t.cargo,
                t.back,
                t.waits
            ])
        })
        .collect();
    trips.sort_by_key(|t| (t[0].as_u64(), t[1].as_u64()));
    json!({
        "tick": w.tick,
        "regions": w.places.iter().map(|p| json!({
            "stock": real(&p.stock), "fields": p.fields, "made": p.made,
        })).collect::<Vec<_>>(),
        "people": w.people.iter().map(|p| json!({
            "id": p.id,
            "at": match p.at {
                At::In(r) => region(r),
                At::Road => "road".into(),
                At::Gone => "gone".into(),
            },
            "owner": p.owner,
            "stock": real(&p.stock),
            "fields": p.fields,
            "relations": p.relations.iter()
                .map(|((to, r), n)| (format!("{to} {r}"), *n)).collect::<BTreeMap<_, _>>(),
            "known": p.known.iter()
                .map(|((f, of), v)| (format!("{f} {of}"), v.clone())).collect::<BTreeMap<_, _>>(),
        })).collect::<Vec<_>>(),
        "trips": trips,
        "open": w.open,
        "made": real(&w.made),
        "used": real(&w.used),
    })
}

/// The order things happened in, as the messages rules sent.
fn told(world: &World) -> Vec<String> {
    let s = world.state();
    let (list, lost) = world.notices_since(0);
    let mut out: Vec<String> = list
        .iter()
        .map(|n| {
            format!(
                "{} {} {} {}",
                n.tick,
                s.tables.regions.get(n.region).short(),
                n.message,
                n.them
                    .map_or("nobody".to_string(), |who| s.entities[who as usize]
                        .id
                        .short()
                        .to_string())
            )
        })
        .collect();
    if lost > 0 {
        out.insert(0, format!("{lost} earlier"));
    }
    out
}

fn assert_same(world: &mut World, reference: &Reference, spec: &Value, what: &str) {
    let (ours, theirs) = (seen(world), expected(reference, spec));
    if ours != theirs {
        for key in ["regions", "people", "trips", "open", "made", "used", "tick"] {
            if ours[key] != theirs[key] {
                eprintln!(
                    "{key}\n  ours      {}\n  reference {}",
                    ours[key], theirs[key]
                );
            }
        }
        if std::env::var_os("LIVING_SHOW").is_some() {
            eprintln!("{}", serde_json::to_string(spec).unwrap());
        }
        panic!("{what}: the worlds differ at tick {}", reference.w.tick);
    }
    let ours = told(world);
    let theirs = &reference.w.told;
    let tail = &theirs[theirs.len().saturating_sub(200)..];
    assert_eq!(
        &ours[ours.len().saturating_sub(200)..],
        tail,
        "{what}: things happened in another order"
    );
}

/// Which random worlds to try. LIVING_WORLDS=20000 looks harder, and
/// LIVING_WORLDS=5000..10000 shares that out.
fn worlds() -> std::ops::Range<u64> {
    let asked = std::env::var("LIVING_WORLDS").unwrap_or_default();
    let (from, to) = asked.split_once("..").unwrap_or(("0", &asked));
    from.parse().unwrap_or(0)..to.parse().unwrap_or(80)
}

/// The engine and the slow world agree on everything a rule can see, tick by
/// tick, over many random worlds, however the calendar is kept.
#[test]
fn it_lives_like_the_slow_world() {
    let mut events = 0;
    let mut refused = 0;
    let (mut shut, mut full, mut held) = (0, 0, 0);
    let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
    for seed in worlds() {
        let value = worlds::random(seed);
        let mut slow = Reference::new(&value);
        let mut fast = world(&value);
        fast.use_strategy([Strategy::Wheel, Strategy::Heap, Strategy::Scan][seed as usize % 3]);
        let mut dice = Dice::new(seed, &[99]);
        let mut commands = 0;
        // Signals that breed signals are left once the slow world, which
        // copies itself for every firing, can't keep up.
        while slow.w.tick < 400 && slow.pending() < 2_000 {
            let most = if slow.pending() > 60 { 3 } else { 40 };
            let step = 1 + dice.below(most) as i64;
            slow.run(slow.w.tick + step);
            for trip in slow.w.trips.iter().filter(|t| t.waits) {
                *(if slow.w.open[trip.route] {
                    &mut full
                } else {
                    &mut shut
                }) += 1;
            }
            held += slow.w.trips.iter().filter(|t| t.held.is_some()).count();
            fast.pass(step);
            events += fast.catch_up().events;
            assert_same(&mut fast, &slow, &value, &format!("world {seed}"));
            if dice.chance(1, 2) {
                let (region, who, steps) = worlds::random_command(&value, &mut dice);
                commands += 1;
                slow.command(
                    region,
                    who.unwrap_or(reference::NONE),
                    steps.as_array().unwrap(),
                    commands,
                );
                let answer = fast.ask(CommandSpec {
                    from: "test".into(),
                    region: value["regions"][region]["id"].as_str().unwrap().into(),
                    who: who
                        .map(|w| value["entities"][w]["id"].as_str().unwrap().to_string())
                        .unwrap_or_default(),
                    steps: serde_json::from_value(steps).unwrap(),
                    ..Default::default()
                });
                assert!(matches!(answer, Answer::Did(_)), "world {seed}: {answer:?}");
                fast.catch_up();
                assert_same(&mut fast, &slow, &value, &format!("world {seed}, asked"));
            }
        }
        fast.audit().unwrap();
        refused += fast.state().refused.len();
        for rule in value["rules"].as_array().unwrap() {
            for step in rule["steps"].as_array().unwrap() {
                *kinds
                    .entry(step["do"].as_str().unwrap().into())
                    .or_default() += 1;
            }
        }
    }
    println!(
        "{} worlds, {events} events, {refused} rules being refused, {shut} trips at a shut road and {full} at a full place, {held} held, steps {kinds:?}",
        worlds().count()
    );
    assert!(
        shut > 100 && full > 100 && held > 20,
        "too few trips had to wait: {shut} at a shut road, {full} at a full place, {held} held"
    );
    assert!(
        events > 10_000,
        "the random worlds hardly do anything: {events}"
    );
}

/// A command out of [`worlds::random_command`].
fn command(value: &Value, dice: &mut Dice) -> CommandSpec {
    let (region, who, steps) = worlds::random_command(value, dice);
    CommandSpec {
        from: "test".into(),
        region: value["regions"][region]["id"].as_str().unwrap().into(),
        who: who
            .map(|w| value["entities"][w]["id"].as_str().unwrap().to_string())
            .unwrap_or_default(),
        steps: serde_json::from_value(steps).unwrap(),
        ..Default::default()
    }
}

/// Asking for less than the calendar has got to gets nothing early.
#[test]
fn rules_can_change_in_the_middle_of_catching_up() {
    for seed in worlds() {
        let value = worlds::random(seed);
        let mut changed = value.clone();
        changed["rules"].as_array_mut().unwrap().truncate(1);
        let mut live = world(&value);
        let mut dice = Dice::new(seed, &[9]);
        let from = live.save();
        live.pass(200);
        let few = dice.below(80);
        live.run(|done| done < few);
        live.adopt(&spec(&changed)).unwrap();
        live.catch_up();
        let mut lines = live.take_log();
        lines.push(live.mark(true));
        let mut again = World::open(from, &Providers::default()).unwrap();
        again.replay(&lines).unwrap();
        assert_eq!(again.digest(), live.digest(), "world {seed}");
        live.audit().unwrap();
    }
}

/// The study's own hour, once as the game would live it, once in the fewest
/// goes with a reload now and then, and once by the slow world.
#[test]
fn an_hour_of_two_settlements() {
    let value = hour::world();
    let mut slow = Reference::new(&value);
    let mut near = world(&value);
    let mut far = world(&value);
    let mut on_the_road = usize::MAX;
    for minute in 1..=hour::TICKS / 60 {
        for _ in 0..60 {
            assert_eq!(near.pass(1), 1);
            near.catch_up();
        }
        assert_eq!(far.pass(60), 60);
        if minute % 5 == 0 {
            far.catch_up();
            far = reopened(&mut far);
        }
        slow.run(minute * 60);
        assert_same(&mut near, &slow, &value, "the hour");
        if minute > 2 {
            on_the_road = on_the_road.min(slow.w.trips.len());
        }
        if far.behind() == 0 {
            assert_eq!(near.digest(), far.digest(), "minute {minute}");
        }
    }
    near.audit().unwrap();
    assert!(near.state().refused.values().all(|r| !r.why.is_fault()));
    let people = near.state().entities.iter().filter(|e| e.died.is_none());
    println!(
        "{} people, at least {on_the_road} on the road, {} events, {} KiB of calendar",
        people.count(),
        near.state().done,
        near.queue_bytes() / 1024
    );
    assert!(on_the_road >= 128, "{on_the_road}");
}

/// Through the bytes a save has on disk.
fn reopened(world: &mut World) -> World {
    let saved: Saved = store::copy_from(&store::copy_bytes(&world.save()).unwrap()).unwrap();
    World::open(saved, &Providers::default()).unwrap()
}

/// Worked out in any number of goes, saved and opened again between any two
/// events, with the calendar kept any way: the same world to the last bit.
#[test]
fn stopping_and_reloading_change_nothing() {
    let mut reloads = 0;
    // In 288 somebody is sent off and stopped in one go, then finds a gate
    // shut.
    for seed in worlds().chain([288]) {
        let mut value = worlds::random(seed);
        // Signals that breed signals fill it up and are turned down.
        value["limits"]["pending"] = 300.into();
        let mut straight = world(&value);
        let mut broken = world(&value);
        let mut dice = Dice::new(seed, &[7]);
        for _ in 0..12 {
            let step = 1 + dice.below(60) as i64;
            straight.pass(step);
            straight.catch_up();
            broken.pass(step);
            while broken.behind() > 0 {
                let few = 1 + dice.below(12);
                let mut asked = 0;
                broken.run(|_| {
                    asked += 1;
                    asked <= few
                });
                if dice.chance(1, 3) {
                    let before = broken.digest();
                    broken = reopened(&mut broken);
                    assert_eq!(broken.digest(), before, "world {seed}: a reload changed it");
                    reloads += 1;
                }
                if dice.chance(1, 8) {
                    let ways = [Strategy::Heap, Strategy::Wheel, Strategy::Scan];
                    broken.use_strategy(ways[dice.below(3) as usize]);
                }
            }
            assert_eq!(straight.digest(), broken.digest(), "world {seed}");
            if dice.chance(1, 2) {
                let asked = command(&value, &mut dice);
                assert_eq!(straight.ask(asked.clone()), broken.ask(asked));
            }
        }
        assert_eq!(told(&straight), told(&broken), "world {seed}");
    }
    println!("{reloads} reloads");
}

/// A save and what was written down after it lead to the same world, also
/// when commands came in while it was behind.
#[test]
fn a_journal_leads_back_to_the_same_world() {
    for seed in worlds() {
        let mut value = worlds::random(seed);
        value["limits"]["pending"] = 300.into();
        let mut live = world(&value);
        let mut dice = Dice::new(seed, &[8]);
        let mut from = live.save();
        let mut lines = Vec::new();
        for turn in 0..30 {
            live.pass(dice.below(30) as i64);
            let few = dice.below(40);
            live.run(|done| done < few);
            for _ in 0..dice.below(3) {
                live.ask(command(&value, &mut dice));
            }
            lines.extend(live.take_log());
            if dice.chance(1, 3) {
                lines.push(live.mark(dice.chance(1, 2)));
            }
            if dice.chance(1, 5) {
                lines.push(live.mark(false));
                let mut again = World::open(from.clone(), &Providers::default()).unwrap();
                again.replay(&lines).unwrap();
                assert_eq!(again.clock(), live.clock());
                // One may be further into what they both still have to do.
                let mut ahead = reopened(&mut live);
                ahead.catch_up();
                again.catch_up();
                assert_eq!(again.digest(), ahead.digest(), "world {seed}, turn {turn}");
                from = live.save();
                lines.clear();
            }
        }
    }
}

/// Behind its clock, a world does what it is asked at the moment it has got
/// to, and its journal says so.
#[test]
fn a_command_doesnt_wait_for_the_clock() {
    let mut w = world(&villages());
    let from = w.save();
    w.pass(80);
    w.run(|done| done < 5);
    assert!(w.behind() > 40, "{}", w.behind());
    let had = stock(&mut w, "ashford", "seeds");
    let at = w.tick();
    let answer = w.ask(ask(
        json!([{"do": "make", "resource": "seeds", "amount": "1"}]),
    ));
    let Answer::Did(receipt) = answer else {
        panic!("{answer:?}")
    };
    let Outcome::Done { tick } = receipt.outcome else {
        panic!("it waits: {receipt:?}")
    };
    assert!((at..=at + 1).contains(&tick), "{tick} and it was {at}");
    assert_eq!(stock(&mut w, "ashford", "seeds"), had + 1);
    w.catch_up();
    let mut lines = w.take_log();
    lines.push(w.mark(true));
    let mut again = World::open(from, &Providers::default()).unwrap();
    again.replay(&lines).unwrap();
    assert_eq!(again.digest(), w.digest());

    // The clock waits for a world that can't keep up, and says so.
    assert_eq!(w.pass(1_000), 100);
    assert_eq!((w.pass(5), w.held()), (0, 905));
    w.catch_up();
    assert_eq!(w.pass(5), 5);
}

/// Two villages, the people in them, and what they do for each other.
fn villages() -> Value {
    json!({
        "enabled": true,
        "clock": {"day_ticks": 24, "seed": 5},
        "resources": [{"id": "grain"}, {"id": "tools"}, {"id": "seeds"}],
        "kinds": [{"id": "farmer"}, {"id": "smith"}, {"id": "trader"}],
        "regions": [
            {"id": "ashford", "stock": {"grain": 40, "seeds": 10}, "room": {"grain": 200}},
            {"id": "brook", "stock": {"tools": 6, "grain": 12}},
        ],
        "routes": [{"id": "road", "from": "ashford", "to": "brook", "ticks": 12}],
        "entities": [
            {"id": "mara", "kind": "farmer", "home": "ashford",
                "relations": [{"to": "tobin", "relation": "trust", "value": 3}]},
            {"id": "tobin", "kind": "trader", "home": "ashford", "stock": {"tools": 1}},
            {"id": "ilse", "kind": "smith", "home": "brook"},
        ],
        "rules": [
            {"id": "harvest", "regions": ["ashford"], "trigger": {"on": "every", "ticks": 6}, "quiet": true,
                "steps": [{"do": "make", "resource": "grain", "amount": "5"}]},
            {"id": "forge", "regions": ["brook"], "trigger": {"on": "every", "ticks": 10}, "each": "smith",
                "steps": [{"do": "use", "resource": "grain", "amount": "2"},
                    {"do": "make", "resource": "tools", "amount": "1"}]},
            {"id": "market", "regions": ["ashford"], "trigger": {"on": "every", "ticks": 24, "offset": 7},
                "phase": "leave", "steps": [{"do": "send", "resource": "grain", "amount": "15",
                    "to": "brook", "with": "tobin"}]},
            {"id": "pay", "regions": ["brook"], "trigger": {"on": "arrival", "resource": "grain"},
                "steps": [{"do": "send", "resource": "tools", "amount": "1", "to": "ashford", "with": "them"}]},
            {"id": "storm", "regions": ["ashford"], "trigger": {"on": "random", "rate": "20000"}, "phase": "weather",
                "steps": [{"do": "route", "route": "road", "open": false},
                    {"do": "signal", "signal": "clear", "after": "9"}, {"do": "tell", "message": "storm"}]},
            {"id": "clear", "trigger": {"on": "signal", "signal": "clear"}, "phase": "weather",
                "steps": [{"do": "route", "route": "road", "open": true}]},
        ],
    })
}

fn ask(steps: Value) -> CommandSpec {
    CommandSpec {
        from: "player".into(),
        region: "ashford".into(),
        steps: serde_json::from_value(steps).unwrap(),
        ..Default::default()
    }
}

fn stock(world: &mut World, region: &str, resource: &str) -> i64 {
    let s = world.look();
    let at = s.region(&Id::parse(region).unwrap()).unwrap();
    let resource = s
        .tables
        .resources
        .find(&Id::parse(resource).unwrap())
        .unwrap();
    s.regions[at as usize].stock[resource as usize]
}

/// A repeat gets the first answer, a number can't be used for two things,
/// and one from too long ago is turned down instead of run again.
#[test]
fn a_command_happens_once() {
    let mut value = villages();
    value["limits"] = json!({"receipts": 3});
    let mut w = world(&value);
    let gift = ask(json!([{"do": "make", "resource": "seeds", "amount": "1"}]));
    let first = CommandSpec {
        number: 1,
        ..gift.clone()
    };
    assert!(
        matches!(w.ask(first.clone()), Answer::Did(r) if matches!(r.outcome, Outcome::Done { .. }))
    );
    assert_eq!(stock(&mut w, "ashford", "seeds"), 11);
    let before = w.digest();
    assert!(matches!(w.ask(first.clone()), Answer::Again(_)));
    // After a reload too.
    let mut w = reopened(&mut w);
    assert!(matches!(w.ask(first.clone()), Answer::Again(_)));
    let other = CommandSpec {
        number: 1,
        ..ask(json!([{"do": "make", "resource": "seeds", "amount": "2"}]))
    };
    assert_eq!(w.ask(other), Answer::Reused);
    assert_eq!(w.digest(), before);

    for _ in 0..3 {
        assert!(matches!(w.ask(gift.clone()), Answer::Did(_)));
    }
    assert_eq!(w.ask(first), Answer::Expired);
    assert_eq!(stock(&mut w, "ashford", "seeds"), 14);

    // Once in the world's life, whoever asks and however they number it.
    let quest = CommandSpec {
        once: "first harvest".into(),
        ..gift.clone()
    };
    assert!(matches!(w.ask(quest.clone()), Answer::Did(_)));
    let friend = CommandSpec {
        from: "friend".into(),
        ..quest
    };
    assert!(matches!(w.ask(friend), Answer::Again(_)));
    assert_eq!(stock(&mut w, "ashford", "seeds"), 15);

    let nonsense = ask(json!([{"do": "make", "resource": "gold", "amount": "1"}]));
    let before = w.digest();
    assert!(matches!(w.ask(nonsense), Answer::Invalid(_)));
    assert_eq!(
        w.digest(),
        before,
        "a command that makes no sense used up a number"
    );
}

/// All of a command or none of it, and the refusal says what was missing.
#[test]
fn a_refused_command_leaves_nothing_behind() {
    let mut w = world(&villages());
    let before = seen(&mut w);
    let answer = w.ask(ask(json!([
        {"do": "make", "resource": "seeds", "amount": "5"},
        {"do": "send", "resource": "seeds", "amount": "3", "to": "brook", "with": "tobin"},
        {"do": "use", "resource": "grain", "amount": "41"},
    ])));
    let Answer::Did(receipt) = answer else {
        panic!("{answer:?}")
    };
    assert_eq!(
        receipt.outcome,
        Outcome::Refused {
            tick: 0,
            why: "Ashford has 40 grain and it takes 41".into()
        }
    );
    assert_eq!(seen(&mut w), before);
    w.audit().unwrap();

    // Ashford's harvest is only counted in when somebody looks at it, here
    // halfway through a command that comes to nothing.
    w.pass(30);
    w.catch_up();
    let answer = w.ask(CommandSpec {
        region: "brook".into(),
        ..ask(json!([
            {"do": "make", "resource": "grain", "amount": "1"},
            {"do": "use", "resource": "grain", "amount": "100 + stock.grain@ashford"},
        ]))
    });
    assert!(matches!(
        answer,
        Answer::Did(Receipt {
            outcome: Outcome::Refused { .. },
            ..
        })
    ));
    w.audit().unwrap();
}

/// Work prepared for an earlier owner or an older look at a region is
/// turned down, also when it is back where it was.
#[test]
fn stale_work_is_turned_down() {
    let mut value = villages();
    value["rules"] = json!([]);
    let mut w = world(&value);
    let tobin = Id::parse("tobin").unwrap();
    let at = |w: &World| {
        let s = w.state();
        s.entities[s.entity(&tobin).unwrap() as usize].clone()
    };
    let seen_owner = at(&w).owner;
    let revision = w.state().regions[0].revision;
    let go = |to: &str, from: &str| CommandSpec {
        region: from.into(),
        who: "tobin".into(),
        ..ask(json!([{"do": "travel", "to": to}]))
    };
    w.ask(go("brook", "ashford"));
    w.pass(12);
    w.catch_up();
    w.ask(go("ashford", "brook"));
    w.pass(12);
    w.catch_up();
    assert_eq!(at(&w).place, Place::In(0), "he should be home again");
    let late = CommandSpec {
        who: "tobin".into(),
        seen_owner: Some(seen_owner),
        ..ask(json!([{"do": "make", "resource": "seeds", "amount": "1", "to": "them"}]))
    };
    let refused = |answer: Answer| matches!(answer, Answer::Did(r) if matches!(&r.outcome, Outcome::Refused { why, .. } if why.contains("moved on")));
    assert!(refused(w.ask(late.clone())));
    let late = CommandSpec {
        seen_owner: None,
        seen_region: Some(revision),
        ..late
    };
    assert!(refused(w.ask(late)));
    let fresh = CommandSpec {
        who: "tobin".into(),
        seen_owner: Some(at(&w).owner),
        seen_region: Some(w.state().regions[0].revision),
        ..ask(json!([{"do": "make", "resource": "seeds", "amount": "1", "to": "them"}]))
    };
    assert!(matches!(w.ask(fresh), Answer::Did(r) if matches!(r.outcome, Outcome::Done { .. })));
}

/// New rules hold from here on. What happened stays, what is on its way
/// still arrives, and a save made before works itself out the old way first.
#[test]
fn changed_rules_start_where_the_world_is() {
    let value = villages();
    let mut w = world(&value);
    w.pass(8);
    w.catch_up();
    let kept = w.save();
    assert_eq!(
        w.state().events.iter().count(),
        1,
        "tobin should be on his way"
    );
    let grain = stock(&mut w, "ashford", "grain");
    let mut changed = value.clone();
    changed["rules"][0]["steps"][0]["amount"] = "1".into();
    changed["regions"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "cliff", "stock": {"grain": 9}}));
    assert!(w.adopt(&spec(&changed)).unwrap());
    assert!(
        !w.adopt(&spec(&changed)).unwrap(),
        "adopting twice did something"
    );
    assert_eq!(stock(&mut w, "ashford", "grain"), grain);
    assert_eq!(stock(&mut w, "cliff", "grain"), 9);
    w.pass(4);
    w.catch_up();
    assert_eq!(
        stock(&mut w, "ashford", "grain"),
        grain + 1,
        "its wait should have gone on"
    );
    w.pass(8);
    w.catch_up();
    assert!(stock(&mut w, "brook", "grain") >= 15);
    w.audit().unwrap();
    assert_eq!(w.state().epochs.len(), 1);

    let mut lines = w.take_log();
    lines.push(w.mark(true));
    let mut again = World::open(kept, &Providers::default()).unwrap();
    again.replay(&lines).unwrap();
    assert_eq!(again.digest(), w.digest());

    // Rules that can't run are refused and the old ones go on.
    let mut broken = changed.clone();
    broken["rules"][1]["steps"][0]["resource"] = "gold".into();
    let before = w.digest();
    assert!(w.adopt(&spec(&broken)).is_err());
    assert_eq!(w.digest(), before);
}

/// Time away that made it into the journal is in the world's own notes too,
/// so opening it once more after a crash doesn't count it again.
#[test]
fn time_away_counts_once() {
    let mut value = villages();
    value["clock"] = json!({"away": true, "away_limit": 500});
    let mut live = world(&value);
    live.see(1_000);
    let from = live.save();
    live.take_log();
    live.see(400_000);
    assert_eq!(live.away(300), 300);
    let mut again = World::open(from, &Providers::default()).unwrap();
    again.replay(&live.take_log()).unwrap();
    assert_eq!((again.clock(), again.state().seen), (300, 400_000));
}

/// A rate that changes halfway keeps the odds of the time already waited:
/// how long it takes follows the two rates one after the other.
#[test]
fn a_changing_rate_keeps_the_odds() {
    const WORLDS: usize = 4000;
    // 1 in 100 a tick for 60 ticks, 1 in 25 after that.
    let mut waited: Vec<i64> = (0..WORLDS)
        .map(|seed| {
            let value = json!({
                "enabled": true,
                "clock": {"seed": seed + 1},
                "regions": [{"id": "field", "fields": {"rate": 10_000}}],
                "rules": [{"id": "strike", "trigger": {"on": "random", "rate": "field.rate"},
                        "steps": [{"do": "tell", "message": "strike"}]},
                    {"id": "worse", "trigger": {"on": "every", "ticks": 1_000_000, "offset": 60},
                        "phase": "tell", "steps": [{"do": "set", "field": "rate", "value": "40000"}]}],
            });
            let mut w = world(&value);
            for _ in 0..20 {
                w.pass(100);
                w.catch_up();
            }
            w.notices_since(0).0[0].tick
        })
        .collect();
    waited.sort_unstable();
    // The furthest the two curves come apart (Kolmogorov and Smirnov).
    let expected = |t: f64| 1.0 - (-(0.01 * t.min(60.0) + 0.04 * (t - 60.0).max(0.0))).exp();
    let mut apart: f64 = 0.0;
    for t in 1..400 {
        let seen = waited.partition_point(|w| *w <= t) as f64 / WORLDS as f64;
        apart = apart.max((seen - expected(t as f64)).abs());
    }
    println!("the curves come {apart:.4} apart");
    assert!(apart < 1.63 / (WORLDS as f64).sqrt(), "{apart}");
}

/// Tides, as an engine plugin would add them.
struct Tides;

impl Provider for Tides {
    fn id(&self) -> &str {
        "tides:pull"
    }

    fn version(&self) -> u32 {
        1
    }

    fn declare(&self, settings: &Value, touches: &mut Declared) -> Result<(), String> {
        touches.writes("seeds")?;
        if settings["honest"] != false {
            touches.reads("grain")?;
        }
        Ok(())
    }

    fn run(&self, _: &Value, call: &mut Call) -> Result<(), Refusal> {
        call.make("seeds", 1, "here")?;
        let grain = call.stock("grain", "here")?;
        if grain > 1000 {
            return Err(call.refuse("The barn is full"));
        }
        call.make("seeds", grain % 3, "here")?;
        Ok(())
    }
}

/// Rust rules run like any other, and one that reaches past what it said
/// changes nothing.
#[test]
fn a_provider_stays_within_what_it_declared() {
    let mut providers = Providers::default();
    providers.add(Tides);
    let with = |settings: Value| {
        let mut value = villages();
        value["rules"] = json!([{"id": "tide", "regions": ["ashford"], "provider": "tides:pull",
            "settings": settings, "trigger": {"on": "every", "ticks": 5}}]);
        value
    };
    let mut w = World::new(&spec(&with(json!({}))), &providers).unwrap();
    w.pass(10);
    w.catch_up();
    assert_eq!(stock(&mut w, "ashford", "seeds"), 14);
    let saved = w.save();
    assert!(World::open(saved.clone(), &Providers::default()).is_err());
    assert!(World::open(saved, &providers).is_ok());

    let mut w = World::new(&spec(&with(json!({"honest": false}))), &providers).unwrap();
    w.pass(10);
    w.catch_up();
    assert_eq!(stock(&mut w, "ashford", "seeds"), 10);
    let (_, refused) = w.state().refused.iter().next().unwrap();
    assert_eq!(refused.times, 2);
    assert!(
        refused
            .why
            .explain(w.state())
            .contains("without declaring it")
    );
}

// ── On disk ─────────────────────────────────────────────────────────────

fn open(dir: &std::path::Path) -> Result<(Store, World, Option<String>), Trouble> {
    let (store, opened) = Store::open(dir, &Providers::default())?;
    let opened = opened.expect("there is a world");
    Ok((store, opened.world, opened.repaired))
}

/// Two copies and a journal after each, and the world they lead to.
fn kept(dir: &std::path::Path) -> (World, Vec<Logged>) {
    let value = villages();
    let mut w = world(&value);
    let (mut store, none) = Store::open(dir, &Providers::default()).unwrap();
    assert!(none.is_none());
    store.keep(vec![], &w.save()).unwrap();
    let mut last = Vec::new();
    for round in 0..2 {
        for _ in 0..5 {
            w.pass(9);
            w.catch_up();
            w.ask(ask(
                json!([{"do": "make", "resource": "seeds", "amount": "1"}]),
            ));
            last = w.take_log();
            last.push(w.mark(true));
            store.append(last.clone()).unwrap();
        }
        if round == 0 {
            store.keep(vec![], &w.save()).unwrap();
        }
    }
    (w, last)
}

fn newest(dir: &std::path::Path, kind: &str) -> std::path::PathBuf {
    (0..10)
        .rev()
        .map(|n| dir.join(format!("{kind}{n}")))
        .find(|p| p.exists())
        .unwrap()
}

#[test]
fn a_kept_world_opens_as_it_was() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path().join("world");
    let (mut w, _) = kept(&dir);
    let (store, mut again, repaired) = open(&dir).unwrap();
    assert_eq!(again.digest(), w.digest());
    assert_eq!(repaired, None);
    // One game at a time.
    assert!(matches!(open(&dir), Err(Trouble::Taken)));
    drop(store);
    open(&dir).unwrap();
}

/// Cut short at every possible byte of the last write, it opens as it was
/// before or after that write and never anything else.
#[test]
fn half_a_write_never_counts() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path().join("world");
    let (mut w, last) = kept(&dir);
    let path = newest(&dir, "since-");
    let whole = std::fs::read(&path).unwrap();
    let lines: Vec<usize> = whole
        .iter()
        .enumerate()
        .filter(|(_, b)| **b == b'\n')
        .map(|(i, _)| i + 1)
        .collect();
    let settled = lines[lines.len() - 1 - last.len()];
    for cut in (settled..=whole.len()).step_by(3).chain([whole.len()]) {
        let copy = tempfile::tempdir().unwrap();
        for file in std::fs::read_dir(&dir).unwrap().flatten() {
            std::fs::copy(file.path(), copy.path().join(file.file_name())).unwrap();
        }
        std::fs::write(newest(copy.path(), "since-"), &whole[..cut]).unwrap();
        let (store, mut again, repaired) = open(copy.path()).unwrap();
        assert_eq!(repaired.is_some(), !lines.contains(&cut), "cut at {cut}");
        if cut == whole.len() {
            assert_eq!(again.digest(), w.digest());
        }
        again.audit().unwrap();
        // And it goes on from there.
        drop(store);
        let (_, mut third, repaired) = open(copy.path()).unwrap();
        assert_eq!(repaired, None);
        assert_eq!(third.digest(), again.digest());
    }
}

/// A newest copy that went bad is worked out again from the one before.
/// Damage nothing can make up for is said out loud, and the files stay.
#[test]
fn damage_is_repaired_or_reported() {
    let dir = tempfile::tempdir().unwrap();
    let whole = dir.path().join("whole");
    let (mut w, _) = kept(&whole);
    let damaged = |hurt: &dyn Fn(&std::path::Path)| {
        let copy = dir.path().join("copy");
        let _ = std::fs::remove_dir_all(dir.path().join("copy"));
        std::fs::create_dir(&copy).unwrap();
        for file in std::fs::read_dir(&whole).unwrap().flatten() {
            std::fs::copy(file.path(), copy.join(file.file_name())).unwrap();
        }
        hurt(&copy);
        let before: Vec<_> = names(&copy);
        let result = open(&copy);
        if result.is_err() {
            assert_eq!(names(&copy), before, "a refused world's files changed");
        }
        result
    };
    fn names(dir: &std::path::Path) -> Vec<(String, Vec<u8>)> {
        let mut list: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| {
                (
                    e.file_name().to_string_lossy().into_owned(),
                    std::fs::read(e.path()).unwrap(),
                )
            })
            .collect();
        list.sort();
        list
    }
    let flip = |path: std::path::PathBuf, at: usize| {
        let mut bytes = std::fs::read(&path).unwrap();
        let at = at.min(bytes.len() - 1);
        bytes[at] ^= 4;
        std::fs::write(path, bytes).unwrap();
    };

    let (_, mut again, repaired) = damaged(&|dir| flip(newest(dir, "world-"), 200)).unwrap();
    assert_eq!(again.digest(), w.digest());
    assert!(repaired.unwrap().contains("worked out again"));

    let both = damaged(&|dir| {
        flip(newest(dir, "world-"), 200);
        flip(dir.join("world-1"), 200);
    });
    assert!(matches!(both, Err(Trouble::Broken(_))));
    let middle = damaged(&|dir| flip(newest(dir, "since-"), 120));
    assert!(matches!(middle, Err(Trouble::Broken(_))));
    // Still a line that reads well, with another number in it.
    let altered = damaged(&|dir| {
        let path = newest(dir, "since-");
        let mut bytes = std::fs::read(&path).unwrap();
        let line = bytes.windows(7).position(|w| w == b"\"clock\"").unwrap();
        let end = line + bytes[line..].iter().position(|b| *b == b'\n').unwrap();
        let digit = (line..end).rfind(|at| bytes[*at].is_ascii_digit()).unwrap();
        bytes[digit] ^= 1;
        std::fs::write(path, bytes).unwrap();
    });
    assert!(matches!(altered, Err(Trouble::Broken(_))));
    let gone = damaged(&|dir| std::fs::remove_file(newest(dir, "since-")).unwrap());
    assert!(matches!(gone, Err(Trouble::Broken(_))));
    let alone = damaged(&|dir| {
        std::fs::remove_file(dir.join("world-1")).unwrap();
        std::fs::remove_file(dir.join("world-2")).unwrap();
    });
    assert!(matches!(alone, Err(Trouble::Broken(_))));

    // Starting over keeps every file of it and never clears it away.
    let copy = dir.path().join("copy");
    for _ in 0..6 {
        let mut store = Store::start_over(&copy).unwrap();
        store.keep(vec![], &world(&villages()).save()).unwrap();
    }
    assert!(dir.path().join("copy.damaged-1/since-2").exists());
    assert_eq!(
        beside(&copy, "copy.aside-"),
        ["copy.aside-3", "copy.aside-4", "copy.aside-5"]
    );
    assert!(store::delete(&copy).unwrap());
    assert_eq!(beside(&copy, "copy.aside-").len(), 0);
}

fn beside(dir: &std::path::Path, kind: &str) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir.parent().unwrap())
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with(kind))
        .collect();
    names.sort();
    names
}

/// A world that is started over is where it was until the new one is kept,
/// and nobody else gets in between.
#[test]
fn starting_over_loses_nothing_until_it_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path().join("world");
    let (mut w, _) = kept(&dir);
    // Turned back before anything was saved.
    let store = Store::start_over(&dir).unwrap();
    assert!(matches!(open(&dir), Err(Trouble::Taken)));
    assert!(matches!(Store::start_over(&dir), Err(Trouble::Taken)));
    drop(store);
    let (store, mut again, _) = open(&dir).unwrap();
    assert_eq!(again.digest(), w.digest());
    assert!(matches!(Store::start_over(&dir), Err(Trouble::Taken)));
    assert_eq!(beside(&dir, "world.aside-").len(), 0);
    drop(store);

    // Lines of the new one never end up in the journal of the old.
    let mut store = Store::start_over(&dir).unwrap();
    let mut new = world(&villages());
    new.pass(50);
    new.catch_up();
    let line = new.mark(true);
    assert!(store.append(vec![line]).is_err());
    assert!(store.needs_copy());
    store.keep(vec![], &new.save()).unwrap();
    // The folder was moved, and it is still this one's.
    assert!(matches!(open(&dir), Err(Trouble::Taken)));
    drop(store);
    let (_, mut again, _) = open(&dir).unwrap();
    assert_eq!(again.digest(), new.digest());
    let (_, mut old, _) = open(&dir.with_file_name("world.aside-1")).unwrap();
    assert_eq!(old.digest(), w.digest());

    // Deleted under the run, it begins again where it is.
    let (mut store, mut live, _) = open(&dir).unwrap();
    store::delete(&dir).unwrap();
    live.pass(5);
    live.catch_up();
    store.keep(vec![], &live.save()).unwrap();
    drop(store);
    let (_, mut again, _) = open(&dir).unwrap();
    assert_eq!(again.digest(), live.digest());
}

/// The oldest one goes, also when an earlier clearing was cut short.
#[test]
fn the_oldest_world_put_aside_goes_first() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path().join("world");
    let over = || {
        let mut store = Store::start_over(&dir).unwrap();
        store.keep(vec![], &world(&villages()).save()).unwrap();
    };
    (0..5).for_each(|_| over());
    assert_eq!(
        beside(&dir, "world.aside-"),
        ["world.aside-2", "world.aside-3", "world.aside-4"]
    );
    std::fs::remove_dir_all(dir.with_file_name("world.aside-3")).unwrap();
    over();
    assert_eq!(
        beside(&dir, "world.aside-"),
        ["world.aside-2", "world.aside-4", "world.aside-5"]
    );
    over();
    assert_eq!(
        beside(&dir, "world.aside-"),
        ["world.aside-4", "world.aside-5", "world.aside-6"]
    );
}

/// A disk that says no is reported, and nothing is lost once it says yes.
#[test]
fn a_full_disk_is_survived() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path().join("world");
    let mut w = world(&villages());
    let (mut store, _) = Store::open(&dir, &Providers::default()).unwrap();
    store.keep(vec![], &w.save()).unwrap();
    let mut keeper = Keeper::new(store).unwrap();
    // Nothing can be renamed over a folder with something in it.
    std::fs::create_dir_all(dir.join("world-2/in the way")).unwrap();
    w.pass(30);
    w.catch_up();
    let line = w.mark(true);
    let ticket = keeper.keep(vec![line], w.save());
    let wait = |keeper: &Keeper, until: &dyn Fn(&Keeper) -> bool| {
        for _ in 0..500 {
            if until(keeper) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("the keeper never got there: {:?}", keeper.trouble());
    };
    wait(&keeper, &|k| k.trouble().is_some());
    assert!(keeper.written() < ticket);
    std::fs::remove_dir_all(dir.join("world-2")).unwrap();
    w.pass(30);
    w.catch_up();
    let line = w.mark(true);
    let ticket = keeper.append(vec![line]);
    wait(&keeper, &|k| k.written() == ticket);
    assert_eq!(keeper.trouble(), None);
    keeper.finish().unwrap();
    let (_, mut again, _) = open(&dir).unwrap();
    assert_eq!(again.digest(), w.digest());
}

/// A copy that can't be written leaves its journal right: what was asked
/// stands in it once.
#[test]
fn a_copy_that_fails_repeats_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path().join("world");
    let mut w = world(&villages());
    let (mut store, _) = Store::open(&dir, &Providers::default()).unwrap();
    store.keep(vec![], &w.save()).unwrap();
    let mut keeper = Keeper::new(store).unwrap();
    std::fs::create_dir_all(dir.join("world-2/in the way")).unwrap();
    let sow = |w: &mut World| {
        w.pass(7);
        w.catch_up();
        w.ask(ask(
            json!([{"do": "make", "resource": "seeds", "amount": "1"}]),
        ));
        w.take_log()
    };
    let lines = sow(&mut w);
    keeper.keep(lines, w.save());
    let lines = sow(&mut w);
    keeper.append(lines);
    let mut lines = sow(&mut w);
    lines.push(w.mark(true));
    keeper.append(lines);
    keeper.finish().unwrap();
    std::fs::remove_dir_all(dir.join("world-2")).unwrap();
    let (_, mut again, repaired) = open(&dir).unwrap();
    assert_eq!(repaired, None);
    assert_eq!(again.digest(), w.digest());
}

/// After a repair the copy to fall back on is a good one again.
#[test]
fn a_repaired_world_can_be_repaired_again() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path().join("world");
    let (mut w, _) = kept(&dir);
    for _ in 0..3 {
        let path = newest(&dir, "world-");
        let mut bytes = std::fs::read(&path).unwrap();
        bytes[200] ^= 4;
        std::fs::write(path, bytes).unwrap();
        let (_, mut again, repaired) = open(&dir).unwrap();
        assert!(repaired.unwrap().contains("worked out again"));
        assert_eq!(again.digest(), w.digest());
    }
}

/// A browser's storage: names, and a write that fails at some point.
#[derive(Clone, Default)]
struct Names(std::rc::Rc<std::cell::RefCell<(BTreeMap<String, String>, usize)>>);

impl Names {
    /// Writes that go well before one doesn't.
    fn fail_after(&self, writes: usize) {
        self.0.borrow_mut().1 = writes + 1;
    }

    fn turn(&self) -> Result<(), String> {
        let left = &mut self.0.borrow_mut().1;
        match *left {
            0 => Ok(()),
            1 => Err("no room".to_string()),
            _ => {
                *left -= 1;
                Ok(())
            }
        }
    }
}

impl Shelf for Names {
    fn get(&self, name: &str) -> Result<Option<String>, String> {
        Ok(self.0.borrow().0.get(name).cloned())
    }
    fn set(&self, name: &str, text: &str) -> Result<(), String> {
        self.turn()?;
        self.0.borrow_mut().0.insert(name.into(), text.into());
        Ok(())
    }
    fn remove(&self, name: &str) -> Result<(), String> {
        self.turn()?;
        self.0.borrow_mut().0.remove(name);
        Ok(())
    }
}

/// In a browser too, what was said to be saved is there, wherever the page
/// was closed or the storage ran full.
#[test]
fn a_browser_keeps_a_world_as_well() {
    let none = Providers::default();
    let mut turn = 0;
    for fail in 0..40 {
        let names = Names::default();
        let (mut store, there) = TextStore::open(names.clone(), "a", "one", &none).unwrap();
        assert!(there.is_none());
        let mut w = world(&villages());
        store.keep(&w.save()).unwrap();
        let mut safe = w.digest();
        names.fail_after(fail);
        for round in 0..20 {
            w.pass(9);
            w.catch_up();
            w.ask(ask(
                json!([{"do": "make", "resource": "seeds", "amount": "1"}]),
            ));
            let mut lines = w.take_log();
            lines.push(w.mark(true));
            let kept = if round % 5 == 4 {
                store.keep(&w.save())
            } else {
                store.append(&lines)
            };
            if kept.is_err() {
                assert!(store.needs_copy());
                break;
            }
            safe = w.digest();
            turn += 1;
        }
        names.0.borrow_mut().1 = 0;
        let (_, opened) = TextStore::open(names, "a", "two", &none).unwrap();
        assert_eq!(opened.unwrap().world.digest(), safe, "failed at {fail}");
    }
    assert!(turn > 100, "{turn}");
}

/// The tab that opened a world last has it. The one before is told, and
/// writes nothing over it.
#[test]
fn a_second_tab_takes_the_world_over() {
    let none = Providers::default();
    let names = Names::default();
    let (mut one, _) = TextStore::open(names.clone(), "a", "one", &none).unwrap();
    let mut w = world(&villages());
    one.keep(&w.save()).unwrap();
    w.pass(9);
    w.catch_up();
    let line = w.mark(true);
    one.append(&[line]).unwrap();

    let (mut two, opened) = TextStore::open(names.clone(), "a", "two", &none).unwrap();
    let mut other = opened.unwrap().world;
    assert_eq!(other.digest(), w.digest());
    w.pass(9);
    w.catch_up();
    let line = w.mark(true);
    assert_eq!(one.append(&[line]), Err(Trouble::Elsewhere));
    assert_eq!(one.keep(&w.save()), Err(Trouble::Elsewhere));
    other.pass(20);
    other.catch_up();
    let line = other.mark(true);
    two.append(&[line]).unwrap();

    // Started over, the old one is put aside, not lost.
    let mut three = TextStore::start_over(names.clone(), "a", "three");
    let old = names.get("blockloom-living:a").unwrap();
    three.keep(&world(&villages()).save()).unwrap();
    assert_eq!(names.get("blockloom-living-aside:a").unwrap(), old);
    let (_, opened) = TextStore::open(names.clone(), "a", "four", &none).unwrap();
    assert_eq!(opened.unwrap().world.tick(), 0);

    // Damage is said, and stays as it is.
    names
        .set("blockloom-living:a", "four 00000000 AAAA")
        .unwrap();
    assert!(matches!(
        TextStore::open(names.clone(), "a", "five", &none),
        Err(Trouble::Broken(_))
    ));
    shelf::delete(&names, "a");
    assert!(names.0.borrow().0.is_empty());
}

const CHILD: &str = "BLOCKLOOM_LIVING_CHILD";

/// Not a test of its own: what [`killed_at_any_moment`] kills. Lives on and
/// writes, and says each time what it can't lose any more.
#[test]
fn a_world_to_kill() {
    let Some(dir) = std::env::var_os(CHILD) else {
        return;
    };
    let (store, opened) = Store::open(dir.as_ref(), &Providers::default()).unwrap();
    let fresh = opened.is_none();
    let mut w = opened.map_or_else(|| world(&villages()), |o| o.world);
    let mut store = store;
    if fresh {
        store.keep(vec![], &w.save()).unwrap();
    }
    let mut keeper = Keeper::new(store).unwrap();
    let mut said = Vec::new();
    let mut told = 0;
    for turn in 1..u64::MAX {
        w.pass(7);
        w.catch_up();
        w.ask(ask(
            json!([{"do": "make", "resource": "seeds", "amount": "1"}]),
        ));
        let mut lines = w.take_log();
        lines.push(w.mark(true));
        let ticket = if turn % 9 == 0 {
            keeper.keep(lines, w.save())
        } else {
            keeper.append(lines)
        };
        said.push((
            ticket,
            w.tick(),
            stock(&mut w, "ashford", "seeds"),
            w.digest(),
        ));
        while keeper.given() - keeper.written() > 3 {
            std::thread::yield_now();
        }
        let safe = keeper.written();
        for (ticket, tick, seeds, digest) in &said[told..] {
            if *ticket <= safe {
                println!("safe {tick} {seeds} {digest}");
                told += 1;
            }
        }
    }
}

/// Killed at any moment, ten times over: what was said to be safe is there,
/// nothing is there twice, and the world is one it really was in.
#[test]
#[cfg(not(target_arch = "wasm32"))]
fn killed_at_any_moment() {
    use std::io::{BufRead, BufReader};
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path().join("world");
    let mut dice = Dice::new(3, &[]);
    let mut last = 0;
    for _ in 0..10 {
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "a_world_to_kill", "--nocapture"])
            .env(CHILD, &dir)
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let mut safe = Vec::new();
        let enough = 3 + dice.below(40) as usize;
        for line in lines.by_ref() {
            let line = line.unwrap();
            if let Some(line) = line.split("safe ").nth(1) {
                safe.push(line.to_string());
                if safe.len() >= enough {
                    break;
                }
            }
        }
        std::thread::sleep(std::time::Duration::from_micros(dice.below(3000)));
        child.kill().unwrap();
        child.wait().unwrap();
        safe.extend(
            lines
                .map_while(Result::ok)
                .filter_map(|l| l.split("safe ").nth(1).map(str::to_string)),
        );
        let promised: Vec<&str> = safe.last().unwrap().split(' ').collect();
        let (tick, seeds): (i64, i64) =
            (promised[0].parse().unwrap(), promised[1].parse().unwrap());
        let (_, mut again, _) = open(&dir).unwrap();
        assert!(again.tick() >= tick, "{} is before {tick}", again.tick());
        // One seed every seven ticks, no more and no less.
        assert_eq!(stock(&mut again, "ashford", "seeds"), 10 + again.tick() / 7);
        assert!(stock(&mut again, "ashford", "seeds") >= seeds);
        again.audit().unwrap();
        // The same as one that was never stopped.
        let mut straight = world(&villages());
        while straight.tick() < again.tick() {
            straight.pass(7);
            straight.catch_up();
            straight.ask(ask(
                json!([{"do": "make", "resource": "seeds", "amount": "1"}]),
            ));
        }
        assert_eq!(again.digest(), straight.digest());
        assert!(again.tick() > last);
        last = again.tick();
    }
    println!("killed 10 times by tick {last}");
}

/// The inspector says where everybody is, what happened and what is stuck,
/// and looking changes nothing.
#[test]
fn the_inspector_says_why() {
    let mut w = world(&villages());
    w.ask(ask(
        json!([{"do": "route", "route": "road", "open": false}]),
    ));
    w.pass(7);
    w.catch_up();
    let before = w.digest();
    let focus = Focus {
        region: "ashford".into(),
        person: "tobin".into(),
    };
    let report = w.report(&focus);
    assert_eq!(w.digest(), before);
    let blocked = &report.overview.blocked[0];
    assert_eq!(blocked.what, "Market");
    assert_eq!(blocked.why, "The route Road is closed");
    assert_eq!(report.region.as_ref().unwrap().rules[0].next, Some(12));
    assert!(report.region.unwrap().rules[0].at_once);

    w.ask(ask(json!([
        {"do": "route", "route": "road", "open": true},
        {"do": "send", "resource": "seeds", "amount": "2", "to": "brook", "with": "tobin"},
        {"do": "route", "route": "road", "open": false}])));
    w.pass(12);
    w.catch_up();
    let report = w.report(&focus);
    let tobin = report.person.unwrap();
    assert_eq!(tobin.line.place, "at the gate of Brook");
    assert_eq!(tobin.trip.unwrap().waits, "The route Road is closed");
    assert!(
        tobin.life[0]
            .text
            .contains("Tobin with 2 seeds left for Brook"),
        "{:?}",
        tobin.life
    );
    let line: Report =
        serde_json::from_str(&serde_json::to_string(&w.report(&focus)).unwrap()).unwrap();
    assert_eq!(line, w.report(&focus));
}
