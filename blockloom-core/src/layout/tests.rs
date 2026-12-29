use super::*;
use crate::{
    prefab,
    project::{Actor, read_project_dir, save_project},
    resources::ResourceIndex,
    scene::Visual,
};
use tempfile::tempdir;

fn blank() -> Project {
    let mut p = Project::starter("Courtyard", Mode::TwoD);
    p.actors.clear();
    p
}

fn publish(c: &Candidate, dir: &Path) -> Project {
    let mut index = ResourceIndex::default();
    for (path, source) in &c.record.sources {
        index.entry(path).id.clone_from(&source.id);
    }
    for (path, bytes) in &c.files {
        crate::files::write_atomic(&dir.join(path), bytes).unwrap();
    }
    index.save(dir).unwrap();
    save_project(&c.project, dir).unwrap();
    let issues = crate::checkout::validate(dir);
    assert!(issues.is_empty(), "{issues:?}");
    let project = read_project_dir(dir).unwrap();
    let report = verify(&project, dir, &c.record).unwrap();
    assert_eq!(report.digest, c.report.digest);
    project
}

#[test]
fn baked_layout_reopens_and_keeps_the_hand_edit() {
    let dir = tempdir().unwrap();
    let mut s = Spec::default();
    s.rooms[1].style = Style::Garden;
    let first = preview(&blank(), dir.path(), &s, None).unwrap();
    assert_eq!(first.report.route, ["entry", "orchard", "entry", "bell"]);
    let mut project = publish(&first, dir.path());
    let actor = &first.record.ids["room/orchard/floor"];
    let edited = project.actor_mut(actor).unwrap();
    edited.name = "My orchard".into();
    edited.components.set_visual(Visual::Rect {
        size: [SIZE; 2],
        color: "#127077".into(),
    });
    prefab::link_mut(edited)
        .unwrap()
        .overrides
        .push("Look.visual".into());
    let gate_id = &first.record.ids["gate/bell/entry"];
    let gate = project.actor_mut(gate_id).unwrap();
    gate.name = "Copper gate".into();
    let mut paint = gate.visual().unwrap().clone();
    paint.set_color("#EFA55D".into());
    gate.components.set_visual(paint);
    let authored = project.add_actor(Actor::new(
        "Hand drawing",
        Visual::Circle {
            color: "#ffffff".into(),
            radius: 4.,
        },
    ));
    let original = project.clone();
    s.revision += 1;
    s.rooms[1].style = Style::Stone;
    let next = preview(&project, dir.path(), &s, Some(&first.record)).unwrap();
    assert_eq!(project, original);
    assert_eq!(first.record.ids, next.record.ids);
    let after = publish(&next, dir.path());
    assert_eq!(after.actor(&authored), original.actor(&authored));
    assert!(crate::change::same_actor(
        after.actor(gate_id).unwrap(),
        original.actor(gate_id).unwrap()
    ));
    assert_eq!(after.actor(actor).unwrap().name, "My orchard");
    assert_eq!(
        after.actor(actor).unwrap().visual(),
        original.actor(actor).unwrap().visual()
    );
    assert_eq!(
        after.actor(&first.record.ids["room/entry/floor"]),
        original.actor(&first.record.ids["room/entry/floor"])
    );
    assert!(!next.report.changed.is_empty());
    assert_eq!(next.report.changed.len(), next.report.edits.len());
    let edit = next
        .report
        .edits
        .iter()
        .find(|e| e.actor == "My orchard")
        .unwrap();
    assert!(edit.override_kept);
    assert_eq!(edit.before, edit.after);
    assert_ne!(edit.prior, edit.next);
    let mut replaced = after.actor(actor).unwrap().clone();
    replaced.name = "Overwrite".into();
    assert!(kit::delta(original.actor(actor).unwrap(), &replaced).is_err());
}

#[test]
fn bad_contracts_never_stage_assets() {
    let dir = tempdir().unwrap();
    let original = blank();
    let cases: &[(fn(&mut Spec), Status)] = &[
        (|s| s.rooms[2].id = "entry".into(), Status::Invalid),
        (|s| s.rooms[2].cell = [0, 0], Status::Invalid),
        (|s| s.rooms[2].cell = [i32::MIN, 0], Status::Invalid),
        (|s| s.rooms[2].cell = [2, 1], Status::Invalid),
        (|s| s.links.push(s.links[0].clone()), Status::Invalid),
        (|s| s.links[0].gate = true, Status::Impossible),
        (|s| s.links[1].gate = false, Status::Impossible),
        (|s| s.optional.push("orchard".into()), Status::Impossible),
        (|s| s.required = 2, Status::Impossible),
        (
            |s| s.intent.as_mut().unwrap().max_actors = 5,
            Status::Impossible,
        ),
        (
            |s| {
                s.intent
                    .as_mut()
                    .unwrap()
                    .questions
                    .push("Which avatar?".into())
            },
            Status::Unknown,
        ),
        (
            |s| s.intent.as_mut().unwrap().target = "unknown".into(),
            Status::Unknown,
        ),
    ];
    for (mutate, expected) in cases {
        let mut s = Spec::default();
        mutate(&mut s);
        let e = preview(&original, dir.path(), &s, None).unwrap_err();
        assert_eq!(&e.status, expected, "{e}");
    }
    assert!(dir.path().read_dir().unwrap().next().is_none());
    assert!(original.actors.is_empty());
}

#[test]
fn stale_sources_edits_and_deletions_stop_regeneration() {
    let dir = tempdir().unwrap();
    let c = preview(&blank(), dir.path(), &Spec::default(), None).unwrap();
    let p = publish(&c, dir.path());
    let mut s = c.record.spec.clone();
    s.revision += 1;
    let mut pin = s.clone();
    pin.rooms
        .iter_mut()
        .find(|r| r.id == "entry")
        .unwrap()
        .style = Style::Stone;
    assert_eq!(
        preview(&p, dir.path(), &pin, Some(&c.record))
            .unwrap_err()
            .subject,
        "entry"
    );
    let mut lost = p.clone();
    lost.remove_actor(&c.record.ids["room/entry/floor"]);
    assert!(preview(&lost, dir.path(), &s, Some(&c.record)).is_err());
    let mut moved = p.clone();
    moved
        .actor_mut(&c.record.ids["gate/bell/entry"])
        .unwrap()
        .components
        .placement_mut()
        .position[1] += 1.;
    assert!(verify(&moved, dir.path(), &c.record).is_err());
    let path = dir.path().join(c.files.keys().next().unwrap());
    std::fs::write(&path, b"edited").unwrap();
    assert_eq!(
        preview(&p, dir.path(), &s, Some(&c.record))
            .unwrap_err()
            .status,
        Status::Unknown
    );
    assert_eq!(std::fs::read(path).unwrap(), b"edited");
}
