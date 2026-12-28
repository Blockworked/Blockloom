//! What the VM reports about its blocks for the editor's canvas: which ran,
//! which a strand is waiting at, and which failed.

use blockloom_core::blocks::{
    BlockDef, BlockPiece, BlockShape, Instruction, InstructionKind as K, Strand,
};
use blockloom_core::project::{Actor, Project};
use blockloom_core::scene::{Mode, Visual};
use blockloom_core::sense::{self, Sensors};
use blockloom_core::value::{Op, Value};
use blockloom_core::vm::{BlockReport, Effect, Event, Vm};

/// A block with a readable id, which is what the report names it by.
fn at(id: &str, kind: K) -> Instruction {
    Instruction {
        id: id.to_string(),
        kind,
    }
}

fn say(id: &str) -> Instruction {
    at(
        id,
        K::Say {
            text: Value::text(id),
        },
    )
}

fn wait(id: &str, seconds: f64) -> Instruction {
    at(
        id,
        K::Wait {
            duration: Value::number(seconds),
        },
    )
}

fn call(block: &str, args: Vec<Value>) -> Value {
    Value::Call {
        block_id: block.to_string(),
        args,
        branches: Vec::new(),
        saved: Box::new(Value::number(0.0)),
    }
}

/// Divides by zero, which the VM reports and carries on from.
fn broken() -> Value {
    Value::op(Op::Div, vec![Value::number(1.0), Value::number(0.0)])
}

fn strand(blocks: Vec<Instruction>) -> Strand {
    Strand::with_instructions(0, 0, blocks)
}

fn started(blocks: Vec<Instruction>) -> Strand {
    let mut all = vec![at("hat", K::WhenStarted)];
    all.extend(blocks);
    strand(all)
}

fn define(id: &str, shape: BlockShape, inputs: &[&str]) -> BlockDef {
    BlockDef {
        id: id.to_string(),
        pieces: inputs
            .iter()
            .map(|name| BlockPiece::Input {
                id: name.to_string(),
                name: name.to_string(),
                value_type: Default::default(),
                default_value: None,
                component: false,
                multiline: false,
                ui: None,
            })
            .collect(),
        shape,
        color: "#4C97FF".to_string(),
        identifier: String::new(),
        description: String::new(),
        icon: String::new(),
    }
}

fn actor(id: &str, strands: Vec<Strand>) -> Actor {
    let mut actor = Actor::new(
        id,
        Visual::Rect {
            color: "#FFFFFF".to_string(),
            size: [10.0, 10.0],
        },
    );
    actor.id = id.to_string();
    actor.graph.strands = strands.into_iter().map(Into::into).collect();
    actor
}

struct Run {
    vm: Vm,
    time: f64,
}

impl Run {
    /// Loads `actors` with the first one's canvas on show, and presses Play.
    fn start(actors: Vec<Actor>) -> Self {
        blockloom_core::init();
        let mut project = Project::starter("Trace", Mode::TwoD);
        let watched = actors[0].id.clone();
        project.actors = actors;
        let mut vm = Vm::new();
        vm.trace_blocks(true, Some(&watched));
        vm.load(&project);
        vm.fire(Event::Started);
        Self { vm, time: 0.0 }
    }

    fn tick(&mut self) -> Vec<Effect> {
        self.time += 0.1;
        sense::publish(Sensors {
            time: self.time,
            wall_time: self.time,
            paused: self.vm.is_paused(),
            ..Default::default()
        });
        let mut out = Vec::new();
        self.vm.tick_at(self.time, self.time, &mut out);
        out
    }

    /// One tick and what it did.
    fn step(&mut self) -> BlockReport {
        self.tick();
        self.vm.take_block_report().expect("tracing is on")
    }
}

fn failures(report: &BlockReport) -> Vec<(&str, &str, &str)> {
    report
        .failed
        .iter()
        .map(|f| (f.actor.as_str(), f.block.as_str(), f.message.as_str()))
        .collect()
}

