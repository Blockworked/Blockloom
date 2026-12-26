//! What committing an edit, an undo and a redo cost on a large project, and
//! how much a full undo history keeps alive (study 089). Each step mirrors
//! the editor's tracker: diff against the shadow copy, apply, record.
//!
//! `cargo test -p blockloom-core --test history_cost` checks that the
//! workload still produces byte-identical projects. Timings and heap:
//! `cargo test --release -p blockloom-core --test history_cost -- --ignored --nocapture`

use blockloom_core::blocks::{ActorGraph, Body, Instruction, InstructionKind};
use blockloom_core::change::{self, Change};
use blockloom_core::project::{Actor, Project};
use blockloom_core::scene::{Mode, Visual};
use blockstitch_core::editor::{
    EditCommand, EditContext, InstrPath, PathStep, ValueDestination, ValueLocation,
};
use blockstitch_core::graph::Strand;
use blockstitch_core::value::{Op, Value};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

// Counts live and peak heap bytes for the whole test binary.
struct Counting;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(layout) };
        if !p.is_null() {
            let now = LIVE.fetch_add(layout.size(), Ordering::Relaxed) + layout.size();
            PEAK.fetch_max(now, Ordering::Relaxed);
        }
        p
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) };
        LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let p = unsafe { System.realloc(ptr, layout, new_size) };
        if !p.is_null() {
            if new_size >= layout.size() {
                let now = LIVE.fetch_add(new_size - layout.size(), Ordering::Relaxed)
                    + (new_size - layout.size());
                PEAK.fetch_max(now, Ordering::Relaxed);
            } else {
                LIVE.fetch_sub(layout.size() - new_size, Ordering::Relaxed);
            }
        }
        p
    }
}

#[global_allocator]
static ALLOC: Counting = Counting;

/// Fixed ids, so two builds produce the same JSON.
struct Ids(usize);

impl Ids {
    fn next(&mut self) -> String {
        self.0 += 1;
        format!("id{}", self.0)
    }
    fn ins(&mut self, kind: InstructionKind) -> Instruction {
        let mut ins = Instruction::new(kind);
        ins.id = self.next();
        ins
    }
}

/// `v + n`, a small expression like most typed fields hold.
fn reads_var(n: f64) -> Value {
    Value::Op {
        op: Op::Add,
        args: vec![Value::Var { name: "v".into() }, Value::number(n)],
        saved: Box::new(Value::number(0.0)),
    }
}

fn leaf(ids: &mut Ids, i: usize) -> Instruction {
    let v = reads_var(i as f64);
    if i.is_multiple_of(2) {
        ids.ins(InstructionKind::Move { steps: v })
    } else {
        ids.ins(InstructionKind::Wait { duration: v })
    }
}

fn repeat(ids: &mut Ids, body: Vec<Instruction>) -> Instruction {
    ids.ins(InstructionKind::Repeat {
        count: Value::number(3.0),
        body: body.into(),
    })
}

/// `strands` strands of 75 blocks each, bodies two deep.
fn canvas(ids: &mut Ids, strands: usize) -> ActorGraph {
    let mut graph = ActorGraph::default();
    for s in 0..strands {
        // A hat, six groups of 12, two trailing leaves: 75 blocks.
        let mut top = vec![ids.ins(InstructionKind::WhenStarted)];
        for g in 0..6 {
            let inner: Vec<_> = (0..6).map(|i| leaf(ids, s + g + i)).collect();
            let mid = vec![leaf(ids, g), leaf(ids, g + 1), repeat(ids, inner)];
            let group = repeat(ids, mid);
            top.extend([leaf(ids, g), leaf(ids, g + 1), group]);
        }
        top.extend([leaf(ids, s), leaf(ids, s + 1)]);
        let mut strand = Strand::with_instructions(0, s as i32 * 400, top);
        strand.id = ids.next();
        graph.strands.push(strand.into());
    }
    graph
}

