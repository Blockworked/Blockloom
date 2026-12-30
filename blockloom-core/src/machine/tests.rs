use super::check::{compile, troubles};
use super::run::*;
use super::solve::*;
use super::spec::*;

pub(super) fn control(id: &str, press: Press, place: &str) -> Part {
    Part::new(
        id,
        "",
        id,
        Does::Control(Control {
            press,
            place: place.into(),
            ..Control::default()
        }),
    )
}

pub(super) fn door(id: &str) -> Part {
    let stop = |id: &str, at| Stop { id: id.into(), at };
    Part::new(
        id,
        "",
        id,
        Does::Mover(Box::new(Mover {
            stops: vec![stop("closed", 0.0), stop("open", 2.0)],
            ..Mover::default()
        })),
    )
}

pub(super) fn plate(id: &str, takes: &str, place: &str) -> Part {
    Part::new(
        id,
        "",
        id,
        Does::Plate(Plate {
            takes: takes.into(),
            place: place.into(),
            ..Plate::default()
        }),
    )
}

pub(super) fn logic(id: &str, op: LogicOp) -> Part {
    Part::new(id, "", "", Does::Logic(Logic { op, seconds: 0.5 }))
}

pub(super) fn store(id: &str, amount: u32, capacity: u32) -> Part {
    Part::new(
        id,
        "",
        "",
        Does::Store(Store {
            amount,
            capacity,
            ..Store::default()
        }),
    )
}

pub(super) fn place(id: &str) -> Place {
    Place {
        id: id.into(),
        ..Place::default()
    }
}

pub(super) fn way(id: &str, from: &str, to: &str, when: &[Term]) -> Way {
    Way {
        id: id.into(),
        from: from.into(),
        to: to.into(),
        both: true,
        when: when.to_vec(),
        no_cargo: false,
    }
}

/// A lever that opens a door between a hall and a vault.
pub(super) fn simple() -> MachineSpec {
    let mut spec = MachineSpec {
        parts: vec![control("lever", Press::Toggle, "hall"), door("door")],
        places: vec![place("hall"), place("vault")],
        ways: vec![way(
            "doorway",
            "hall",
            "vault",
            &[Term::new("door", "open")],
        )],
        start: "hall".into(),
        goal: vec![Term::new("vault", "here")],
        ..MachineSpec::default()
    };
    spec.wire(("lever", "on"), ("door", "drive"));
    spec
}

fn work(part: &str) -> Act {
    Act::Work { part: part.into() }
}

fn send(part: &str, to: &str) -> Act {
    Act::Send {
        part: part.into(),
        to: to.into(),
    }
}

fn ask(by: &str, act: Act, ticket: u64) -> Ask {
    Ask {
        by: by.into(),
        act,
        ticket: Some(ticket),
        seen: None,
        may: Ok(()),
    }
}

fn plan(spec: &MachineSpec) -> super::Plan {
    compile(spec).unwrap_or_else(|t| panic!("{t:?}")).0
}

fn word(ideal: &Ideal, part: &str) -> String {
    ideal.run.word(ideal.plan, ideal.plan.part(part).unwrap())
}

fn look(spec: &MachineSpec) -> Verdict {
    solve(&plan(spec), Tags::of(spec), Budget::default())
}

#[test]
fn a_lever_opens_a_door_and_the_door_says_so_only_once_it_is_there() {
    let plan = plan(&simple());
    let mut ideal = Ideal::new(&plan);
    assert!(ideal.settle(true));
    assert_eq!(word(&ideal, "door"), "closed");
    assert!(ideal.ask(work("lever")).ok);
    ideal.step(Vec::new());
    assert_eq!(word(&ideal, "door"), "moving");
    ideal.settle(true);
    assert_eq!(word(&ideal, "door"), "open");
    let arrived = ideal
        .events
        .iter()
        .filter(|e| matches!(e.what, What::Arrived { .. }));
    assert_eq!(arrived.count(), 1);
}