#[test]
fn a_strand_shows_what_ran_then_where_it_waits() {
    let mut run = Run::start(vec![actor(
        "a",
        vec![started(vec![say("one"), wait("pause", 0.25), say("two")])],
    )]);
    let first = run.step();
    assert_eq!(first.actor.as_deref(), Some("a"));
    assert_eq!(first.running, ["hat", "one"]);
    assert_eq!(first.waiting, ["pause"]);
    let still = run.step();
    assert!(still.running.is_empty());
    assert_eq!(still.waiting, ["pause"]);
    run.step();
    let last = run.step();
    assert_eq!(last.running, ["two"]);
    assert!(last.waiting.is_empty());
    assert_eq!(
        run.step(),
        BlockReport {
            actor: Some("a".to_string()),
            ..Default::default()
        }
    );
}

#[test]
fn a_loop_and_its_body_run_every_tick() {
    let mut run = Run::start(vec![actor(
        "a",
        vec![started(vec![at(
            "loop",
            K::Forever {
                body: vec![
                    say("body"),
                    at(
                        "if",
                        K::IfElse {
                            condition: Value::op(
                                Op::Lt,
                                vec![Value::number(2.0), Value::number(1.0)],
                            ),
                            then_body: vec![say("yes")].into(),
                            else_body: vec![say("no")].into(),
                        },
                    ),
                ]
                .into(),
            },
        )])],
    )]);
    assert_eq!(run.step().running, ["hat", "loop", "body", "if", "no"]);
    let next = run.step();
    assert_eq!(next.running, ["loop", "body", "if", "no"]);
    assert!(next.waiting.is_empty(), "a loop yields, it doesn't wait");
}

#[test]
fn wait_until_waits_and_a_paused_world_holds_everything() {
    let never = Value::op(Op::Lt, vec![Value::number(2.0), Value::number(1.0)]);
    let mut run = Run::start(vec![actor(
        "a",
        vec![
            started(vec![at("until", K::WaitUntil { condition: never })]),
            strand(vec![
                at("hat2", K::WhenStarted),
                at(
                    "loop",
                    K::Forever {
                        body: vec![say("body")].into(),
                    },
                ),
            ]),
        ],
    )]);
    assert_eq!(run.step().waiting, ["until"]);
    run.vm.set_paused(true);
    let paused = run.step();
    assert!(paused.running.is_empty());
    assert_eq!(paused.waiting, ["until", "loop"]);
    run.vm.set_paused(false);
    let resumed = run.step();
    assert_eq!(resumed.running, ["loop", "body"]);
    assert_eq!(resumed.waiting, ["until"]);
}

#[test]
fn a_call_waits_with_its_body() {
    let mut a = actor(
        "a",
        vec![
            started(vec![
                at(
                    "call",
                    K::CallBlock {
                        block_id: "slow".to_string(),
                        args: Vec::new(),
                    },
                ),
                say("after"),
            ]),
            strand(vec![
                at(
                    "define",
                    K::BlockHeader {
                        block_id: "slow".to_string(),
                    },
                ),
                wait("inner", 0.25),
            ]),
        ],
    );
    a.graph.block_defs = vec![define("slow", BlockShape::Normal, &[])];
    let mut run = Run::start(vec![a]);
    let report = run.step();
    assert_eq!(report.running, ["hat", "define"]);
    assert_eq!(report.waiting, ["call", "inner"]);
}

#[test]
fn a_failure_names_its_block_once_and_why() {
    let mut run = Run::start(vec![actor(
        "a",
        vec![started(vec![at(
            "loop",
            K::Forever {
                body: vec![say("fine"), at("bad", K::Move { steps: broken() })].into(),
            },
        )])],
    )]);
    let report = run.step();
    assert_eq!(failures(&report), [("a", "bad", "division by zero")]);
    // It fails on every tick, which is one failure to show.
    assert!(run.step().failed.is_empty());
}

