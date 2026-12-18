//! Study 088's eight pairs of concurrent edits. Each pair starts from one
//! shared base, A and B each make their edit, and four replicas merge the
//! two in different orders. They must all save the same bytes, keep every
//! block at most once, compile, and match the outcome written down here.

use blockloom_collab::{MergeReport, Replica, Report, unique_ids};
use blockloom_core::blocks::{ActorGraph, Instruction, InstructionKind, Strand, VariableDef};
use blockloom_core::components::ActorComponent;
use blockloom_core::project::{Actor, Project, read_project_dir};
use blockloom_core::scene::Visual;
use blockloom_core::value::Value;
use blockstitch_core::Body;
use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

fn ins(id: &str, kind: InstructionKind) -> Instruction {
    Instruction {
        id: id.to_string(),
        kind,
    }
}

fn say(id: &str, text: &str) -> Instruction {
    ins(
        id,
        InstructionKind::Say {
            text: Value::text(text),
        },
    )
}

fn mov(id: &str, steps: f64) -> Instruction {
    ins(
        id,
        InstructionKind::Move {
            steps: Value::number(steps),
        },
    )
}

fn strand(id: &str, x: i32, instructions: Vec<Instruction>) -> Arc<Strand> {
    Arc::new(Strand {
        id: id.to_string(),
        x,
        y: 0,
        instructions: instructions.into(),
    })
}

/// The golden 2D kitchen project plus a player with a few strands and an
/// enemy, all with fixed ids.
fn base() -> Project {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../blockloom-core/tests/fixtures/golden/kitchen-2d/input");
    let mut project = read_project_dir(&dir).expect("golden project");
    let visual = Visual::Rect {
        color: "#FFFFFF".into(),
        size: [10.0, 10.0],
    };
    let mut player = Actor::new("Player", visual.clone());
    player.id = "player".into();
    player.graph.variables = vec![
        VariableDef {
            name: "speed".into(),
            value: blockstitch_core::value::Evaluated::Number(0.0),
        },
        VariableDef {
            name: "score".into(),
            value: blockstitch_core::value::Evaluated::Number(0.0),
        },
    ];
    player.graph.strands = vec![
        strand(
            "s1",
            0,
            vec![
                ins("w1", InstructionKind::WhenStarted),
                mov("m1", 10.0),
                ins(
                    "v1",
                    InstructionKind::SetVariable {
                        name: "speed".into(),
                        value: Value::number(5.0),
                    },
                ),
                ins(
                    "if1",
                    InstructionKind::If {
                        condition: Value::Var {
                            name: "speed".into(),
                        },
                        body: vec![say("say1", "hi")].into(),
                    },
                ),
            ],
        ),
        strand("s2", 200, vec![mov("m2", 1.0), say("t2", "two")]),
        strand(
            "s3",
            400,
            vec![
                ins(
                    "w3",
                    InstructionKind::Wait {
                        duration: Value::number(1.0),
                    },
                ),
                say("x3", "three"),
            ],
        ),
        strand(
            "s4",
            600,
            vec![ins(
                "r4",
                InstructionKind::Repeat {
                    count: Value::number(3.0),
                    body: vec![mov("m4", 7.0)].into(),
                },
            )],
        ),
        strand(
            "s5",
            800,
            vec![ins(
                "f5",
                InstructionKind::Forever {
                    body: vec![say("in5", "five")].into(),
                },
            )],
        ),
        strand(
            "s6",
            1000,
            vec![ins(
                "f6",
                InstructionKind::Forever {
                    body: vec![say("in6", "six")].into(),
                },
            )],
        ),
    ];
    let mut enemy = Actor::new("Enemy", visual);
    enemy.id = "enemy".into();
    let scene = project.active_scene_mut();
    scene.actors.push(player);
    scene.actors.push(enemy);
    project
}

fn player(p: &mut Project) -> &mut ActorGraph {
    &mut p
        .actors
        .iter_mut()
        .find(|a| a.id == "player")
        .unwrap()
        .graph
}

fn strand_of<'a>(g: &'a mut ActorGraph, id: &str) -> &'a mut Strand {
    g.strands
        .iter_mut()
        .find(|s| s.id == id)
        .map(Arc::make_mut)
        .unwrap()
}