#[test]
fn nothing_is_known_of_a_door_until_it_was_measured() {
    let plan = plan(&simple());
    let mut run = Run::new(&plan);
    let told = Told {
        seconds: 0.05,
        ..Told::default()
    };
    for _ in 0..10 {
        run.step(&plan, &told);
        assert_eq!(run.word(&plan, 1), "unknown");
    }
    for _ in 0..60 {
        run.step(&plan, &told);
    }
    assert_eq!(run.word(&plan, 1), "stuck");
    assert_eq!(run.why(1), "door can't be found");
}

#[test]
fn a_door_held_shut_goes_back_and_never_claims_to_have_arrived() {
    let plan = plan(&simple());
    let mut run = Run::new(&plan);
    let mut events = Vec::new();
    let mut asks = vec![ask("a", work("lever"), 1)];
    for n in 0..200 {
        let told = Told {
            seconds: 0.05,
            // A crate stops it 0.3 m on.
            movers: [(
                1,
                Measure {
                    at: run.movers[&1].set.min(0.3),
                    ..Measure::default()
                },
            )]
            .into(),
            asks: if n == 20 {
                std::mem::take(&mut asks)
            } else {
                Vec::new()
            },
            ..Told::default()
        };
        events.extend(run.step(&plan, &told).events);
        if n > 20 {
            assert_ne!(run.word(&plan, 1), "open");
        }
    }
    assert!(events.iter().any(|e| e.what == What::GaveIn), "{events:?}");
    assert!(
        events
            .iter()
            .any(|e| matches!(&e.what, What::Arrived { at, .. } if at == "closed"))
    );
}

#[test]
fn the_same_number_twice_works_a_lever_once() {
    let plan = plan(&simple());
    let mut ideal = Ideal::new(&plan);
    ideal.settle(true);
    let first = ideal.step(vec![ask("a", work("lever"), 7), ask("a", work("lever"), 7)]);
    assert!(first.answers.iter().all(|(_, a)| a.ok));
    assert_eq!(word(&ideal, "lever"), "on");
    // Someone else's 7 is another ask, and something else under it is turned down.
    assert!(ideal.step(vec![ask("b", work("lever"), 7)]).answers[0].1.ok);
    assert_eq!(word(&ideal, "lever"), "off");
    let other = ideal.step(vec![ask("a", send("door", "open"), 7)]);
    assert!(other.answers[0].1.why.contains("something else"));
    // Whoever lost the right to ask isn't told what became of it.
    let mut lost = ask("a", work("lever"), 7);
    lost.may = Err("You left".into());
    assert_eq!(
        ideal.step(vec![lost]).answers[0].1.why,
        "You can't do that here"
    );
    // One that is too old is never done again.
    for n in 8..200 {
        ideal.step(vec![ask("a", work("nothing"), n)]);
    }
    let old = ideal.step(vec![ask("a", work("lever"), 7)]);
    assert!(old.answers[0].1.why.contains("too old"));
    assert_eq!(word(&ideal, "lever"), "off");
}

#[test]
fn what_was_worked_out_from_older_wiring_is_turned_down() {
    let mut spec = simple();
    spec.live_wires = true;
    let plan = plan(&spec);
    let mut ideal = Ideal::new(&plan);
    ideal.settle(true);
    let seen = ideal.run.wiring(&plan);
    let wire = spec.wires[0].id.clone();
    assert!(
        ideal
            .ask(Act::Wire {
                wire: wire.clone(),
                cut: true
            })
            .ok
    );
    let mut stale = ask("a", work("lever"), 1);
    stale.seen = Some(seen);
    let answer = ideal.step(vec![stale]).answers[0].1.clone();
    assert!(
        !answer.ok && answer.why.contains("wiring changed"),
        "{answer:?}"
    );
    // Cut, the lever moves nothing. Mended, the door follows again.
    assert!(ideal.ask(work("lever")).ok);
    ideal.settle(true);
    assert_eq!(word(&ideal, "door"), "closed");
    assert!(ideal.ask(Act::Wire { wire, cut: false }).ok);
    ideal.settle(true);
    assert_eq!(word(&ideal, "door"), "open");
}