/// One scene of ten actors: the open one carries 3,000 blocks (40 strands),
/// the other nine 750 each.
fn build() -> Project {
    let mut ids = Ids(0);
    let mut project = Project::starter("Bench", Mode::TwoD);
    project.id = "bench".into();
    for scene in &mut project.scenes {
        scene.id = ids.next();
    }
    // The starter's own actors carry random ids.
    project.actors.clear();
    for a in 0..10 {
        let mut actor = Actor::new(
            format!("Actor {a}"),
            Visual::Circle {
                color: "#fff".into(),
                radius: 4.0,
            },
        );
        actor.id = format!("actor{a}");
        actor.graph = canvas(&mut ids, if a == 0 { 40 } else { 10 });
        project.add_actor(actor);
    }
    project
}

fn open(project: &mut Project) -> &mut ActorGraph {
    &mut project.actor_mut("actor0").unwrap().graph
}

fn count_blocks(graph: &ActorGraph) -> usize {
    let mut n = 0;
    graph.walk_instructions(&mut |_| n += 1);
    n
}

/// Every leaf block's address and the field its value sits in.
fn leaves(graph: &ActorGraph) -> Vec<(String, InstrPath, &'static str)> {
    fn walk(
        out: &mut Vec<(String, InstrPath, &'static str)>,
        strand: &str,
        list: &Body,
        prefix: &InstrPath,
    ) {
        for (i, ins) in list.iter().enumerate() {
            let mut path = prefix.clone();
            path.push(PathStep::at(i));
            match &ins.kind {
                InstructionKind::Move { .. } => out.push((strand.into(), path, "MoveSteps")),
                InstructionKind::Wait { .. } => out.push((strand.into(), path, "WaitDuration")),
                InstructionKind::Repeat { body, .. } => {
                    let mut into = prefix.clone();
                    into.push(PathStep::into_body(i, 0));
                    walk(out, strand, body, &into);
                }
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    for strand in &graph.strands {
        walk(&mut out, &strand.id, &strand.instructions, &Vec::new());
    }
    out
}

// splitmix64, so the workload is the same on every build.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// One seeded edit on the open actor, the mix study 089 names.
fn next_edit(rng: &mut Rng, ids: &mut Ids, graph: &ActorGraph) -> EditCommand<InstructionKind> {
    let all = leaves(graph);
    let pick = |rng: &mut Rng| all[rng.below(all.len())].clone();
    let field = |(strand, path, field): (String, InstrPath, &str)| ValueLocation::Field {
        strand_id: strand,
        index: path,
        field_id: field.into(),
        path: vec![1],
    };
    match rng.below(10) {
        0..=4 => EditCommand::EditFieldText {
            location: field(pick(rng)),
            text: format!("{}", rng.below(1000)),
        },
        5 | 6 => {
            let (strand, path, _) = pick(rng);
            EditCommand::InsertInstruction {
                strand_id: strand,
                path,
                instruction: leaf(ids, rng.below(1000)),
            }
        }
        7 | 8 => {
            let (strand, path, _) = pick(rng);
            EditCommand::RemoveInstructions {
                strand_id: strand,
                path,
                count: 1,
            }
        }
        _ => EditCommand::MoveValue {
            from: field(pick(rng)),
            to: ValueDestination::Slot(field(pick(rng))),
        },
    }
}

/// FNV-1a over each step's JSON: the oracle that sharing changes nothing.
struct Digest(u64);

impl Digest {
    fn add(&mut self, project: &Project) {
        for b in serde_json::to_string(project).unwrap().bytes() {
            self.0 ^= b as u64;
            self.0 = self.0.wrapping_mul(0x100_0000_01b3);
        }
    }
}

#[derive(Default)]
struct Samples {
    edit: Vec<Duration>,
    commit: Vec<Duration>,
    undo: Vec<Duration>,
    redo: Vec<Duration>,
    retained: Vec<usize>,
    peak: Vec<usize>,
}

const EDITS: usize = 200;
const STEPS: usize = 50;
// The editor's `UNDO_STACK_LIMIT`.
const LIMIT: usize = 50;

/// The tracker's commit: diff against the shadow, catch the shadow up.
fn commit(shadow: &mut Project, project: &Project) -> Change {
    let change = change::diff(shadow, project);
    change.apply(shadow, true);
    change
}

/// 200 committed edits on the open actor, then 50 undos and 50 redos.
fn run(mut digest: Option<&mut Digest>, samples: &mut Samples) {
    let mut project = build();
    let base = LIVE.load(Ordering::Relaxed);
    PEAK.store(base, Ordering::Relaxed);
    let mut shadow = project.clone();
    let mut undo: Vec<Change> = Vec::new();
    let mut redo: Vec<Change> = Vec::new();
    let mut rng = Rng(0x0089);
    let mut ids = Ids(1_000_000);
    let cx = EditContext::default();
    let mut accepted = 0;
    while accepted < EDITS {
        let edit = next_edit(&mut rng, &mut ids, open(&mut project));
        let t = Instant::now();
        let Ok(prepared) = open(&mut project).prepare_edit(edit, &cx) else {
            continue;
        };
        if !prepared.changes() {
            continue;
        }
        open(&mut project).commit_edit(prepared);
        samples.edit.push(t.elapsed());
        let t = Instant::now();
        let change = commit(&mut shadow, &project);
        redo.clear();
        if undo.len() >= LIMIT {
            undo.remove(0);
        }
        undo.push(change);
        samples.commit.push(t.elapsed());
        accepted += 1;
        if let Some(d) = digest.as_deref_mut() {
            d.add(&project);
        }
    }
    for back in [true, false] {
        for _ in 0..STEPS {
            let t = Instant::now();
            let (from, to) = if back {
                (&mut undo, &mut redo)
            } else {
                (&mut redo, &mut undo)
            };
            let _ = commit(&mut shadow, &project);
            if let Some(change) = from.pop() {
                change.apply(&mut project, !back);
                to.push(change);
                let _ = commit(&mut shadow, &project);
            }
            let spent = t.elapsed();
            if back {
                samples.undo.push(spent);
            } else {
                samples.redo.push(spent);
            }
            if let Some(d) = digest.as_deref_mut() {
                d.add(&project);
            }
        }
    }
    samples
        .peak
        .push(PEAK.load(Ordering::Relaxed).saturating_sub(base));
    let with_history = LIVE.load(Ordering::Relaxed);
    drop((undo, redo));
    samples
        .retained
        .push(with_history.saturating_sub(LIVE.load(Ordering::Relaxed)));
}

#[test]
fn the_open_actor_is_the_size_the_study_names() {
    let mut project = build();
    assert_eq!(count_blocks(open(&mut project)), 3000);
    assert_eq!(project.actors.len(), 10);
}

// Recorded on the control build (blockstitch with plain strands). A change
// here means the workload or the documents it produces changed. Re-recorded
// when a scene's interface became a UI v2 tree (study 091), which changes
// every project's JSON, and again when the 2D bounce light and the stepped
// cloud dials added saved settings to every project, for the VR edge setting,
// and for the Android headset setting.
const EXPECTED: u64 = 0xc2f7_b075_3490_4c41;

#[test]
fn workload_projects_match_the_control_byte_for_byte() {
    let mut digest = Digest(0xcbf2_9ce4_8422_2325);
    run(Some(&mut digest), &mut Samples::default());
    assert_eq!(digest.0, EXPECTED, "got {:#x}", digest.0);
}

fn ms(mut v: Vec<Duration>, q: f64) -> f64 {
    v.sort();
    let i = ((v.len() - 1) as f64 * q).round() as usize;
    v[i].as_secs_f64() * 1000.0
}

fn mb(mut v: Vec<usize>) -> f64 {
    v.sort();
    v[v.len() / 2] as f64 / 1_000_000.0
}

#[test]
#[ignore = "a measurement; run with --release --nocapture"]
fn history_cost() {
    let mut samples = Samples::default();
    for _ in 0..5 {
        run(None, &mut samples);
    }
    let Samples {
        edit,
        commit,
        undo,
        redo,
        retained,
        peak,
    } = samples;
    println!("| step | median ms | p95 ms |");
    println!("| --- | --- | --- |");
    for (name, v) in [
        ("edit", edit),
        ("commit", commit),
        ("undo", undo),
        ("redo", redo),
    ] {
        println!(
            "| {name} | {:.3} | {:.3} |",
            ms(v.clone(), 0.5),
            ms(v, 0.95)
        );
    }
    println!(
        "history retained {:.1} MB, peak {:.1} MB",
        mb(retained),
        mb(peak)
    );
}