/// Takes the instruction `id` out of wherever it is.
fn take(list: &mut Body<InstructionKind>, id: &str) -> Option<Instruction> {
    if let Some(i) = list.iter().position(|x| x.id == id) {
        return Some(list.remove(i));
    }
    for ins in list.iter_mut() {
        for slot in 0..16 {
            if let Some(body) = blockstitch_core::graph::BlockKind::body_mut(&mut ins.kind, slot)
                && let Some(found) = take(body, id)
            {
                return Some(found);
            }
        }
    }
    None
}

fn find<'a>(list: &'a mut Body<InstructionKind>, id: &str) -> Option<&'a mut Instruction> {
    let mut found: Option<&'a mut Instruction> = None;
    for ins in list.iter_mut() {
        ins.walk_mut(&mut |i| {
            if i.id == id && found.is_none() {
                // Safe: the walk visits each instruction once and we stop at the first hit.
                found = Some(unsafe { &mut *(i as *mut Instruction) });
            }
        });
        if found.is_some() {
            break;
        }
    }
    found
}

fn find_in<'a>(g: &'a mut ActorGraph, id: &str) -> Option<&'a mut Instruction> {
    g.strands
        .iter_mut()
        .find_map(|s| find(&mut Arc::make_mut(s).instructions, id))
}

fn take_from(g: &mut ActorGraph, id: &str) -> Instruction {
    let found = g
        .strands
        .iter_mut()
        .find_map(|s| take(&mut Arc::make_mut(s).instructions, id))
        .expect("instruction");
    g.strands.retain(|s| !s.instructions.is_empty());
    found
}

fn ids(g: &ActorGraph) -> Vec<String> {
    let mut out = Vec::new();
    g.walk_instructions(&mut |i| out.push(i.id.clone()));
    out
}

fn location(g: &ActorGraph, id: &str) -> Option<String> {
    for s in &g.strands {
        let mut found = None;
        for top in &s.instructions {
            top.walk(&mut |i| {
                if i.id == id {
                    found = Some(s.id.clone());
                }
            });
        }
        if found.is_some() {
            return found;
        }
    }
    None
}

struct Outcome {
    merged: Project,
    report: Report,
    /// A's merge of B's edit.
    merge: MergeReport,
}

/// Runs one pair: `a` and `b` each edit the shared base; four replicas
/// merge them (A takes B's, B takes A's, and two fresh copies take both in
/// opposite orders), and all four must save identical JSON.
fn run(
    prepare: impl Fn(&mut Project),
    a: impl Fn(&mut Project),
    b: impl Fn(&mut Project),
) -> Outcome {
    let mut p0 = base();
    prepare(&mut p0);
    // The golden project repeats one block id; sharing renames the copy.
    unique_ids(&mut p0);
    let ra = Replica::new(&p0, 1);
    let snapshot = ra.snapshot();
    let rb = Replica::from_snapshot(&snapshot, 2).unwrap();
    let (read_back, report) = rb.project(&p0);
    assert!(report.is_clean(), "{report:?}");
    same(&read_back, &p0, "the base reads back unchanged");

    let start = ra.version();
    let mut pa = p0.clone();
    a(&mut pa);
    ra.commit(&pa);
    let mut pb = p0.clone();
    b(&mut pb);
    rb.commit(&pb);
    let from_a = ra.updates_since(&start);
    let from_b = rb.updates_since(&start);

    let merge = ra.merge(&from_b).unwrap();
    rb.merge(&from_a).unwrap();
    let rc = Replica::from_snapshot(&snapshot, 3).unwrap();
    rc.merge(&from_a).unwrap();
    rc.merge(&from_b).unwrap();
    let rd = Replica::from_snapshot(&snapshot, 4).unwrap();
    rd.merge(&from_b).unwrap();
    rd.merge(&from_a).unwrap();

    let (merged, report) = ra.project(&pa);
    for (name, r, local) in [("B", &rb, &pb), ("C", &rc, &p0), ("D", &rd, &p0)] {
        let (other, other_report) = r.project(local);
        let mut a = merged.clone();
        let mut o = other;
        // Which scene is open stays each editor's own.
        a.active_scene.clear();
        o.active_scene.clear();
        same(&a, &o, &format!("replica {name} saved different bytes"));
        assert_eq!(report, other_report, "replica {name} reported differently");
    }
    check(&merged);
    Outcome {
        merged,
        report,
        merge,
    }
}

