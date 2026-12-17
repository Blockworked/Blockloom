//! Two editors, each with its own project and session, passing updates in
//! process the way the LAN link would.

mod common;

use blockloom_collab::Session;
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
    g.strands[0].instructions.push(mov("added".into(), 4.0));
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
