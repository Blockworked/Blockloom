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
fn changing_the_middle_module_never_rewrites_either_pinned_end() {
    let dir = tempdir().unwrap();
    let mut spec: Spec =
        serde_json::from_str(include_str!("../../../tests/layout/clinic.json")).unwrap();
    let first = preview(&blank(), dir.path(), &spec, None).unwrap();
    assert_eq!(first.report.route, ["porch", "entry", "bell"]);
    assert_eq!(first.report.traversal.turns, 2);
    let mut source = publish(&first, dir.path());
    let ids = &first.record.ids;
    for role in ["room/porch/floor", "room/bell/floor"] {
        source.actor_mut(&ids[role]).unwrap().name = format!("Handmade {role}");
    }
    spec.revision += 1;
    spec.rooms[1].style = Style::Stone;
    let next = preview(&source, dir.path(), &spec, Some(&first.record)).unwrap();
    assert_eq!(next.record.ids, *ids);
    assert_eq!(first.report.traversal, next.report.traversal);
    let changed = publish(&next, dir.path());
    for (role, id) in ids {
        if role.starts_with("room/porch/") || role.starts_with("room/bell/") {
            assert_eq!(changed.actor(id), source.actor(id), "{role}");
        }
    }
    let middle = &ids["room/entry/floor"];
    assert_ne!(
        changed.actor(middle).unwrap().visual(),
        source.actor(middle).unwrap().visual()
    );
    let mut bad = spec;
    bad.revision += 1;
    bad.rooms[0].style = Style::Garden;
    let refused = preview(&changed, dir.path(), &bad, Some(&next.record)).unwrap_err();
    assert_eq!(refused.subject, "porch");
    assert!(refused.message.contains("Pinned"));
    assert_eq!(read_project_dir(dir.path()).unwrap(), changed);
}

#[test]
fn a_mesh_tangent_to_the_skin_cannot_qualify_a_turn() {
    let dir = tempdir().unwrap();
    let garden = preview(&blank(), dir.path(), &Spec::default(), None).unwrap();
    let mut project = publish(&garden, dir.path());
    assert_eq!(project.world.navigation.agent_radius, 20.);
    project.world.navigation.agent_radius = 18.;
    let issue = verify(&project, dir.path(), &garden.record).unwrap_err();
    assert_eq!(issue.status, Status::Unknown);
    assert_eq!(issue.subject, "navigation");
}

