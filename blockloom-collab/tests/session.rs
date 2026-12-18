//! Two editors, each with its own project and session, passing updates in
//! process the way the LAN link would.

mod common;

use blockloom_collab::{Session, Step};
use blockloom_core::components::ActorComponent;
use blockloom_core::project::Project;
use blockloom_core::terrain::TerrainSpec;
use common::{Rng, edit, kitchen, mov};

/// What both editors must agree on: everything but the open scene.
fn shared(p: &Project) -> String {
    let mut p = p.clone();
    p.active_scene.clear();
    serde_json::to_string(&p).unwrap()
}

fn first_actor(p: &mut Project) -> &mut blockloom_core::project::Actor {
    p.scenes
        .iter_mut()
        .flat_map(|s| &mut s.actors)
        .next()
        .unwrap()
}

/// One editor: its open project and its session.
struct Editor {
    project: Project,
    session: Session,
}

impl Editor {
    fn send(&mut self) -> Option<Vec<u8>> {
        self.session.local_edit(&self.project);
        self.session.outgoing()
    }

    fn receive(&mut self, bytes: &[u8]) {
        self.session.local_edit(&self.project);
        let incoming = self.session.incoming(bytes).unwrap();
        assert!(incoming.merge.read.is_clean(), "{:?}", incoming.merge.read);
        incoming.change.apply(&mut self.project, true);
        assert_eq!(shared(&self.project), shared(self.session.project()));
    }
}

fn pair() -> (Editor, Editor) {
    let project = kitchen();
    let host = Session::host(&project, 1);
    let (guest, change, report) = Session::join(&host.snapshot(), &project, 2).unwrap();
    assert!(
        change.is_empty(),
        "joining with the same project changes nothing"
    );
    assert!(report.is_clean());
    (
        Editor {
            project: project.clone(),
            session: host,
        },
        Editor {
            project,
            session: guest,
        },
    )
}

#[test]
fn an_edit_reaches_the_other_editor() {
    let (mut a, mut b) = pair();
    let g = &mut first_actor(&mut a.project).graph;
    std::sync::Arc::make_mut(&mut g.strands[0])
        .instructions
        .push(mov("added".into(), 4.0));
    let bytes = a.send().expect("an update");
    b.receive(&bytes);
    assert_eq!(shared(&a.project), shared(&b.project));
    assert!(a.send().is_none(), "nothing new to send");
}

#[test]
fn concurrent_edits_in_one_world_both_stay() {
    let (mut a, mut b) = pair();
    a.project.scenes[0].world.gravity = [0.0, -5.0, 0.0];
    b.project.scenes[0].world.background = "#000000".into();
    let from_a = a.send().unwrap();
    let from_b = b.send().unwrap();
    a.receive(&from_b);
    b.receive(&from_a);
    assert_eq!(shared(&a.project), shared(&b.project));
    assert_eq!(a.project.scenes[0].world.gravity, [0.0, -5.0, 0.0]);
    assert_eq!(a.project.scenes[0].world.background, "#000000");
}

#[test]
fn terrain_stays_with_each_editor() {
    let (mut a, mut b) = pair();
    first_actor(&mut a.project)
        .components
        .insert(ActorComponent::Terrain {
            terrain: TerrainSpec::default(),
        });
    first_actor(&mut a.project).name = "Renamed".into();
    let bytes = a.send().unwrap();
    b.receive(&bytes);
    assert_eq!(first_actor(&mut b.project).name, "Renamed");
    assert!(
        first_actor(&mut b.project).components.terrain().is_none(),
        "terrain isn't sent"
    );
    assert!(
        first_actor(&mut a.project).components.terrain().is_some(),
        "and isn't lost"
    );
}