/// Fails with the JSON paths that differ, not two megabyte strings.
fn same(a: &Project, b: &Project, what: &str) {
    let (a, b) = (
        serde_json::to_value(a).unwrap(),
        serde_json::to_value(b).unwrap(),
    );
    let mut out = Vec::new();
    diff("", &a, &b, &mut out);
    if !out.is_empty() {
        let dir = std::env::temp_dir();
        std::fs::write(
            dir.join("same-a.json"),
            serde_json::to_string_pretty(&a).unwrap(),
        )
        .unwrap();
        std::fs::write(
            dir.join("same-b.json"),
            serde_json::to_string_pretty(&b).unwrap(),
        )
        .unwrap();
    }
    assert!(out.is_empty(), "{what}:\n{}", out.join("\n"));
}

fn diff(path: &str, a: &serde_json::Value, b: &serde_json::Value, out: &mut Vec<String>) {
    use serde_json::Value::{Array, Object};
    match (a, b) {
        (Object(x), Object(y)) => {
            for k in x.keys().chain(y.keys().filter(|k| !x.contains_key(*k))) {
                let n = serde_json::Value::Null;
                diff(
                    &format!("{path}.{k}"),
                    x.get(k).unwrap_or(&n),
                    y.get(k).unwrap_or(&n),
                    out,
                );
            }
        }
        (Array(x), Array(y)) if x.len() == y.len() => {
            for (i, (p, q)) in x.iter().zip(y).enumerate() {
                diff(&format!("{path}[{i}]"), p, q, out);
            }
        }
        _ if a != b => {
            let s = |v: &serde_json::Value| v.to_string().chars().take(300).collect::<String>();
            out.push(format!("{path}: {} != {}", s(a), s(b)));
        }
        _ => {}
    }
}

fn json(p: &Project) -> String {
    serde_json::to_string(p).unwrap()
}

/// What any merge must hold: ids unique, headers first, every variable a
/// block reads declared, every strand compiles, and the JSON loads back.
fn check(p: &Project) {
    for scene in &p.scenes {
        for actor in &scene.actors {
            let g = &actor.graph;
            let all = ids(g);
            let unique: HashSet<&String> = all.iter().collect();
            assert_eq!(
                unique.len(),
                all.len(),
                "an instruction id appears twice in {}",
                actor.name
            );
            for s in &g.strands {
                for (i, ins) in s.instructions.iter().enumerate() {
                    assert!(
                        i == 0 || !ins.is_header(),
                        "header block {} not first in its strand",
                        ins.id
                    );
                }
            }
            let declared: HashSet<&str> = g
                .variables
                .iter()
                .chain(&p.globals)
                .map(|v| v.name.as_str())
                .collect();
            for s in &g.strands {
                for top in &s.instructions {
                    top.walk_refs(&mut |kind, name| {
                        if kind == blockstitch_core::graph::RefKind::Variable {
                            assert!(declared.contains(name), "{name} is read but not declared");
                        }
                    });
                }
            }
            blockloom_core::vm::compile(g);
        }
    }
    let text = json(p);
    let back: Project = serde_json::from_str(&text).expect("merged project loads");
    assert_eq!(json(&back), text);
}

#[test]
fn a_both_append_to_one_stack() {
    let out = run(
        |_| {},
        |p| {
            strand_of(player(p), "s1")
                .instructions
                .push(say("a_new", "from A"))
        },
        |p| {
            strand_of(player(p), "s1")
                .instructions
                .push(say("b_new", "from B"))
        },
    );
    let mut merged = out.merged;
    let s1: Vec<String> = strand_of(player(&mut merged), "s1")
        .instructions
        .iter()
        .map(|i| i.id.clone())
        .collect();
    assert_eq!(&s1[..4], &["w1", "m1", "v1", "if1"]);
    let tail: HashSet<&str> = s1[4..].iter().map(String::as_str).collect();
    assert_eq!(tail, HashSet::from(["a_new", "b_new"]), "both appends kept");
    assert!(out.report.is_clean());
    assert!(out.merge.conflicts.is_empty(), "{:?}", out.merge.conflicts);
}

