//! 530 owns slot references and realization. The caller supplies part availability.
use blockloom_core::{
    creature_kit::{
        family::{self, Action, Family, Pattern, Role, Socket},
        refs::{PartRef, Trait, TraitRef},
    },
    project,
};
use std::{path::Path, process::Command};

fn control() -> Family {
    let mut f = Family::blank();
    f.name = "Socket check".into();
    let base = f.add(None, Role::Anchor, Socket::Top).unwrap();
    let stem = f.add(Some(base), Role::Plate, Socket::Top).unwrap();
    f.add(Some(stem), Role::Eye, Socket::Front).unwrap();
    f.add(Some(stem), Role::Grip, Socket::Top).unwrap();
    f.parts[3].pattern = Pattern::Twin;
    f.parts[3].lock_mark = true;
    f.action = Action::Lift;
    f
}

#[test]
fn references_survive_rename_new_bake_and_seed_but_not_replacement_or_ambiguity() {
    let mut f = control();
    let (_, rig) = family::build(&f).unwrap();
    let part = rig.reference("part/4").unwrap();
    let field = part.field(Trait::Pattern);
    let bytes = serde_json::to_vec(&field).unwrap();
    f.parts[3].name = "Renamed".into();
    let next = f.propose(25, &[4].into()).unwrap();
    assert_eq!(next.part(4).unwrap().pattern, Pattern::Twin);
    let restored: TraitRef = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(field, restored);
    assert_eq!(restored.part.part(&next).unwrap().id, 4);
    let (_, mut second) = family::build(&f).unwrap();
    let current = part.resolve(&second).unwrap();
    assert_ne!(part.resolve(&rig).unwrap().actor, current.actor);
    assert_eq!(current.markings.len(), 3);
    second.roles.get_mut("part/4/first").unwrap().actor = current.actor;
    assert!(part.resolve(&second).is_err());
    assert!(part.part(&control()).is_err());
    f.remove(4).unwrap();
    f.add(Some(2), Role::Grip, Socket::Top).unwrap();
    assert!(part.part(&f).is_err());
    assert!(part.resolve(&family::build(&f).unwrap().1).is_err());
}

fn exercise(dir: &Path, expected: bool) {
    let output =
        Command::new(std::env::var_os("BLOCKLOOM_KIT_PLAYER").expect("Supply a branch player"))
            .env("BLOCKLOOM_DATA_DIR", dir.join("private"))
            .arg("--test")
            .arg(dir)
            .args(["--ticks", "600"])
            .output()
            .unwrap();
    let rows: Vec<serde_json::Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .filter(|s| s.starts_with('{'))
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(rows.len(), 2, "{}", String::from_utf8_lossy(&output.stderr));
    for row in rows {
        assert_eq!(row["passed"], expected, "{row}");
        assert!(row["ticks"].as_u64().is_some_and(|n| n > 0));
        if !expected {
            assert!(row["ticks"].as_u64().unwrap() >= 599, "{row}");
        }
    }
    assert_eq!(output.status.success(), expected);
}

#[test]
#[ignore = "set BLOCKLOOM_KIT_PLAYER to a built player and run with --ignored"]
fn saved_unfitted_contact_cannot_grasp_and_refitted_contact_keeps_its_marks_after_reload() {
    blockloom_core::init();
    let f = control();
    let (game, rig) = family::build(&f).unwrap();
    let original = rig.reference("part/4").unwrap();
    let key = serde_json::to_vec(&original).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let occupied = original.resolve(&rig).unwrap();
    let unfitted = original.fit_contact(&f, &rig, &game, false).unwrap();
    let saved = project::create_project(&unfitted, dir.path()).unwrap();
    let off = project::read_project_dir(&saved).unwrap();
    for id in std::iter::once(&occupied.actor).chain(&occupied.markings) {
        let a = off.actor(id).unwrap();
        assert!(!a.visible());
        assert!(!a.components.colliders().any(|c| c.enabled));
    }
    exercise(&saved, false);
    let restored: PartRef = serde_json::from_slice(&key).unwrap();
    let fitted = restored.fit_contact(&f, &rig, &off, true).unwrap();
    let saved = project::create_project(&fitted, dir.path()).unwrap();
    let on = project::read_project_dir(&saved).unwrap();
    family::review_project(&f, &on, &rig).unwrap();
    assert_eq!(game.actors.len(), on.actors.len());
    for id in std::iter::once(&occupied.actor).chain(&occupied.markings) {
        let a = on.actor(id).unwrap();
        assert!(a.visible());
        assert!(a.components.colliders().all(|c| c.enabled));
        assert_eq!(a.visual(), game.actor(id).unwrap().visual());
    }
    exercise(&saved, true);
}