fn airlock() -> MachineSpec {
    let mut spec = MachineSpec {
        parts: vec![
            control("a", Press::Toggle, ""),
            control("b", Press::Toggle, ""),
            door("inner"),
            door("outer"),
        ],
        rules: vec![Rule {
            id: "airlock".into(),
            label: "one door at a time".into(),
            never: vec![
                Term {
                    part: "inner".into(),
                    is: "closed".into(),
                    not: true,
                },
                Term {
                    part: "outer".into(),
                    is: "closed".into(),
                    not: true,
                },
            ],
        }],
        ..MachineSpec::default()
    };
    spec.wire(("a", "on"), ("inner", "drive"));
    spec.wire(("b", "on"), ("outer", "drive"));
    spec
}

#[test]
fn both_doors_of_an_airlock_are_never_open_even_halfway() {
    let plan = plan(&airlock());
    let mut ideal = Ideal::new(&plan);
    ideal.settle(true);
    ideal.step(vec![ask("x", work("a"), 1), ask("y", work("b"), 1)]);
    let mut both = false;
    for _ in 0..300 {
        ideal.step(Vec::new());
        both |= word(&ideal, "inner") != "closed" && word(&ideal, "outer") != "closed";
    }
    assert!(!both);
    assert_eq!(
        (word(&ideal, "inner"), word(&ideal, "outer")),
        ("open".into(), "closed".into())
    );
    assert_eq!(ideal.run.why(3), "one door at a time");
    // The other goes as soon as it may.
    ideal.ask(work("a"));
    ideal.settle(true);
    assert_eq!(
        (word(&ideal, "inner"), word(&ideal, "outer")),
        ("closed".into(), "open".into())
    );
}

fn paid() -> MachineSpec {
    let mut spec = MachineSpec {
        parts: vec![store("cell", 1, 4), door("gate"), door("hatch")],
        ..MachineSpec::default()
    };
    for id in ["gate", "hatch"] {
        if let Does::Mover(mover) = &mut spec.part_mut(id).unwrap().does {
            mover.cost = Cost {
                amount: 1,
                to: vec!["open".into()],
            };
        }
        spec.wire(("cell", "take"), (id, "power"));
    }
    spec
}

#[test]
fn one_charge_opens_one_gate_and_is_used_up_only_when_it_is_open() {
    let plan = plan(&paid());
    let mut ideal = Ideal::new(&plan);
    ideal.settle(true);
    let did = ideal.step(vec![
        ask("a", send("gate", "open"), 1),
        ask("b", send("hatch", "open"), 1),
    ]);
    assert!(did.answers[0].1.ok);
    ideal.step(Vec::new());
    assert_eq!(
        (word(&ideal, "cell"), ideal.run.memory[0].held),
        ("1".into(), 1)
    );
    assert!(
        ideal.run.why(2).contains("needs 1 charge"),
        "{}",
        ideal.run.why(2)
    );
    ideal.settle(true);
    assert_eq!(
        (word(&ideal, "cell"), ideal.run.memory[0].held),
        ("0".into(), 0)
    );
    assert_eq!(
        (word(&ideal, "gate"), word(&ideal, "hatch")),
        ("open".into(), "closed".into())
    );
}

#[test]
fn calling_it_back_gives_the_charge_back() {
    let plan = plan(&paid());
    let mut ideal = Ideal::new(&plan);
    ideal.settle(true);
    ideal.ask(send("gate", "open"));
    for _ in 0..10 {
        ideal.step(Vec::new());
    }
    assert_eq!(ideal.run.memory[0].held, 1);
    assert!(
        ideal
            .ask(Act::Cancel {
                part: "gate".into()
            })
            .ok
    );
    ideal.settle(true);
    assert_eq!(
        (word(&ideal, "gate"), word(&ideal, "cell")),
        ("closed".into(), "1".into())
    );
    assert_eq!(ideal.run.memory[0].held, 0);
}

