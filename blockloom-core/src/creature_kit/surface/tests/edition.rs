use super::*;
use crate::creature_kit::{
    appearance::{Edition, Mount, Occurrence},
    refs::{Trait, Unit},
};

#[test]
fn an_edition_survives_new_actor_ids_and_coexists_with_new_brush_results() {
    let (book, rig, project) = example(Profile::Smooth);
    let first = book.bake(&project, &rig).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let slot = rig.reference("limb").unwrap();
    let pitch = slot.field(Trait::TextureScale);
    let next = pitch.propose_surface(&rig, &book, 34).unwrap();
    assert_eq!(
        pitch.surface_range(&rig, &next).unwrap().unit,
        Unit::Millimetre
    );
    assert_eq!(next.parts["limb"].stencil, book.parts["limb"].stencil);
    assert!(pitch.propose_surface(&rig, &book, 200).is_err());
    assert!(first.write(&next, dir.path()).is_err());
    first.write(&book, dir.path()).unwrap();
    let pin = first.edition.key().clone();
    let old = first.edition.visual(&slot).unwrap();
    let (_, other, scene) = example(Profile::Smooth);
    assert_ne!(rig.roles["limb"].actor, other.roles["limb"].actor);
    assert_eq!(book.bake(&scene, &other).unwrap().edition.key(), &pin);
    let newer = next.bake(&project, &rig).unwrap();
    newer.write(&next, dir.path()).unwrap();
    assert_ne!(newer.edition.key(), &pin);
    let current = Edition::current(dir.path()).unwrap();
    assert_eq!(current.key(), newer.edition.key());
    assert_ne!(current.visual(&slot).unwrap(), old);
    verify(dir.path(), &newer.project, &rig, &next).unwrap();
    assert!(verify(dir.path(), &newer.project, &rig, &book).is_err());
    std::fs::remove_file(dir.path().join("surfaces.json")).unwrap();
    let retained = Edition::open(dir.path(), &pin).unwrap();
    assert_eq!(retained.visual(&slot).unwrap(), old);
    let Visual::Model { path, .. } = old else {
        panic!()
    };
    std::fs::write(dir.path().join(path), b"bad bytes").unwrap();
    assert!(Edition::open(dir.path(), &pin).is_err());
    assert!(Edition::current(dir.path()).is_ok());
    let mut wrong = pin;
    wrong.digest = "../".repeat(32);
    assert!(Edition::open(dir.path(), &wrong).is_err());
}

#[test]
fn a_late_result_cannot_dress_another_body_or_a_replacement_at_the_same_path() {
    let (book, rig, project) = example(Profile::Smooth);
    let edition = book.bake(&project, &rig).unwrap().edition;
    let part = rig.reference("limb").unwrap();
    let mut mount = Mount {
        kit: edition.key().clone(),
        part: part.clone(),
        family: "meadow".into(),
        recipe: "version-one".into(),
        spec: "base".into(),
        role: "trunk".into(),
        path: None,
    };
    let mut live = Occurrence {
        family: mount.family.clone(),
        recipe: mount.recipe.clone(),
        spec: mount.spec.clone(),
        role: mount.role.clone(),
        individual: "ivy_1".into(),
        revision: 5,
        path: String::new(),
        number: 1,
        size_mm: [400, 200, 160],
        reflected: false,
    };
    let look = edition.visual(&part).unwrap();
    let old = edition.prepare(&mount, &live).unwrap();
    let ready = edition.prepare(&mount, &live).unwrap();
    assert_eq!(&ready.take(&mount, &live).unwrap(), look);
    live.number = 4;
    assert!(old.take(&mount, &live).is_err());
    let replaced = edition.prepare(&mount, &live).unwrap();
    live.revision += 1;
    assert!(replaced.take(&mount, &live).is_err());
    let other = edition.prepare(&mount, &live).unwrap();
    live.individual = "ivy_2".into();
    assert!(other.take(&mount, &live).is_err());
    live.path = "tail.1/foot.0".into();
    let repeated = edition.prepare(&mount, &live).unwrap();
    assert_eq!(&repeated.take(&mount, &live).unwrap(), look);
    mount.path = Some("".into());
    assert!(edition.prepare(&mount, &live).is_err());
    mount.path = Some(live.path.clone());
    let stale = edition.prepare(&mount, &live).unwrap();
    mount.kit.digest = "00".repeat(32);
    assert!(stale.take(&mount, &live).is_err());
    assert!(edition.prepare(&mount, &live).is_err());
    mount.kit = edition.key().clone();
    live.size_mm[0] = 510;
    assert!(
        edition
            .prepare(&mount, &live)
            .err()
            .unwrap()
            .contains("size")
    );
    live.size_mm[0] = i64::MAX;
    assert!(edition.prepare(&mount, &live).is_err());
}

#[test]
fn only_approved_numeric_dimensions_are_writable() {
    let (mut book, rig, _) = example(Profile::Smooth);
    let part = rig.reference("limb").unwrap();
    let width = part.field(Trait::SpanPercent);
    let next = width.propose_surface(&rig, &book, 112).unwrap();
    assert_eq!(next.parts["limb"].span, 112);
    assert_eq!(next.parts["limb"].stencil, book.parts["limb"].stencil);
    book.parts.get_mut("limb").unwrap().protect_size = true;
    assert!(width.propose_surface(&rig, &book, 112).is_err());
    assert!(
        part.field(Trait::Stencil)
            .surface_range(&rig, &book)
            .is_err()
    );
}