#[test]
fn an_added_simulation_cannot_inherit_a_baked_verdict() {
    use crate::simulation::{Graph, Preset};
    let dir = tempdir().unwrap();
    let garden = preview(&blank(), dir.path(), &Spec::default(), None).unwrap();
    let mut project = publish(&garden, dir.path());
    project.simulation = Some(Graph::preset(Preset::Fireflies));
    let original = project.clone();
    let issue = verify(&project, dir.path(), &garden.record).unwrap_err();
    assert_eq!(issue.status, Status::Unknown);
    assert_eq!(issue.subject, "Simulation");
    let mut request = garden.record.spec.clone();
    request.revision += 1;
    let refused = preview(&project, dir.path(), &request, Some(&garden.record)).unwrap_err();
    assert_eq!(refused, issue);
    assert_eq!(project, original);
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
    type InvalidSpec = (fn(&mut Spec), Status);
    let cases: &[InvalidSpec] = &[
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

#[test]
fn shortcut_changes_real_ports_and_the_reopened_crossing_proof() {
    let dir = tempdir().unwrap();
    let link = |a: usize, b: usize| Link {
        a: a.to_string(),
        b: b.to_string(),
        gate: b == 5 && a == 4,
    };
    let spec = Spec {
        rooms: [[0, 0], [1, 0], [2, 0], [2, 1], [1, 1], [0, 1]]
            .into_iter()
            .enumerate()
            .map(|(i, cell)| Room {
                id: i.to_string(),
                cell,
                pinned: true,
                style: Style::Either,
            })
            .collect(),
        links: (1..=5).map(|i| link(i - 1, i)).collect(),
        start: "0".into(),
        exit: "5".into(),
        pickups: vec!["1".into()],
        protected: vec!["5".into()],
        optional: vec![],
        intent: Some(Intent {
            prefer: Style::Garden,
            shortcuts: vec![link(1, 4), link(0, 5)],
            max_steps: 3,
            ..Intent::default()
        }),
        ..Spec::default()
    };
    let made = preview(&blank(), dir.path(), &spec, None).unwrap();
    let project = publish(&made, dir.path());
    let report = verify(&project, dir.path(), &made.record).unwrap();
    assert_eq!(report.traversal.links, report.spec.links);
    assert_eq!(report.traversal.opening, 112);
    assert!(report.traversal.reserved_radius * 2 < report.traversal.opening);
    assert_eq!(report.traversal.solids["gate/4/5"], [148, 264, 172, 376]);
    assert_eq!(report.traversal.solids.len(), 6 * 4 + 6 * 2 + 1);
    assert_eq!(report.decisions, 4);
    assert_eq!(made.report.optimal, Some(true));
    assert_eq!(report.optimal, None);
    assert_eq!(report.route, ["0", "1", "4", "5"]);
    assert_eq!(report.spec.links.len(), 6);
    assert!(report.spec.links.contains(&link(1, 4)));
    assert!(!report.spec.links.contains(&link(0, 5)));
    assert_eq!(made.record.spec.intent.as_ref().unwrap().shortcuts.len(), 2);
    assert!(report.spec.intent.unwrap().shortcuts.is_empty());
    assert!(report.spec.rooms.iter().all(|r| r.style == Style::Garden));
    let mut forged = made.record.clone();
    forged
        .spec
        .intent
        .as_mut()
        .unwrap()
        .shortcuts
        .retain(|l| *l != link(1, 4));
    assert_eq!(
        verify(&project, dir.path(), &forged).unwrap_err().subject,
        "Contract"
    );
    let mut forged = made.record;
    forged.resolved.links.push(link(0, 5));
    assert!(verify(&project, dir.path(), &forged).is_err());
}

#[test]
fn worldgen_sites_constrain_every_baked_room_including_free_layouts() {
    let dir = tempdir().unwrap();
    let mut s = Spec::default();
    s.intent.as_mut().unwrap().site = Some(Site {
        scale: 3,
        minimum: 74,
    });
    let candidate = preview(&blank(), dir.path(), &s, None).unwrap();
    assert_eq!(
        candidate.report.levels,
        BTreeMap::from([
            ("entry".into(), 84),
            ("bell".into(), 74),
            ("orchard".into(), 86),
            ("gallery".into(), 90)
        ])
    );
    let project = publish(&candidate, dir.path());
    let mut false_claim = candidate.record;
    for contract in [&mut false_claim.spec, &mut false_claim.resolved] {
        contract
            .intent
            .as_mut()
            .unwrap()
            .site
            .as_mut()
            .unwrap()
            .minimum = 75;
    }
    assert_eq!(
        verify(&project, dir.path(), &false_claim)
            .unwrap_err()
            .subject,
        "bell"
    );
    s.arrange = true;
    let site = s.intent.as_mut().unwrap().site.as_mut().unwrap();
    site.minimum = 75;
    let issue = preview(&blank(), dir.path(), &s, None).unwrap_err();
    assert_eq!(issue.status, Status::Impossible);
    assert_eq!(issue.subject, "bell");
    s.seed = 123;
    s.intent.as_mut().unwrap().site.as_mut().unwrap().minimum = 56;
    s.rooms.iter_mut().for_each(|r| r.pinned = false);
    let free = preview(&blank(), dir.path(), &s, None).unwrap();
    assert!(free.report.levels.values().all(|&level| level >= 56));
    assert_ne!(
        free.report
            .spec
            .rooms
            .iter()
            .find(|r| r.id == s.start)
            .unwrap()
            .cell,
        [0, 0]
    );
    s.budget = 2;
    assert_eq!(
        preview(&blank(), dir.path(), &s, None).unwrap_err().status,
        Status::Unknown
    );
    s.intent.as_mut().unwrap().site.as_mut().unwrap().scale = 0;
    assert_eq!(
        preview(&blank(), dir.path(), &s, None).unwrap_err().status,
        Status::Invalid
    );
}

#[test]
fn plan_receipts_ignore_allocation_and_iteration_order_but_not_gameplay() {
    let dir = tempdir().unwrap();
    let mut spec = Spec {
        arrange: true,
        ..Default::default()
    };
    let first = preview(&blank(), dir.path(), &spec, None).unwrap().report;
    spec.rooms.reverse();
    spec.links.reverse();
    for edge in &mut spec.links {
        std::mem::swap(&mut edge.a, &mut edge.b);
    }
    let second = preview(&blank(), dir.path(), &spec, None).unwrap().report;
    assert_eq!(first.request_digest, second.request_digest);
    assert_eq!(first.plan_digest, second.plan_digest);
    assert_ne!(first.actor_ids, second.actor_ids);
    assert_ne!(first.digest, second.digest);
    assert_eq!(
        second
            .witness
            .iter()
            .map(|s| (s.through_gate, s.collected, s.flowers))
            .collect::<Vec<_>>(),
        [
            (false, false, 0),
            (false, true, 1),
            (false, false, 1),
            (true, false, 1)
        ]
    );
    spec.links.iter_mut().for_each(|l| l.gate = false);
    spec.protected.clear();
    let open = preview(&blank(), dir.path(), &spec, None).unwrap().report;
    assert_ne!(second.request_digest, open.request_digest);
    assert_ne!(second.plan_digest, open.plan_digest);
    assert!(!open.witness.iter().any(|v| v.through_gate));
}

#[test]
fn rearranging_retains_pins_edited_floors_and_program_ids() {
    let dir = tempdir().unwrap();
    let first = preview(&blank(), dir.path(), &Spec::default(), None).unwrap();
    let mut project = publish(&first, dir.path());
    let saved = &first.record;
    let floor = &saved.ids["room/orchard/floor"];
    let edited = project.actor_mut(floor).unwrap();
    edited.name = "My courtyard".into();
    edited.components.set_visual(Visual::Rect {
        size: [SIZE; 2],
        color: "#248658".into(),
    });
    prefab::link_mut(edited)
        .unwrap()
        .overrides
        .push("Look.visual".into());
    let mut spec = saved.resolved.clone();
    spec.revision += 1;
    spec.seed = 2;
    spec.arrange = true;
    let original = serde_json::to_value(&project).unwrap();
    let next = preview(&project, dir.path(), &spec, Some(saved)).unwrap();
    let id = |role: &str| &saved.ids[role];
    for (role, old) in &saved.ids {
        if let Some(new) = next.record.ids.get(role) {
            assert_eq!(new, old, "{role}");
            let a = project.actor(old).unwrap();
            let b = next.project.actor(old).unwrap();
            if role.starts_with("room/entry/") || role.starts_with("room/bell/") {
                assert!(crate::change::same_actor(a, b), "{role}");
            }
            assert_eq!(
                serde_json::to_value(&a.graph).unwrap(),
                serde_json::to_value(&b.graph).unwrap()
            );
        } else {
            assert!(role.ends_with("-1"));
            assert!(next.report.retired.values().any(|v| v == old));
        }
    }
    assert_eq!(next.report.retired.len(), 2);
    assert_eq!(next.report.added.len(), 2);
    assert_eq!(next.report.replaced_directions.len(), 2);
    assert!(next.report.replaced_directions["orchard"].ends_with("Exits down."));
    assert!(next.report.directions["orchard"].ends_with("Exits right."));
    assert!(
        next.report
            .moved
            .iter()
            .any(|m| m.actor == "My courtyard" && m.from == [0., 320.] && m.to == [-320., 0.])
    );
    assert_eq!(
        next.report.previous_traversal.as_ref().unwrap(),
        &first.report.traversal
    );
    assert_ne!(next.report.traversal, first.report.traversal);
    let after = publish(&next, dir.path());
    assert_eq!(after.actor(floor).unwrap().name, "My courtyard");
    assert_eq!(
        after.actor(floor).unwrap().visual(),
        project.actor(floor).unwrap().visual()
    );
    let flower = after.actor(id("pickup/orchard")).unwrap();
    assert_eq!(flower.placement().position, [-320., 0., 4.]);
    let petal = after.actor(id("art/pickup/orchard/petal 1")).unwrap();
    assert_eq!(petal.placement().position, [-320., 13., 3.]);
    assert_eq!(serde_json::to_value(&project).unwrap(), original);
    let mut back = next.record.resolved.clone();
    back.revision += 1;
    back.arrange = true;
    back.seed = 1;
    let restored = preview(&after, dir.path(), &back, Some(&next.record)).unwrap();
    assert_ne!(
        restored.record.ids["room/orchard/south-1"],
        saved.ids["room/orchard/south-1"]
    );
    assert_eq!(restored.record.ids["room/orchard/floor"], *floor);
    assert_eq!(restored.report.traversal, first.report.traversal);
}

#[test]
fn revise_both_locks_in_place_on_a_copy_without_resetting_the_canvas() {
    let dir = tempdir().unwrap();
    let first = preview(&blank(), dir.path(), &Spec::district(), None).unwrap();
    let mut source = publish(&first, dir.path());
    let ids = &first.record.ids;
    let gate = source.actor_mut(&ids["gate/entry/hall"]).unwrap();
    gate.name = "Hand-painted entrance".into();
    let strand = gate.graph.strands_mut().next().unwrap();
    strand.x = 193;
    strand.y = 481;
    let wait = strand.instructions[1].id.clone();
    let original = source.clone();
    let mut request = first.record.spec.clone();
    request.revision += 1;
    request.required = 3;
    let issue = preview(&source, dir.path(), &request, Some(&first.record)).unwrap_err();
    assert_eq!(issue.status, Status::Impossible);
    assert!(issue.message.contains("mint"));

    request.required = 1;
    let easier = preview(&source, dir.path(), &request, Some(&first.record)).unwrap();
    let rule = easier.report.requirement.as_ref().unwrap();
    assert_eq!((rule.from, rule.to), (2, 1));
    assert_eq!(rule.old_goal, "Pick 2 flowers to open the gates.");
    assert_eq!(rule.new_goal, "Pick 1 flower to open the gates.");
    assert_eq!(rule.blocks.len(), 4);
    assert_eq!(rule.blocks["Hand-painted entrance"], wait);
    assert_eq!(easier.report.changed.len(), 4);
    assert_eq!(
        easier.report.previous_route.as_ref(),
        Some(&first.report.route)
    );
    assert!(first.report.route.iter().any(|id| id == "lime"));
    assert!(first.report.previous_route.is_none());
    assert_eq!(
        easier.report.route,
        ["entry", "rose", "entry", "hall", "bell"]
    );
    assert_eq!(ids, &easier.record.ids);
    assert!(easier.report.added.is_empty() && easier.report.retired.is_empty());
    assert_eq!(source, original);
    let reopened = publish(&easier, dir.path());
    assert!(verify(&reopened, dir.path(), &first.record).is_err());
    let mut undo = easier.record.spec.clone();
    undo.required = 2;
    undo.revision += 1;
    let old = preview(&reopened, dir.path(), &undo, Some(&easier.record)).unwrap();
    assert_eq!(old.project, original);

    let gate = source.actor_mut(&ids["gate/glade/hall"]).unwrap();
    gate.graph.strands_mut().next().unwrap().instructions[1].kind =
        crate::blocks::InstructionKind::WaitUntil {
            condition: crate::value::Value::number(1.),
        };
    let edit = source.clone();
    let issue = preview(&source, dir.path(), &request, Some(&first.record)).unwrap_err();
    assert_eq!(issue.status, Status::Unknown);
    assert_eq!(source, edit);
}

#[test]
fn regeneration_never_replaces_handwritten_directions() {
    let dir = tempdir().unwrap();
    let first = preview(&blank(), dir.path(), &Spec::default(), None).unwrap();
    let mut project = publish(&first, dir.path());
    project
        .globals
        .iter_mut()
        .find(|g| g.name == "Exits in orchard")
        .unwrap()
        .value = crate::value::Evaluated::Text("Explore the pond".into());
    let unchanged = project.clone();
    let mut draft = first.record.resolved.clone();
    draft.arrange = true;
    draft.seed = 2;
    draft.revision += 1;
    let issue = preview(&project, dir.path(), &draft, Some(&first.record)).unwrap_err();
    assert_eq!(issue.status, Status::Unknown);
    assert_eq!(issue.subject, "Exits in orchard");
    assert_eq!(project, unchanged);
}

#[test]
fn refuse_to_retire_authored_or_referenced_walls() {
    let dir = tempdir().unwrap();
    let first = preview(&blank(), dir.path(), &Spec::default(), None).unwrap();
    let project = publish(&first, dir.path());
    let mut spec = first.record.resolved.clone();
    spec.revision += 1;
    spec.seed = 2;
    spec.arrange = true;
    let wall = &first.record.ids["room/orchard/south-1"];
    for edit in 0..3 {
        let mut p = project.clone();
        match edit {
            0 => p.actor_mut(wall).unwrap().name = "Hand-painted wall".into(),
            1 => {
                let a = p.actor_mut(wall).unwrap();
                let mut visual = a.visual().unwrap().clone();
                visual.set_color("#34C678".into());
                a.components.set_visual(visual);
                prefab::link_mut(a)
                    .unwrap()
                    .overrides
                    .push("Look.visual".into());
            }
            _ => p.name = format!("Decor for {wall}"),
        }
        let original = serde_json::to_value(&p).unwrap();
        let issue = preview(&p, dir.path(), &spec, Some(&first.record)).unwrap_err();
        assert_eq!(issue.status, Status::Invalid, "{issue}");
        assert!(issue.message.contains("pin"), "{issue}");
        assert_eq!(serde_json::to_value(&p).unwrap(), original);
        assert_eq!(project, read_project_dir(dir.path()).unwrap());
    }
    let start = spec.rooms.iter_mut().find(|r| r.id == "entry").unwrap();
    start.pinned = false;
    let issue = preview(&project, dir.path(), &spec, Some(&first.record)).unwrap_err();
    assert_eq!(issue.subject, "entry");
}

#[test]
fn a_pinned_room_keeps_the_locked_side_of_each_opening() {
    let dir = tempdir().unwrap();
    let mut spec = Spec::default();
    spec.pickups = vec!["gallery".into()];
    spec.optional.clear();
    spec.protected.push("orchard".into());
    spec.links[0].gate = true;
    let first = preview(&blank(), dir.path(), &spec, None).unwrap();
    let project = publish(&first, dir.path());
    let original = &first.record.resolved;
    spec.arrange = true;
    spec.revision += 1;
    spec.seed = 2;
    let next = preview(&project, dir.path(), &spec, Some(&first.record)).unwrap();
    let cell = |s: &Spec, id: &str| s.rooms.iter().find(|r| r.id == id).unwrap().cell;
    assert_eq!(
        cell(&next.record.resolved, "orchard"),
        cell(original, "orchard")
    );
    let mut forged = next.record.clone();
    for r in &mut forged.resolved.rooms {
        if r.id == "gallery" {
            r.cell = cell(original, "orchard");
        } else if r.id == "orchard" {
            r.cell = cell(original, "gallery");
        }
    }
    let issue = kit::relocate::verify_ownership(&project, &first.record, &next.project, &forged)
        .unwrap_err();
    assert_eq!(issue.subject, "entry");
}

#[test]
fn a_new_wall_cannot_take_a_creator_name_or_get_a_suffix() {
    let dir = tempdir().unwrap();
    let first = preview(&blank(), dir.path(), &Spec::default(), None).unwrap();
    let mut project = publish(&first, dir.path());
    let name = "orchard east-1";
    let id = project.add_actor(Actor::new(
        name,
        Visual::Circle {
            color: "#ffffff".into(),
            radius: 4.,
        },
    ));
    project
        .actor_mut(&id)
        .unwrap()
        .components
        .placement_mut()
        .position = [80., 80., -3.];
    let mut spec = first.record.resolved.clone();
    spec.revision += 1;
    spec.arrange = true;
    spec.seed = 2;
    let original = project.clone();
    let issue = preview(&project, dir.path(), &spec, Some(&first.record)).unwrap_err();
    assert_eq!(issue.subject, name, "{issue}");
    assert!(issue.message.contains("rename"));
    assert_eq!(project, original);
}

#[test]
fn a_turning_gate_keeps_its_color_graph_and_actor_id() {
    let dir = tempdir().unwrap();
    let mut draft = Spec::default();
    draft.rooms.iter_mut().for_each(|r| r.pinned = false);
    let first = preview(&blank(), dir.path(), &draft, None).unwrap();
    let mut project = publish(&first, dir.path());
    let id = &first.record.ids["gate/bell/entry"];
    let gate = project.actor_mut(id).unwrap();
    gate.name = "Copper".into();
    gate.components.set_visual(Visual::Rect {
        size: [24., 112.],
        color: "#EA9550".into(),
    });
    let script = serde_json::to_value(&gate.graph).unwrap();
    draft.arrange = true;
    draft.revision += 1;
    let next = preview(&project, dir.path(), &draft, Some(&first.record)).unwrap();
    let movement = next
        .report
        .moved
        .iter()
        .find(|m| m.actor == "Copper")
        .unwrap();
    assert_eq!(movement.resized, Some([[24., 112.], [112., 24.]]));
    assert_eq!(movement.to, [0., 160.]);
    let reopened = publish(&next, dir.path());
    let gate = reopened.actor(id).unwrap();
    assert_eq!(gate.name, "Copper");
    assert_eq!(gate.visual().unwrap().color(), Some("#EA9550"));
    assert_eq!(serde_json::to_value(&gate.graph).unwrap(), script);
    let part = &first.record.ids["art/gate/bell/entry/shackle"];
    let shackle = reopened.actor(part).unwrap();
    assert_eq!(shackle.parent(), Some(id.as_str()));
    assert_eq!(shackle.placement().position, [0., 166., 3.]);
}

#[test]
fn identity_checks_reject_content_changes_even_with_a_traversable_route() {
    let dir = tempdir().unwrap();
    let first = preview(&blank(), dir.path(), &Spec::default(), None).unwrap();
    let mut project = publish(&first, dir.path());
    let pebble = project.add_actor(Actor::new(
        "My stone",
        Visual::Circle {
            color: "#ffffff".into(),
            radius: 4.,
        },
    ));
    let record = &first.record;
    let verify_ids = |candidate: &Project, proposed: &Record| {
        kit::relocate::verify_ownership(&project, record, candidate, proposed)
    };
    verify_ids(&project, record).unwrap();
    for id in [&pebble, &record.ids["room/entry/floor"]] {
        let mut altered = project.clone();
        altered.actor_mut(id).unwrap().name = "Replaced".into();
        assert!(verify_ids(&altered, record).is_err());
    }
    let mut missing = project.clone();
    missing.remove_actor(&pebble);
    assert!(verify_ids(&missing, record).is_err());
    let mut unrelated = project.clone();
    unrelated.name = "Changed".into();
    assert!(verify_ids(&unrelated, record).is_err());
    let mut remapped = record.clone();
    remapped.ids.insert("room/orchard/floor".into(), pebble);
    assert!(verify_ids(&project, &remapped).is_err());
    for key in ["room/entry/floor", "room/bell/corner-0"] {
        let mut hidden = project.clone();
        hidden
            .actor_mut(&record.ids[key])
            .unwrap()
            .components
            .placement_mut()
            .position[2] = 25.;
        let issue = verify(&hidden, dir.path(), record).unwrap_err();
        assert_eq!(issue.status, Status::Unknown, "{issue}");
        assert!(issue.message.contains("hide"), "{issue}");
    }
}