#[test]
fn a_save_made_halfway_carries_on_without_paying_twice() {
    let plan = plan(&paid());
    let mut ideal = Ideal::new(&plan);
    ideal.settle(true);
    ideal.step(vec![ask("a", send("gate", "open"), 1)]);
    for _ in 0..12 {
        ideal.step(Vec::new());
    }
    let text = serde_json::to_string(&ideal.run.save(&plan)).unwrap();
    let before = ideal.run.movers[&1].go;
    let saved = serde_json::from_str(&text).unwrap();
    let mut again = Ideal::new(&plan);
    again.run = Run::resume(&plan, saved).unwrap();
    assert_eq!(word(&again, "gate"), "unknown");
    // The same ask again is known, and doesn't start another go.
    let did = again.step(vec![ask("a", send("gate", "open"), 1)]);
    assert!(did.answers[0].1.ok);
    again.settle(true);
    assert_eq!(
        (word(&again, "gate"), word(&again, "cell")),
        ("open".into(), "0".into())
    );
    assert!(again.run.movers[&1].go > before);
    assert_eq!(again.run.memory[0].held, 0);
}

#[test]
fn stock_is_never_made_or_lost_and_flows_take_turns() {
    let mut spec = MachineSpec {
        parts: vec![
            store("tank", 5, 9),
            store("left", 0, 9),
            store("right", 0, 9),
        ],
        ..MachineSpec::default()
    };
    for (id, to) in [("f", "left"), ("g", "right")] {
        spec.parts.push(Part::new(
            id,
            "",
            "",
            Does::Flow(Flow {
                amount: 1,
                seconds: 0.2,
            }),
        ));
        spec.wire(("tank", "take"), (id, "from"));
        spec.wire((id, "to"), (to, "fill"));
    }
    let plan = plan(&spec);
    let mut ideal = Ideal::new(&plan);
    for _ in 0..200 {
        ideal.step(Vec::new());
        let total: u32 = ideal.run.memory.iter().map(|m| m.amount).sum();
        assert_eq!(total, 5);
    }
    assert_eq!(word(&ideal, "tank"), "0");
    assert!(
        ideal.run.memory[1]
            .amount
            .abs_diff(ideal.run.memory[2].amount)
            == 1
    );
}

#[test]
fn what_cannot_work_is_said_and_never_run() {
    let says = |spec: &MachineSpec, what: &str| {
        let found = troubles(spec);
        assert!(
            found.iter().any(|t| !t.warning && t.message.contains(what)),
            "{what}: {found:?}"
        );
    };
    let mut spec = simple();
    spec.wires[0].from.part = "gone".into();
    says(&spec, "which isn't here");
    let mut spec = simple();
    spec.wires[0].to.port = "in".into();
    says(&spec, "has no input called \"in\"");
    let mut spec = paid();
    spec.wire(("cell", "take"), ("gate", "allow"));
    says(&spec, "joins a stock to a signal");
    let mut spec = simple();
    spec.wire(("lever", "on"), ("door", "drive"));
    says(&spec, "Two wires go into drive");
    let mut spec = simple();
    spec.parts
        .extend([logic("not", LogicOp::Not), logic("any", LogicOp::Any)]);
    spec.wire(("not", "out"), ("any", "in"));
    spec.wire(("any", "out"), ("not", "in"));
    says(&spec, "wait for each other");
    // Rules that leave a door no stop at all contradict each other.
    let mut spec = simple();
    for is in ["open", "closed"] {
        spec.rules.push(Rule {
            id: format!("not_{is}"),
            label: String::new(),
            never: vec![Term::new("door", is)],
        });
    }
    says(&spec, "contradict each other");
    let mut spec = simple();
    spec.version = FORMAT + 1;
    says(&spec, "newer Blockloom");
    let mut spec = simple();
    spec.parts[1].id = "lever".into();
    says(&spec, "Two things have the id");
}

