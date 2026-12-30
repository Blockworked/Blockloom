use super::*;

const STEP_SECONDS: f64 = 0.125;
const FRAMES: usize = 3;
const REPLAYS: usize = 8;
type Fired<'a> = (&'a str, &'a str, &'a str);

fn replay_vm(project: &Project, events: &[Fired<'_>]) -> Vec<String> {
    replay_vm_with_order(project, events, false)
}

fn replay_vm_with_order(project: &Project, events: &[Fired<'_>], authored: bool) -> Vec<String> {
    blockloom_core::init();
    let mut vm = Vm::new();
    if authored {
        vm.load_authored(project);
    } else {
        vm.load(project);
    }
    for &(kind, actor, detail) in events {
        let event = match kind {
            "Cloned" => {
                assert_eq!(vm.clone_actor("", detail).unwrap().0, actor);
                continue;
            }
            "Deleted" => {
                assert_eq!(vm.delete_actor("", actor).unwrap(), actor);
                continue;
            }
            "Started" => Event::Started,
            "Clicked" => Event::Click {
                actor: actor.into(),
            },
            "Message" => Event::Message(detail.into()),
            _ => panic!("unexpected event {kind}"),
        };
        vm.fire(event);
    }
    let mut previous_work = 0;
    (0..FRAMES)
        .map(|tick| {
            let mut out = Vec::new();
            vm.tick(tick as f64 * STEP_SECONDS, &mut out);
            let effects: Vec<_> = out
                .into_iter()
                .map(|effect| match effect {
                    Effect::Say { actor, text } => format!("{actor} {text}"),
                    Effect::DeleteActor { actor } => format!("{actor} deleted"),
                    _ => panic!("unexpected effect {effect:?}"),
                })
                .collect();
            let work = vm.variables().globals.get("work").map_or(0, |value| {
                value.as_number().expect("numeric work counter") as usize
            });
            let line = format!("{tick}: {effects:?}, writes={}", work - previous_work);
            previous_work = work;
            line
        })
        .collect()
}

fn assert_native_replays(
    project: &Project,
    cases: &[&[Fired<'_>]],
    case: &str,
    expected: &[[String; FRAMES]],
) {
    let source = blockloom_core::codegen::compile(project).expect("dispatch fixture compiles");
    let event_lists = cases
        .iter()
        .map(|events| format!("&{events:?}"))
        .collect::<Vec<_>>()
        .join(", ");
    let source = format!(
        "{source}\nconst CASES: &[&[(&str, &str, &str)]] = &[{event_lists}];\n\
         const REPLAYS: usize = {REPLAYS};\nconst FRAMES: usize = {FRAMES};\n\
         const STEP_SECONDS: f64 = {STEP_SECONDS:?};\n{}",
        include_str!("reactive_dispatch_native.rs")
    );
    let trace = run_native_program(&source, case);
    let expected = expected.as_flattened();
    assert_eq!(trace.len(), expected.len() * REPLAYS);
    for replay in trace.chunks_exact(expected.len()) {
        assert_eq!(replay, expected);
    }
}

fn ordering_project(order: [&str; 2]) -> Project {
    let mut project = project_with_blocks(vec![], vec![], &[]);
    let template = project.actors[0].clone();
    project.actors = order
        .into_iter()
        .map(|id| {
            let mut actor = template.clone();
            actor.id = id.into();
            actor.name = id.into();
            let mut chain = vec![
                K::WhenMessage {
                    name: format!("step-{id}"),
                },
                say("chain"),
            ];
            if id == "a2" {
                chain.push(K::Broadcast {
                    name: "step-a1".into(),
                });
            }
            actor.graph.strands = [
                vec![K::WhenStarted, say("start")],
                vec![
                    K::WhenMessage {
                        name: "shared".into(),
                    },
                    say("shared"),
                ],
                vec![K::WhenClicked, say("click")],
                chain,
            ]
            .into_iter()
            .enumerate()
            .map(|(i, kinds)| Strand::with_instructions(0, i as i32 * 400, body(kinds)))
            .map(std::sync::Arc::new)
            .collect();
            actor
        })
        .collect();
    project
}

fn trace_frame(tick: usize, effects: &[&str], writes: usize) -> String {
    format!("{tick}: {effects:?}, writes={writes}")
}

#[test]
fn reactive_global_fanout_and_explicit_actor_order() {
    let cases: &[&[Fired<'_>]] = &[
        &[("Started", "", "")],
        &[("Message", "", "shared")],
        &[("Clicked", "a1", ""), ("Clicked", "a2", "")],
        &[("Clicked", "a2", ""), ("Clicked", "a1", "")],
        &[("Message", "", "step-a2")],
    ];
    let has_native = toolchain();
    for order in [["a1", "a2"], ["a2", "a1"]] {
        let project = ordering_project(order);
        let expected = [
            [
                trace_frame(
                    0,
                    &[
                        &format!("{} start", order[0]),
                        &format!("{} start", order[1]),
                    ],
                    0,
                ),
                trace_frame(1, &[], 0),
                trace_frame(2, &[], 0),
            ],
            [
                trace_frame(
                    0,
                    &[
                        &format!("{} shared", order[0]),
                        &format!("{} shared", order[1]),
                    ],
                    0,
                ),
                trace_frame(1, &[], 0),
                trace_frame(2, &[], 0),
            ],
            [
                trace_frame(0, &["a1 click", "a2 click"], 0),
                trace_frame(1, &[], 0),
                trace_frame(2, &[], 0),
            ],
            [
                trace_frame(0, &["a2 click", "a1 click"], 0),
                trace_frame(1, &[], 0),
                trace_frame(2, &[], 0),
            ],
            [
                trace_frame(0, &["a2 chain"], 0),
                trace_frame(1, &["a1 chain"], 0),
                trace_frame(2, &[], 0),
            ],
        ];
        for (index, (events, native_expected)) in cases.iter().zip(&expected).enumerate() {
            let vm = replay_vm(&project, events);
            if index < 2 {
                // Global VM delivery depends on hash-map iteration.
                let marker = ["start", "shared"][index];
                let forward =
                    trace_frame(0, &[&format!("a1 {marker}"), &format!("a2 {marker}")], 0);
                let reverse =
                    trace_frame(0, &[&format!("a2 {marker}"), &format!("a1 {marker}")], 0);
                assert!(vm[0] == forward || vm[0] == reverse, "{vm:?}");
                assert_eq!(vm[1..], native_expected[1..]);
            } else {
                assert_eq!(vm, *native_expected);
            }
            assert_eq!(
                replay_vm_with_order(&project, events, true),
                *native_expected
            );
            for _ in 1..REPLAYS {
                assert_eq!(replay_vm(&project, events), vm);
                assert_eq!(
                    replay_vm_with_order(&project, events, true),
                    *native_expected
                );
            }
            println!("{order:?} {events:?}: VM {vm:?}, native expected {native_expected:?}");
        }
        if has_native {
            assert_native_replays(
                &project,
                cases,
                &format!("dispatch-{}", order[0]),
                &expected,
            );
        }
    }
}

#[test]
fn reactive_authored_dispatch_survives_churn_pause_and_stop() {
    blockloom_core::init();
    let mut project = ordering_project(["a2", "a1"]);
    for actor in &mut project.actors {
        actor.name = "Team".into();
    }
    let mut vm = Vm::new();
    vm.load_authored(&project);
    for _ in 0..128 {
        let clone = vm.clone_actor("", "team").unwrap();
        assert_eq!(clone.1, "a2");
    }
    for serial in (1..=128).rev() {
        vm.delete_actor("", &format!("~{serial}")).unwrap();
    }
    vm.set_paused(true);
    vm.fire(Event::Started);
    let mut effects = Vec::new();
    vm.tick(0., &mut effects);
    assert!(effects.is_empty());
    vm.fire(Event::Message("shared".into()));
    vm.tick(0., &mut effects);
    assert_eq!(
        effects.iter().filter_map(line_of).collect::<Vec<_>>(),
        ["a2|Say shared", "a1|Say shared"]
    );
    vm.set_paused(false);
    effects.clear();
    vm.tick(1., &mut effects);
    assert_eq!(
        effects.iter().filter_map(line_of).collect::<Vec<_>>(),
        ["a2|Say start", "a1|Say start"]
    );

    let mut incoming = project.actors[1].clone();
    incoming.id = "new".into();
    incoming.graph.strands.clear();
    incoming.graph.push_strand(Strand::with_instructions(
        0,
        0,
        body(vec![K::WhenStarted, K::StopAll]),
    ));
    project.actors = vec![incoming, project.actors[1].clone()];
    vm.load_scene_keep(&project, &["a2".to_string()].into());
    assert_eq!(vm.actor_for("", "Team").as_deref(), Some("a2"));
    vm.fire(Event::Started);
    effects.clear();
    vm.tick(2., &mut effects);
    assert_eq!(
        effects,
        [
            Effect::Say {
                actor: "a2".into(),
                text: "start".into()
            },
            Effect::Stopped
        ]
    );
}

#[test]
fn reactive_authored_dispatch_deletes_before_a_later_strand_runs() {
    let mut project = ordering_project(["a2", "a1"]);
    for actor in &mut project.actors {
        let actions = if actor.id == "a2" {
            vec![K::WhenStarted, delete("a1"), say("trimmed")]
        } else {
            vec![K::WhenStarted, say("live")]
        };
        actor.graph.strands.clear();
        actor
            .graph
            .push_strand(Strand::with_instructions(0, 0, body(actions)));
    }
    let events = [("Cloned", "~1", "a1"), ("Started", "", "")];
    let expected = [
        trace_frame(0, &["a1 deleted", "a2 trimmed", "~1 live"], 0),
        trace_frame(1, &[], 0),
        trace_frame(2, &[], 0),
    ];
    for _ in 0..REPLAYS {
        assert_eq!(replay_vm_with_order(&project, &events, true), expected);
    }
    if toolchain() {
        assert_native_replays(&project, &[&events], "dispatch-delete", &[expected]);
    }
}

#[test]
fn reactive_authored_dispatch_preserves_template_entry_and_copy_order() {
    let mut project = ordering_project(["a2", "a1"]);
    project.create_global("work").unwrap();
    for actor in &mut project.actors {
        let update = if actor.id == "a2" {
            K::SetVariable {
                name: "work".into(),
                value: number(1.),
            }
        } else {
            increment_work()
        };
        actor.graph.strands.clear();
        for (i, actions) in [
            vec![
                update,
                K::Say {
                    text: Value::Var {
                        name: "work".into(),
                    },
                },
            ],
            vec![say("second")],
        ]
        .into_iter()
        .enumerate()
        {
            let mut commands = vec![K::WhenMessage {
                name: "count".into(),
            }];
            commands.extend(actions);
            actor
                .graph
                .push_strand(Strand::with_instructions(0, i as i32 * 200, body(commands)));
        }
    }
    let events = [
        ("Cloned", "~1", "a1"),
        ("Cloned", "~2", "a2"),
        ("Cloned", "~3", "~2"),
        ("Deleted", "a2", ""),
        ("Deleted", "~2", ""),
        ("Message", "", "count"),
        ("Message", "", "count"),
    ];
    // The last copy of a2 still owns the first slot. Its write must run before both increments.
    let expected = [
        trace_frame(
            0,
            &[
                "~3 1",
                "~3 second",
                "a1 2",
                "~1 3",
                "a1 second",
                "~1 second",
            ],
            3,
        ),
        trace_frame(1, &[], 0),
        trace_frame(2, &[], 0),
    ];
    for _ in 0..REPLAYS {
        assert_eq!(replay_vm_with_order(&project, &events, true), expected);
    }
    if toolchain() {
        assert_native_replays(&project, &[&events], "dispatch-copies", &[expected]);
    }
}

fn increment_work() -> K {
    K::ChangeVariable {
        name: "work".into(),
        value: number(1.0),
    }
}

fn budget_project() -> Project {
    let calls = |id| vec![calling(id, vec![]); 9];
    // Each invocation costs one Call, its body, and one End in the VM.
    let mut hundred = calls("ten");
    hundred.extend(vec![increment_work(); 8]);
    let mut thousand = calls("hundred");
    thousand.extend(hundred.clone());
    let mut strands: Vec<_> = [("below", 7), ("at", 8), ("above", 9)]
        .into_iter()
        .map(|(name, padding)| {
            let mut body = vec![say("before")];
            for id in ["thousand", "hundred", "ten"] {
                body.extend(calls(id));
            }
            body.extend(vec![increment_work(); padding]);
            body.push(say("after"));
            (K::WhenMessage { name: name.into() }, body)
        })
        .collect();
    let batch = vec![calling("thousand", vec![]); 5];
    let mut split = vec![say("before")];
    split.extend(batch.clone());
    split.push(K::Wait {
        duration: number(STEP_SECONDS),
    });
    split.extend(batch);
    split.push(say("after"));
    strands.push((
        K::WhenMessage {
            name: "wait".into(),
        },
        split,
    ));

    project_with_headers(
        strands,
        vec![
            block("ten", &[], vec![increment_work(); 8]),
            block("hundred", &[], hundred),
            block("thousand", &[], thousand),
        ],
        &[("work", Evaluated::Number(0.0))],
    )
}

#[test]
fn reactive_dispatch_budget_boundary_and_positive_wait() {
    let project = budget_project();
    let cases = ["below", "at", "above", "wait"].map(|name| [("Message", "", name)]);
    let cases: Vec<_> = cases.iter().map(|events| events.as_slice()).collect();
    let idle = trace_frame(2, &[], 0);
    let vm_expected = [
        [
            trace_frame(0, &["a1 before", "a1 after"], 7999),
            trace_frame(1, &[], 0),
            idle.clone(),
        ],
        [
            trace_frame(0, &["a1 before", "a1 after"], 8000),
            trace_frame(1, &[], 0),
            idle.clone(),
        ],
        [
            trace_frame(0, &["a1 before"], 8001),
            trace_frame(1, &["a1 after"], 0),
            idle.clone(),
        ],
        [
            trace_frame(0, &["a1 before"], 4000),
            trace_frame(1, &["a1 after"], 4000),
            idle.clone(),
        ],
    ];
    let mut native_expected = vm_expected.clone();
    native_expected[2] = [
        trace_frame(0, &["a1 before", "a1 after"], 8001),
        trace_frame(1, &[], 0),
        idle,
    ];

    for ((events, vm_expected), native_expected) in
        cases.iter().zip(&vm_expected).zip(&native_expected)
    {
        for _ in 0..REPLAYS {
            assert_eq!(replay_vm(&project, events), *vm_expected);
        }
        println!("{events:?}: VM {vm_expected:?}, native expected {native_expected:?}");
    }
    if toolchain() {
        assert_native_replays(&project, &cases, "dispatch-budget", &native_expected);
    }
}