#[test]
fn b_drag_a_loop_while_editing_inside_it() {
    let out = run(
        |_| {},
        |p| {
            let g = player(p);
            let r4 = take_from(g, "r4");
            strand_of(g, "s1").instructions.push(r4);
        },
        |p| {
            if let InstructionKind::Move { steps } = &mut find_in(player(p), "m4").unwrap().kind {
                *steps = Value::number(9.0);
            }
        },
    );
    let mut merged = out.merged;
    let g = player(&mut merged);
    assert_eq!(location(g, "r4").as_deref(), Some("s1"), "the loop moved");
    let m4 = find_in(g, "m4").unwrap().kind.clone();
    assert_eq!(
        m4,
        InstructionKind::Move {
            steps: Value::number(9.0)
        },
        "the edit inside it kept"
    );
    assert!(
        g.strands.iter().all(|s| s.id != "s4"),
        "the emptied strand is gone"
    );
    assert!(out.report.is_clean());
    assert!(out.merge.conflicts.is_empty(), "{:?}", out.merge.conflicts);
}

#[test]
fn c_delete_an_if_while_inserting_into_it() {
    let out = run(
        |_| {},
        |p| {
            take_from(player(p), "if1");
        },
        |p| {
            if let InstructionKind::If { body, .. } = &mut find_in(player(p), "if1").unwrap().kind {
                body.push(say("c_new", "inside"));
            }
        },
    );
    let mut merged = out.merged;
    let g = player(&mut merged);
    assert!(find_in(g, "if1").is_none(), "the delete wins");
    assert!(find_in(g, "say1").is_none(), "what was inside goes with it");
    assert_eq!(
        out.report.orphaned,
        vec!["c_new".to_string()],
        "the insert is reported, not silently dropped"
    );
}

#[test]
fn d_crossing_strand_drags() {
    let out = run(
        |_| {},
        |p| {
            let g = player(p);
            let moved = std::mem::take(&mut strand_of(g, "s2").instructions);
            strand_of(g, "s3").instructions.extend(moved);
            g.strands.retain(|s| !s.instructions.is_empty());
        },
        |p| {
            let g = player(p);
            let moved = std::mem::take(&mut strand_of(g, "s3").instructions);
            strand_of(g, "s2").instructions.extend(moved);
            g.strands.retain(|s| !s.instructions.is_empty());
        },
    );
    let mut merged = out.merged;
    let g = player(&mut merged);
    for id in ["m2", "t2", "w3", "x3"] {
        assert!(location(g, id).is_some(), "{id} kept");
    }
    // Each block's last move wins: A moved s2's blocks into s3 and B moved
    // s3's into s2, so both strands survive with their blocks swapped.
    assert_eq!(location(g, "m2").as_deref(), Some("s3"));
    assert_eq!(location(g, "w3").as_deref(), Some("s2"));
    assert!(out.report.is_clean());
}

#[test]
fn d2_crossing_nests_make_no_cycle() {
    let out = run(
        |_| {},
        |p| {
            let g = player(p);
            let f5 = take_from(g, "f5");
            if let InstructionKind::Forever { body } = &mut find_in(g, "f6").unwrap().kind {
                body.push(f5);
            }
        },
        |p| {
            let g = player(p);
            let f6 = take_from(g, "f6");
            if let InstructionKind::Forever { body } = &mut find_in(g, "f5").unwrap().kind {
                body.push(f6);
            }
        },
    );
    let mut merged = out.merged;
    let g = player(&mut merged);
    // One drag wins; the other would have put a loop inside itself.
    let nested = location(g, "f5") == location(g, "f6");
    assert!(nested, "one loop ends up inside the other");
    for id in ["f5", "f6", "in5", "in6"] {
        assert!(location(g, id).is_some(), "{id} kept");
    }
    assert!(out.report.is_clean());
}