#[test]
fn it_finds_the_way_through_and_plays_it() {
    let spec = simple();
    let verdict = look(&spec);
    assert_eq!(verdict.through, Known::Yes);
    assert_eq!(verdict.never_stuck, Known::Yes);
    assert_eq!(verdict.steps.len(), 2);
    let plan = plan(&spec);
    let played = confirm(&plan, &Tags::of(&spec), &verdict.steps, &|_| 1.0);
    assert!(played.through, "{played:?}");
}

/// A door that shuts behind whoever steps off its plate, with the only crate.
#[test]
fn a_plate_and_no_crate_is_impossible_and_with_one_it_can_go_wrong() {
    let mut spec = simple();
    spec.parts[0] = plate("lever", "", "hall");
    let verdict = look(&spec);
    assert_eq!(verdict.through, Known::No);
    assert!(
        verdict
            .troubles(&plan(&spec))
            .iter()
            .any(|t| t.message.contains("Nobody can get through"))
    );
    // With a crate it works.
    spec.cargo.push(Cargo {
        id: "crate".into(),
        actor: "crate".into(),
        place: "hall".into(),
        ..Cargo::default()
    });
    spec.wants = vec![
        Want::Needs {
            part: "lever".into(),
        },
        Want::NeverStuck,
    ];
    let verdict = look(&spec);
    assert_eq!(verdict.through, Known::Yes);
    assert!(verdict.holds(), "{verdict:?}");
    assert_eq!(verdict.steps.len(), 3);
    // A hall one can leave for a cellar with no way back is a trap.
    spec.places.push(place("cellar"));
    spec.ways.push(Way {
        both: false,
        ..way("hole", "hall", "cellar", &[])
    });
    let verdict = look(&spec);
    assert_eq!(verdict.never_stuck, Known::No);
    assert_eq!(verdict.trap.as_ref().unwrap().len(), 1);
    assert!(verdict.fails());
}

#[test]
fn a_door_that_shuts_too_soon_is_found_out_by_playing_it() {
    let mut spec = simple();
    if let Does::Control(control) = &mut spec.parts[0].does {
        (control.press, control.seconds) = (Press::Pulse, 4.0);
    }
    let verdict = look(&spec);
    assert_eq!(verdict.through, Known::Yes);
    let plan = plan(&spec);
    let tags = Tags::of(&spec);
    assert!(confirm(&plan, &tags, &verdict.steps, &|_| 0.5).through);
    let late = confirm(&plan, &tags, &verdict.steps, &|_| 8.0);
    assert!(
        !late.through && late.why.contains("door isn't open"),
        "{late:?}"
    );
}

#[test]
fn what_never_stops_can_still_be_ridden() {
    let mut spec = MachineSpec {
        parts: vec![
            door("ferry"),
            logic("latch", LogicOp::Latch),
            logic("d", LogicOp::Delay),
            logic("e", LogicOp::Delay),
        ],
        places: vec![
            place("here"),
            Place {
                on: "ferry".into(),
                ..place("deck")
            },
            place("there"),
        ],
        ways: vec![
            way("on", "here", "deck", &[Term::new("ferry", "closed")]),
            way("off", "deck", "there", &[Term::new("ferry", "open")]),
        ],
        start: "here".into(),
        goal: vec![Term::new("there", "here")],
        ..MachineSpec::default()
    };
    spec.wire(("ferry", "at:closed"), ("d", "in"));
    spec.wire(("ferry", "at:open"), ("e", "in"));
    spec.wire(("d", "out"), ("latch", "set"));
    spec.wire(("e", "out"), ("latch", "reset"));
    spec.wire(("latch", "out"), ("ferry", "drive"));
    let verdict = look(&spec);
    assert_eq!(
        (verdict.through, verdict.never_stuck),
        (Known::Yes, Known::Yes),
        "{verdict:?}"
    );
    let played = confirm(&plan(&spec), &Tags::of(&spec), &verdict.steps, &|_| 0.1);
    assert!(played.through, "{played:?}");
}

