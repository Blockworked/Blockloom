//! Block events the VM reports for the editor's canvas: which authored block
//! each strand is on, where it failed and where a paused world holds it.

use blockloom_core::blocks::{Instruction, InstructionKind, Strand};
use blockloom_core::project::{Actor, Project, Scene};
use blockloom_core::scene::{Mode, Visual};
use blockloom_core::sense::Sensors;
use blockloom_core::value::{Op, Value};
use blockloom_core::vm::{Event, Vm};
use blockstitch_core::diagnostics::{BlockEvent, BlockMarks, RunStrand};

fn rect() -> Visual {
    Visual::Rect {
        color: "#FFFFFF".to_string(),
        size: [10.0, 10.0],
    }
}

/// A project with one actor whose canvas is `strands`.
fn project_with(strands: Vec<Strand>) -> Project {
    let mut actor = Actor::new("Player", rect());
    actor.graph.strands = strands;
    let scene = Scene {
        id: "s1".to_string(),
        name: "Scene 1".to_string(),
        path: "assets/scenes/Scene 1.blockscene".to_string(),
        world: blockloom_core::scene::World {
            mode: Mode::TwoD,
            ..Default::default()
        },
        actors: vec![actor],
    };
    Project {
        id: "p".to_string(),
        name: "test".to_string(),
        icon: String::new(),
        android: Default::default(),
        scenes: vec![scene],
        active_scene: "s1".to_string(),
        default_scene: "s1".to_string(),
        globals: Vec::new(),
        global_lists: Vec::new(),
        global_dicts: Vec::new(),
        plugin_resources: Vec::new(),
        physics: Default::default(),
        multiplayer: Default::default(),
        localization: Default::default(),
        settings: Default::default(),
    }
}

fn started(body: Vec<InstructionKind>) -> Strand {
    let mut instructions = vec![Instruction::new(InstructionKind::WhenStarted)];
    instructions.extend(body.into_iter().map(Instruction::new));
    Strand::with_instructions(0, 0, instructions)
}

fn ins(kind: InstructionKind) -> Instruction {
    Instruction::new(kind)
}

fn move_by(steps: f64) -> InstructionKind {
    InstructionKind::Move {
        steps: Value::number(steps),
    }
}

fn say(text: &str) -> InstructionKind {
    InstructionKind::Say {
        text: Value::text(text),
    }
}

fn wait(seconds: f64) -> InstructionKind {
    InstructionKind::Wait {
        duration: Value::number(seconds),
    }
}

/// A traced VM with the green flag fired, and the ids that matter.
struct Run {
    vm: Vm,
    time: f64,
    actor: String,
    strand: String,
}

impl Run {
    fn start(strands: Vec<Strand>) -> (Self, Vec<BlockEvent>) {
        blockloom_core::init();
        let project = project_with(strands);
        let actor = project.scenes[0].actors[0].id.clone();
        let strand = project.scenes[0].actors[0].graph.strands[0].id.clone();
        let mut vm = Vm::new();
        vm.set_tracing(true);
        vm.load(&project);
        vm.fire(Event::Started);
        let loaded = vm.take_block_events();
        let run = Self {
            vm,
            time: 0.0,
            actor,
            strand,
        };
        (run, loaded)
    }

    fn at(&self) -> RunStrand {
        RunStrand::new(self.actor.clone(), self.strand.clone())
    }

    fn tick(&mut self) -> Vec<BlockEvent> {
        self.time += 0.1;
        blockloom_core::sense::publish(Sensors {
            time: self.time,
            wall_time: self.time,
            paused: self.vm.is_paused(),
            ..Default::default()
        });
        let mut out = Vec::new();
        self.vm.tick_at(self.time, self.time, &mut out);
        self.vm.take_block_events()
    }
}

fn body(strand: &Strand, index: usize) -> &Instruction {
    &strand.instructions[index]
}

#[test]
fn a_strand_marks_the_block_it_waits_on_until_it_ends() {
    let strand = started(vec![say("a"), wait(0.25), say("b")]);
    let wait_id = body(&strand, 2).id.clone();
    let (mut run, loaded) = Run::start(vec![strand]);
    assert_eq!(
        loaded,
        [BlockEvent::Started {
            document_id: run.actor.clone()
        }]
    );
    assert_eq!(
        run.tick(),
        [BlockEvent::Active {
            at: run.at(),
            block_id: wait_id
        }]
    );
    assert!(run.tick().is_empty(), "still waiting is no change");
    run.tick();
    assert_eq!(run.tick(), [BlockEvent::Ended { at: run.at() }]);
}

#[test]
fn a_block_inside_a_loop_is_marked_by_its_own_id() {
    let inner = Instruction::new(wait(0.25));
    let inner_id = inner.id.clone();
    let strand = Strand::with_instructions(
        0,
        0,
        vec![
            Instruction::new(InstructionKind::WhenStarted),
            Instruction::new(InstructionKind::Repeat {
                count: Value::number(2.0),
                body: vec![inner],
            }),
        ],
    );
    let (mut run, _) = Run::start(vec![strand]);
    let mut marks = BlockMarks::new();
    marks.apply_all(run.tick());
    assert_eq!(marks.canvas(&run.actor).running_ids, [inner_id]);
}

#[test]
fn an_error_is_marked_on_the_block_that_failed() {
    let failing = InstructionKind::Move {
        steps: Value::op(Op::Div, vec![Value::number(1.0), Value::number(0.0)]),
    };
    let strand = started(vec![say("a"), failing, wait(1.0)]);
    let failed = body(&strand, 2).id.clone();
    let (mut run, loaded) = Run::start(vec![strand]);
    let mut marks = BlockMarks::new();
    marks.apply_all(loaded);
    marks.apply_all(run.tick());
    let canvas = marks.canvas(&run.actor);
    assert_eq!(canvas.block_marks.keys().collect::<Vec<_>>(), [&failed]);
    // The mark outlives the strand and goes with the next green flag.
    marks.apply(BlockEvent::Ended { at: run.at() });
    assert!(marks.canvas(&run.actor).block_marks.contains_key(&failed));
    marks.apply(BlockEvent::Started {
        document_id: run.actor.clone(),
    });
    assert!(marks.canvas(&run.actor).block_marks.is_empty());
}

#[test]
fn a_paused_world_holds_its_strands_where_they_stand() {
    let strand = started(vec![wait(5.0)]);
    let wait_id = body(&strand, 1).id.clone();
    let (mut run, _) = Run::start(vec![strand]);
    run.tick();
    run.vm.set_paused(true);
    assert_eq!(
        run.tick(),
        [BlockEvent::Paused {
            at: run.at(),
            block_id: wait_id.clone()
        }]
    );
    run.vm.set_paused(false);
    assert_eq!(
        run.tick(),
        [BlockEvent::Active {
            at: run.at(),
            block_id: wait_id
        }]
    );
}

#[test]
fn stop_all_ends_every_strand_and_tracing_off_reports_nothing() {
    let (mut run, _) = Run::start(vec![started(vec![wait(5.0)])]);
    run.tick();
    run.vm.stop_all();
    assert_eq!(run.tick(), [BlockEvent::Ended { at: run.at() }]);
    run.vm.set_tracing(false);
    run.vm.fire(Event::Started);
    assert!(run.tick().is_empty());
}