#[test]
fn e_both_rename_one_variable() {
    let rename = |to: &'static str| {
        move |p: &mut Project| {
            player(p).rename_variable("speed", to).unwrap();
        }
    };
    let out = run(|_| {}, rename("velocity"), rename("pace"));
    let mut merged = out.merged;
    let g = player(&mut merged);
    let name = g.variables[0].name.clone();
    assert!(name == "velocity" || name == "pace");
    assert_eq!(g.variables.len(), 2, "still two variables");
    // Every read follows the one name that won.
    let InstructionKind::SetVariable { name: set, .. } = &find_in(g, "v1").unwrap().kind else {
        panic!()
    };
    assert_eq!(set, &name);
    assert_eq!(
        out.merge.conflicts.len(),
        1,
        "the rename is shown: {:?}",
        out.merge.conflicts
    );
}

#[test]
fn f_both_move_one_block_to_different_stacks() {
    let out = run(
        |_| {},
        |p| {
            let g = player(p);
            let m1 = take_from(g, "m1");
            strand_of(g, "s2").instructions.push(m1);
        },
        |p| {
            let g = player(p);
            let m1 = take_from(g, "m1");
            strand_of(g, "s3").instructions.push(m1);
        },
    );
    let mut merged = out.merged;
    let g = player(&mut merged);
    let at = location(g, "m1");
    assert!(
        at.as_deref() == Some("s2") || at.as_deref() == Some("s3"),
        "one move wins: {at:?}"
    );
    assert_eq!(
        out.merge.conflicts.len(),
        1,
        "the losing move is shown: {:?}",
        out.merge.conflicts
    );
    assert!(out.report.is_clean());
}

#[test]
fn g_component_field_and_another_actor() {
    let out = run(
        |_| {},
        |p| {
            let player = p.actors.iter_mut().find(|a| a.id == "player").unwrap();
            for c in &mut player.components.0 {
                if let ActorComponent::Place { placement } = c {
                    placement.position[0] = 123.0;
                }
            }
        },
        |p| p.actors.iter_mut().find(|a| a.id == "enemy").unwrap().name = "Boss".into(),
    );
    let merged = out.merged;
    let player = merged.actors.iter().find(|a| a.id == "player").unwrap();
    let x = player.components.0.iter().find_map(|c| match c {
        ActorComponent::Place { placement } => Some(placement.position[0]),
        _ => None,
    });
    assert_eq!(x, Some(123.0));
    assert_eq!(
        merged.actors.iter().find(|a| a.id == "enemy").unwrap().name,
        "Boss"
    );
    assert!(out.merge.conflicts.is_empty(), "{:?}", out.merge.conflicts);
}

#[test]
fn h_paste_while_the_other_undoes() {
    // B's earlier edit (speed set to 6) is already shared; B now undoes it
    // while A pastes a fragment that reads `score`.
    let out = run(
        |p| {
            if let InstructionKind::SetVariable { value, .. } =
                &mut find_in(player(p), "v1").unwrap().kind
            {
                *value = Value::number(6.0);
            }
        },
        |p| {
            player(p).strands.push(strand(
                "paste",
                1200,
                vec![
                    ins("p1", InstructionKind::WhenClicked),
                    ins(
                        "p2",
                        InstructionKind::ChangeVariable {
                            name: "score".into(),
                            value: Value::number(1.0),
                        },
                    ),
                ],
            ));
        },
        |p| {
            if let InstructionKind::SetVariable { value, .. } =
                &mut find_in(player(p), "v1").unwrap().kind
            {
                *value = Value::number(5.0);
            }
        },
    );
    let mut merged = out.merged;
    let g = player(&mut merged);
    assert_eq!(
        location(g, "p2").as_deref(),
        Some("paste"),
        "the paste kept"
    );
    let InstructionKind::SetVariable { value, .. } = &find_in(g, "v1").unwrap().kind else {
        panic!()
    };
    assert_eq!(value, &Value::number(5.0), "the undo kept");
    assert!(out.merge.conflicts.is_empty(), "{:?}", out.merge.conflicts);
    assert!(out.report.is_clean());
}