/// Both people edit for a while, swapping updates now and then, as the
/// editor would over the LAN link: they end with the same project.
#[test]
fn a_long_session_converges() {
    let (mut a, mut b) = pair();
    let mut rng = Rng(0x2545_f491_4f6c_dd1d);
    for n in 0..400 {
        edit(&mut a.project, &mut rng, n);
        edit(&mut b.project, &mut rng, 10_000 + n);
        a.session.local_edit(&a.project);
        b.session.local_edit(&b.project);
        if rng.below(5) == 0 {
            let from_a = a.send();
            let from_b = b.send();
            if let Some(bytes) = from_b {
                a.receive(&bytes);
            }
            if let Some(bytes) = from_a {
                b.receive(&bytes);
            }
        }
    }
    let from_a = a.send();
    let from_b = b.send();
    if let Some(bytes) = from_b {
        a.receive(&bytes);
    }
    if let Some(bytes) = from_a {
        b.receive(&bytes);
    }
    assert_eq!(shared(&a.project), shared(&b.project));
}

impl Editor {
    fn undo(&mut self, back: bool) {
        let change = self.session.step(back).unwrap().expect("a step");
        change.apply(&mut self.project, true);
        assert_eq!(shared(&self.project), shared(self.session.project()));
    }
}

/// Undo takes back this person's own edit, even in an actor a teammate
/// changed since, and keeps the teammate's edit.
#[test]
fn undo_leaves_a_teammates_edit() {
    let (mut a, mut b) = pair();
    let name = first_actor(&mut a.project).name.clone();
    first_actor(&mut a.project).name = "Mine".into();
    let from_a = a.send().unwrap();
    b.receive(&from_a);
    let theirs = mov("theirs".into(), 2.0);
    std::sync::Arc::make_mut(&mut first_actor(&mut b.project).graph.strands[0])
        .instructions
        .push(theirs);
    let from_b = b.send().unwrap();
    a.receive(&from_b);

    assert!(a.session.can_undo());
    a.undo(true);
    let actor = first_actor(&mut a.project);
    assert_eq!(actor.name, name, "my rename is undone");
    let ids = |a: &blockloom_core::project::Actor| -> Vec<String> {
        a.graph.strands[0]
            .instructions
            .iter()
            .map(|i| i.id.clone())
            .collect()
    };
    assert!(
        ids(actor).contains(&"theirs".to_string()),
        "their block stays"
    );

    // The undo is an edit like any other: it reaches the teammate.
    let undo = a.session.outgoing().unwrap();
    b.receive(&undo);
    assert_eq!(shared(&a.project), shared(&b.project));
    // The teammate's own step is still theirs to undo.
    b.undo(true);
    assert!(!ids(first_actor(&mut b.project)).contains(&"theirs".to_string()));
    assert_eq!(first_actor(&mut b.project).name, name);

    a.undo(false);
    assert_eq!(
        first_actor(&mut a.project).name,
        "Mine",
        "redo puts it back"
    );
}

/// A run of keystrokes is one step, and housekeeping isn't undoable.
#[test]
fn keystrokes_join_one_step() {
    let (mut a, _) = pair();
    let name = first_actor(&mut a.project).name.clone();
    for (n, step) in [Step::New, Step::Join, Step::Join].into_iter().enumerate() {
        first_actor(&mut a.project).name = format!("Typing{n}");
        assert!(a.session.local_step(&a.project, step));
    }
    a.project.scenes[0].world.background = "#123456".into();
    assert!(a.session.local_step(&a.project, Step::Quiet));
    a.undo(true);
    assert_eq!(first_actor(&mut a.project).name, name);
    assert_eq!(a.project.scenes[0].world.background, "#123456");
    assert!(!a.session.can_undo());
}

/// Hosting skips reading the document back: what it keeps must be what a
/// read would give.
#[test]
fn host_keeps_what_the_document_reads() {
    let mut p = kitchen();
    let dup = first_actor(&mut p).graph.strands[0].instructions[0].clone();
    std::sync::Arc::make_mut(&mut first_actor(&mut p).graph.strands[0])
        .instructions
        .push(dup);
    let session = Session::host(&p, 1);
    let (read, report) = blockloom_collab::Replica::new(&p, 2).project(&p);
    assert!(report.is_clean(), "{report:?}");
    assert_eq!(
        serde_json::to_string(session.project()).unwrap(),
        serde_json::to_string(&read).unwrap()
    );
}