/// A machine in a few lines, to read when a test goes wrong.
fn brief(spec: &MachineSpec) -> String {
    let parts = spec.parts.iter().map(|p| match &p.does {
        Does::Logic(l) => format!("{} {:?}", p.id, l.op),
        Does::Control(c) => format!("{} {:?}", p.id, c.press),
        Does::Store(s) => format!("{} {}", p.id, s.amount),
        Does::Mover(m) => format!("{} speed {} cost {}", p.id, m.speed, m.cost.amount),
        _ => p.id.clone(),
    });
    let wires = (spec.wires.iter()).map(|w| {
        format!(
            "{}.{} > {}.{}",
            w.from.part, w.from.port, w.to.part, w.to.port
        )
    });
    let rules = (spec.rules.iter()).map(|r| {
        format!(
            "never {:?}",
            r.never.iter().map(|t| &t.part).collect::<Vec<_>>()
        )
    });
    parts
        .chain(wires)
        .chain(rules)
        .collect::<Vec<_>>()
        .join("\n")
}

/// The model that looks for ways through against the reducer that games run,
/// on machines made at random.
#[test]
fn the_model_and_the_real_thing_come_to_the_same_rest() {
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut next = move |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 33) as usize % n
    };
    let mut held = 0;
    for _ in 0..1500 {
        let mut spec = MachineSpec::default();
        let mut outs: Vec<(String, String)> = Vec::new();
        for n in 0..2 + next(2) {
            let id = format!("c{n}");
            spec.parts.push(control(
                &id,
                if next(4) == 0 {
                    Press::Once
                } else {
                    Press::Toggle
                },
                "",
            ));
            outs.push((id, "on".into()));
        }
        spec.parts.push(store("cell", next(4) as u32, 4));
        outs.push(("cell".into(), "some".into()));
        for n in 0..1 + next(4) {
            let id = format!("l{n}");
            let op = [
                LogicOp::All,
                LogicOp::Any,
                LogicOp::Not,
                LogicOp::Latch,
                LogicOp::Delay,
                LogicOp::Order,
            ][next(6)];
            spec.parts.push(logic(&id, op));
            let ports: &[&str] = match op {
                LogicOp::Latch => &["set", "reset"],
                LogicOp::Not | LogicOp::Delay => &["in"],
                _ => &["in", "in"],
            };
            for port in ports {
                let (part, out) = outs[next(outs.len())].clone();
                spec.wire((&part, &out), (&id, port));
            }
            outs.push((id, "out".into()));
        }
        for n in 0..1 + next(3) {
            let id = format!("m{n}");
            spec.parts.push(door(&id));
            if let Does::Mover(mover) = &mut spec.part_mut(&id).unwrap().does {
                mover.speed = 1.0 + next(5) as f32;
                if next(3) == 0 {
                    mover.cost.amount = 1;
                }
            }
            if matches!(&spec.part(&id).unwrap().does, Does::Mover(m) if m.cost.amount > 0) {
                spec.wire(("cell", "take"), (&id, "power"));
            }
            let (part, out) = outs[next(outs.len())].clone();
            spec.wire(
                (&part, &out),
                (&id, ["drive", "go:open", "go:closed"][next(3)]),
            );
            if next(3) == 0 {
                let (part, out) = outs[next(outs.len())].clone();
                spec.wire((&part, &out), (&id, "allow"));
            }
            if n > 0 && next(2) == 0 {
                spec.rules.push(Rule {
                    id: format!("r{n}"),
                    label: String::new(),
                    never: vec![Term::new("m0", "open"), Term::new(&id, "open")],
                });
            }
            outs.push((id, "at:open".into()));
        }
        let Ok((plan, _)) = compile(&spec) else {
            continue;
        };
        let controls = spec
            .parts
            .iter()
            .filter(|p| matches!(p.does, Does::Control(_)))
            .count();
        let mut on = vec![false; controls];
        let changes: Vec<(usize, bool)> = (0..5)
            .map(|_| {
                let at = next(controls);
                on[at] = !on[at];
                (at, on[at])
            })
            .collect();
        // One that stays on once worked doesn't go off again.
        let changes: Vec<_> = changes
            .into_iter()
            .filter(|(at, on)| {
                *on || !matches!(&spec.parts[*at].does, Does::Control(c) if c.press == Press::Once)
            })
            .collect();
        let Some(model) = model_after(&plan, &changes) else {
            continue;
        };
        let mut ideal = Ideal::new(&plan);
        assert!(ideal.settle(true));
        for (at, on) in &changes {
            if ideal.run.memory[*at].on != *on {
                ideal.ask(work(&spec.parts[*at].id));
                assert!(ideal.settle(true));
            }
        }
        let real: Vec<String> = (0..spec.parts.len())
            .map(|i| ideal.run.word(&plan, i))
            .collect();
        assert_eq!(model, real, "{changes:?}\n{}", brief(&spec));
        held += 1;
    }
    assert!(held > 600, "only {held} could be compared");
}