fn painted(player: bool) {
    use blockloom_core::creature_kit::surface::{self, Book, Grain, Stencil, Surface};
    blockloom_core::init();
    let f = control();
    let (game, rig) = family::build(&f).unwrap();
    let slot = rig.reference("part/4").unwrap();
    let host = slot.resolve(&rig).unwrap();
    let reference = slot.field(Trait::Stencil);
    let mut book = Book::blank(&rig);
    let size = f
        .qualify()
        .unwrap()
        .pieces
        .into_iter()
        .find(|p| p.path == slot.path)
        .unwrap()
        .size;
    let mut face = Surface::panel(size.to_array(), [71, 99, 149]);
    face.materials[0].grain = Grain::Fold;
    face.stencil = Some(Stencil {
        points: vec![[-9., -4.], [9., 3.], [-5., 4.]],
        ink: [252, 210, 124],
        locked: true,
    });
    book.parts.insert(slot.path.clone(), face);
    let baked = book.bake(&game, &rig).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let base = project::create_project(&baked.project, dir.path()).unwrap();
    baked.write(&book, &base).unwrap();
    let off = slot
        .fit_painted_contact(&f, &rig, &baked.project, &base, false)
        .unwrap();
    let saved = project::create_project(&off, dir.path()).unwrap();
    baked.write(&book, &saved).unwrap();
    let keys = serde_json::to_vec(&(&f, &rig, &reference)).unwrap();
    let off = project::read_project_dir(&saved).unwrap();
    for id in std::iter::once(&host.actor).chain(&host.markings) {
        let a = off.actor(id).unwrap();
        assert!(!a.visible() && !a.components.colliders().any(|c| c.enabled));
    }
    if player {
        exercise(&saved, false);
    }
    let (f, rig, address): (Family, _, TraitRef) = serde_json::from_slice(&keys).unwrap();
    let saved_book = surface::load(&saved).unwrap();
    assert_eq!(address, reference);
    let (path, s) = address.part.surface(&rig, &saved_book).unwrap();
    assert_eq!(path, slot.path);
    assert_eq!(s.stencil, book.parts[&slot.path].stencil);
    let fitted = address
        .part
        .fit_painted_contact(&f, &rig, &off, &saved, true)
        .unwrap();
    let final_dir = project::create_project(&fitted, dir.path()).unwrap();
    blockloom_core::creature_kit::history::copy_assets(&saved, &final_dir).unwrap();
    let on = project::read_project_dir(&final_dir).unwrap();
    surface::verify(&final_dir, &on, &rig, &saved_book).unwrap();
    saved_book.review_family(&f, &on, &rig).unwrap();
    assert_eq!(host, slot.resolve(&rig).unwrap());
    for id in std::iter::once(&host.actor).chain(&host.markings) {
        let a = on.actor(id).unwrap();
        assert!(a.visible() && a.components.colliders().all(|c| c.enabled));
        assert_eq!(a.visual(), baked.project.actor(id).unwrap().visual());
    }
    if player {
        exercise(&final_dir, true);
    }
    let path = saved.join(baked.assets.keys().next().unwrap());
    std::fs::write(path, b"edited").unwrap();
    assert!(
        slot.fit_painted_contact(&f, &rig, &off, &saved, true)
            .is_err()
    );
}

#[test]
fn fitted_surface_keeps_the_locked_stencil_and_bound_collision() {
    painted(false);
}

#[test]
#[ignore = "set BLOCKLOOM_KIT_PLAYER to a built player and run with --ignored"]
fn reopened_overlay_cannot_grasp_without_its_host_and_works_after_refit() {
    painted(true);
}

#[test]
fn joint_traits_are_bounded_and_locks_cover_caller_supplied_values() {
    let mut f = control();
    let (_, rig) = family::build(&f).unwrap();
    let width = rig.reference("part/3").unwrap().field(Trait::Width);
    f.parts[2].lock_size = false;
    let wider = width.propose_dimension(&f, 48).unwrap();
    assert_eq!(wider.parts[2].width, 48);
    assert_eq!(wider.parts[2].height, 48);
    assert!(width.propose_dimension(&f, -1).is_err());
    f.parts[2].lock_size = true;
    assert!(width.propose_dimension(&f, 48).is_err());
    assert!(
        rig.reference("part/4")
            .unwrap()
            .field(Trait::Travel)
            .dimension(&f)
            .is_err()
    );
}