#[test]
fn a_reporters_failure_is_its_own_and_its_callers_stay_theirs() {
    let mut a = actor(
        "a",
        vec![
            started(vec![
                // The first argument fails here, before the reporter runs.
                at(
                    "asks",
                    K::Say {
                        text: call("half", vec![broken()]),
                    },
                ),
                // This one only fails inside the reporter.
                at(
                    "innocent",
                    K::Say {
                        text: call("half", vec![Value::number(2.0)]),
                    },
                ),
            ]),
            strand(vec![
                at(
                    "define",
                    K::BlockHeader {
                        block_id: "half".to_string(),
                    },
                ),
                at("answer", K::Return { value: broken() }),
            ]),
        ],
    );
    a.graph.block_defs = vec![define("half", BlockShape::ReturnsValue, &["n"])];
    let mut run = Run::start(vec![a]);
    let report = run.step();
    assert_eq!(
        failures(&report),
        [
            ("a", "answer", "division by zero"),
            ("a", "asks", "division by zero")
        ]
    );
    assert_eq!(
        report.running,
        ["hat", "asks", "innocent", "define", "answer"]
    );
}

#[test]
fn a_reporter_that_waits_keeps_its_blocks() {
    let mut a = actor(
        "a",
        vec![
            started(vec![at(
                "asks",
                K::Say {
                    text: call("slow", Vec::new()),
                },
            )]),
            strand(vec![
                at(
                    "define",
                    K::BlockHeader {
                        block_id: "slow".to_string(),
                    },
                ),
                wait("inner", 0.05),
                at(
                    "answer",
                    K::Return {
                        value: Value::number(1.0),
                    },
                ),
            ]),
        ],
    );
    a.graph.block_defs = vec![define("slow", BlockShape::ReturnsValue, &[])];
    let mut run = Run::start(vec![a]);
    let report = run.step();
    assert_eq!(report.running, ["hat", "define"]);
    assert_eq!(report.waiting, ["asks", "inner"]);
    assert_eq!(run.step().running, ["asks", "answer"]);
}

#[test]
fn other_actors_report_failures_only_and_clones_count_as_their_template() {
    let cloner = actor(
        "a",
        vec![
            started(vec![at(
                "clone",
                K::CreateClone {
                    of: "myself".to_string(),
                },
            )]),
            strand(vec![
                at("hatched", K::WhenCloned),
                at("bad", K::Move { steps: broken() }),
                wait("nap", 5.0),
            ]),
        ],
    );
    let other = actor(
        "b",
        vec![started(vec![at("worse", K::Move { steps: broken() })])],
    );
    let mut run = Run::start(vec![cloner, other]);
    let first = run.step();
    assert_eq!(first.running, ["hat", "clone"]);
    assert_eq!(failures(&first), [("b", "worse", "division by zero")]);
    let second = run.step();
    assert_eq!(second.running, ["hatched", "bad"]);
    assert_eq!(second.waiting, ["nap"]);
    assert_eq!(failures(&second), [("a", "bad", "division by zero")]);
}

#[test]
fn switching_canvas_shows_where_its_strands_already_stand() {
    let mut run = Run::start(vec![
        actor("a", vec![started(vec![wait("mine", 5.0)])]),
        actor("b", vec![started(vec![wait("theirs", 5.0)])]),
    ]);
    assert_eq!(run.step().waiting, ["mine"]);
    run.vm.trace_blocks(true, Some("b"));
    let report = run.step();
    assert_eq!(report.actor.as_deref(), Some("b"));
    assert_eq!(report.waiting, ["theirs"]);
    // No canvas on show still follows failures.
    run.vm.trace_blocks(true, None);
    assert_eq!(run.step(), BlockReport::default());
}

#[test]
fn stopping_clears_it_and_off_reports_nothing() {
    let mut run = Run::start(vec![actor("a", vec![started(vec![wait("nap", 5.0)])])]);
    run.step();
    run.vm.stop_all();
    assert!(run.step().waiting.is_empty());
    run.vm.trace_blocks(false, Some("a"));
    run.tick();
    assert_eq!(run.vm.take_block_report(), None);
}

#[test]
fn tracing_changes_nothing_the_game_does() {
    let play = |trace: bool| {
        let mut run = Run::start(vec![actor(
            "a",
            vec![started(vec![at(
                "loop",
                K::Repeat {
                    count: Value::number(5.0),
                    body: vec![
                        at("bad", K::Move { steps: broken() }),
                        wait("nap", 0.15),
                        say("again"),
                    ]
                    .into(),
                },
            )])],
        )]);
        run.vm.trace_blocks(trace, Some("a"));
        (0..20).map(|_| run.tick()).collect::<Vec<_>>()
    };
    assert_eq!(play(true), play(false));
}