/// The sample is checked as a whole, and whatever its author wants holds.
#[test]
fn the_gatehouse_can_be_got_through_whatever_is_done_in_it() {
    let project = crate::physics::sample::build("gatehouse", "x", crate::scene::Mode::ThreeD);
    let project = project.unwrap();
    let scene = project.active_scene();
    let machine = (scene.actors.iter()).find_map(|a| a.components.machine());
    let machine = machine.unwrap();
    let (plan, warnings) = compile(machine).unwrap_or_else(|t| panic!("{t:#?}"));
    assert!(warnings.is_empty(), "{warnings:?}");
    let begun = std::time::Instant::now();
    let verdict = solve(&plan, Tags::of(machine), Budget::default());
    println!("{} states in {:?}", verdict.states, begun.elapsed());
    println!("{}", tell(&plan, &verdict.steps));
    assert!(verdict.complete && verdict.holds(), "{verdict:#?}");
    assert!(verdict.races.is_empty(), "{:?}", verdict.races);
    let said = verdict.troubles(&plan);
    assert!(said.is_empty(), "{said:#?}");
    // A cart that never stops doesn't make the way through take for ever.
    let played = confirm(&plan, &Tags::of(machine), &verdict.steps, &|_| 1.0);
    assert!(played.through && played.seconds < 120.0, "{played:?}");
}

/// A button that is off again at once still counts as needed.
#[test]
fn a_moment_is_enough_to_be_needed() {
    let mut machine = simple();
    machine.wants = vec![Want::Needs {
        part: "lever".into(),
    }];
    if let Some(Does::Control(control)) = machine.part_mut("lever").map(|p| &mut p.does) {
        (control.press, control.seconds) = (Press::Pulse, 0.3);
    }
    machine.parts.push(logic("keep", LogicOp::Latch));
    machine.wires.clear();
    machine.wire(("lever", "on"), ("keep", "set"));
    machine.wire(("keep", "out"), ("door", "drive"));
    let verdict = look(&machine);
    assert!(verdict.holds() && verdict.idle.is_empty(), "{verdict:#?}");
}

/// One body has one owner, whoever came first.
#[test]
fn a_gate_that_materials_move_is_refused() {
    use crate::living::LivingSpec;
    use crate::matter::{Binding, FieldSpec};
    let project = crate::physics::sample::build("gatehouse", "x", crate::scene::Mode::ThreeD);
    let project = project.unwrap();
    let actors = &project.active_scene().actors;
    let lift = actors.iter().find(|a| a.name == "Lift").unwrap();
    let mut living = LivingSpec {
        enabled: true,
        materials: Some(FieldSpec {
            bindings: vec![Binding {
                actor: lift.id.clone(),
                ..Binding::default()
            }],
            ..FieldSpec::default()
        }),
        ..LivingSpec::default()
    };
    let found = crate::machine::check::in_scene(actors, &living);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].1.message.contains("materials already") && !found[0].1.warning);
    living.enabled = false;
    assert!(crate::machine::check::in_scene(actors, &living).is_empty());
}
