//! What a body gets when it asks by slot, side and size.
use super::*;
use crate::{
    creature_kit::appearance::{Closet, Edition, Fit, KitRef, Mount, Occurrence},
    vfs,
};

fn bake(book: &Book) -> Baked {
    let (game, rig) = book.lay_out("Bench", None).unwrap();
    book.bake(&game, &rig).unwrap()
}

fn sheet() -> (Book, String, String) {
    let mut book = Template {
        name: "Shell".into(),
        function: Function::Body,
        profile: Profile::Smooth,
        diameter: 300,
    }
    .begin()
    .unwrap();
    let mut add = |name: &str, function, mm| {
        let name = name.into();
        book.add_slot(SheetSlot { name, function }, mm).unwrap()
    };
    let leg = add("Leg", Function::Limb, [90, 180, 90]);
    let foot = add("Foot", Function::Support, [140; 3]);
    // Nothing about this leg is the same on both sides.
    let face = book.parts.get_mut(&leg).unwrap();
    face.stencil = Some(Stencil {
        ink: [255, 243, 211],
        locked: true,
        points: vec![[0.5, -3.], [3., 0.], [0.5, 4.]],
    });
    for ring in face.layers[0].rings.iter_mut().filter(|r| r[0] > 1.) {
        ring[2] += 1.;
    }
    face.resize([90, 180, 90]).unwrap();
    (book, leg, foot)
}

fn ask<'a>(slot: &'a str, size: i64) -> Fit<'a> {
    Fit {
        slot,
        function: Function::Limb,
        role: "limb",
        reflected: false,
        size_mm: [90, size, 90],
    }
}

fn model(visual: Visual) -> (String, [f32; 3]) {
    let Visual::Model { path, scale, .. } = visual else {
        panic!("a worn look is a model")
    };
    (path, scale)
}

#[test]
fn a_part_on_trial_gets_what_its_owner_gets_and_a_live_answer_still_needs_one() {
    let (book, leg, _) = sheet();
    let edition = bake(&book).edition;
    let trial = edition.fit(&ask(&leg, 180)).unwrap();
    let mount = Mount {
        kit: edition.key().clone(),
        part: crate::creature_kit::refs::PartRef {
            family: book.family.clone(),
            path: leg.clone(),
            function: Function::Limb,
        },
        family: "mossback".into(),
        recipe: "one".into(),
        spec: "leg".into(),
        role: "limb".into(),
        path: None,
    };
    let live = Occurrence {
        family: "mossback".into(),
        recipe: "one".into(),
        spec: "leg".into(),
        role: "limb".into(),
        individual: "mossback_1".into(),
        revision: 1,
        path: "leg.0l".into(),
        number: 6,
        size_mm: [90, 180, 90],
        reflected: false,
    };
    let ready = |live: &Occurrence| edition.prepare(&mount, live);
    assert_eq!(ready(&live).unwrap().take(&mount, &live).unwrap(), trial);
    // Neither half of a missing owner can slip through the live door.
    for change in [
        |o: &mut Occurrence| o.individual.clear(),
        |o: &mut Occurrence| o.number = 0,
        |o: &mut Occurrence| o.recipe.clear(),
        |o: &mut Occurrence| o.recipe = "two".into(),
    ] {
        let mut other = live.clone();
        change(&mut other);
        assert!(ready(&other).is_err());
    }
    // The leg fell, and another one with the same size grew at the same place.
    for change in [
        |o: &mut Occurrence| o.number = 21,
        |o: &mut Occurrence| o.revision = 4,
        |o: &mut Occurrence| o.individual = "mossback_2".into(),
        |o: &mut Occurrence| o.reflected = true,
        |o: &mut Occurrence| o.size_mm = [90, 181, 90],
    ] {
        let mut now = live.clone();
        change(&mut now);
        assert!(ready(&live).unwrap().take(&mount, &now).is_err());
        assert!(ready(&now).unwrap().take(&mount, &now).is_ok());
    }
}

#[test]
fn a_right_side_is_the_exact_mirror_image_of_a_part_that_has_two_different_sides() {
    let (book, leg, _) = sheet();
    let baked = bake(&book);
    let left = model(baked.edition.fit(&ask(&leg, 180)).unwrap());
    let right = Fit {
        reflected: true,
        ..ask(&leg, 180)
    };
    let right = model(baked.edition.fit(&right).unwrap());
    assert_ne!(left.0, right.0);
    assert_eq!((left.1, right.1), ([1.; 3], [1.; 3]));
    let read = |path: &str| load_mesh(path, &baked.assets[path], &|_| None).unwrap();
    let (a, b) = (read(&left.0), read(&right.0));
    let round = |p: [f32; 3]| p.map(|n| (n * 1e5).round() as i32);
    let points = |mesh: &[[f32; 3]], flip: f32| -> BTreeSet<_> {
        mesh.iter()
            .map(|p| round([p[0] * flip, p[1], p[2]]))
            .collect()
    };
    assert_eq!(points(&a.positions, -1.), points(&b.positions, 1.));
    assert_ne!(points(&a.positions, 1.), points(&b.positions, 1.));
    // Both skins face out, or one side would be drawn hollow.
    for mesh in [&a, &b] {
        let at = |i: u32| Vec3::from(mesh.positions[i as usize]);
        let volume: f32 = (mesh.indices.as_chunks::<3>().0.iter())
            .map(|t| at(t[0]).cross(at(t[1])).dot(at(t[2])) / 6.)
            .sum();
        assert!(volume > 0.0004, "{volume}");
    }
    let mut plain = book.clone();
    plain.parts.get_mut(&leg).unwrap().right = false;
    let edition = bake(&plain).edition;
    let why = Fit {
        reflected: true,
        ..ask(&leg, 180)
    };
    assert!(
        edition
            .fit(&why)
            .unwrap_err()
            .contains("right side was made")
    );
    assert!(edition.fit(&ask(&leg, 180)).is_ok());
}

#[test]
fn nothing_stretches_until_its_author_says_how_far() {
    let (mut book, leg, foot) = sheet();
    let strict = bake(&book).edition;
    let size = |edition: &Edition, n: i64, reflected| {
        let fit = Fit {
            reflected,
            ..ask(&leg, n)
        };
        edition.fit(&fit).map(model)
    };
    for n in [179, 180, 181] {
        assert_eq!(size(&strict, n, false).unwrap().1, [1.; 3]);
    }
    for n in [-180, 0, 178, 182, 420, i64::MIN, i64::MAX] {
        assert!(size(&strict, n, false).unwrap_err().contains("Wrong size"));
    }
    let limits = Stretch {
        low: [100, 80, 100],
        high: [100, 150, 100],
    };
    book.parts.get_mut(&leg).unwrap().stretch = Some(limits);
    let loose = bake(&book).edition;
    assert_ne!(strict.key(), loose.key());
    // The same file, drawn longer. Both sides share the limits.
    for (n, scale) in [(144, 0.8), (180, 1.), (270, 1.5)] {
        for side in [false, true] {
            let (path, by) = size(&loose, n, side).unwrap();
            assert_eq!(path, size(&strict, 180, side).unwrap().0);
            assert_eq!(by, [1., scale, 1.]);
        }
    }
    assert!(size(&loose, 143, false).is_err() && size(&loose, 271, true).is_err());
    let mut wide = ask(&leg, 180);
    wide.size_mm[0] = 95;
    assert!(loose.fit(&wide).is_err());
    let foot = Fit {
        slot: &foot,
        function: Function::Support,
        role: "foot",
        reflected: false,
        size_mm: [150; 3],
    };
    assert!(loose.fit(&foot).is_err());
    book.parts.get_mut(&leg).unwrap().stretch = Some(Stretch {
        high: [100, 300, 100],
        ..limits
    });
    let why = book.lay_out("Bench", None).err().unwrap();
    assert!(why.contains("stretch limits"), "{why}");
}

#[test]
fn every_slot_of_a_sheet_is_in_one_look_and_keeps_its_key_and_function() {
    let (book, leg, foot) = sheet();
    let first = bake(&book);
    let words = [
        ("part/1", Function::Body, "trunk", [300; 3]),
        (&leg, Function::Limb, "limb", [90, 180, 90]),
        (&foot, Function::Support, "foot", [140; 3]),
    ];
    for (slot, function, role, size_mm) in words {
        let fit = Fit {
            slot,
            function,
            role,
            reflected: false,
            size_mm,
        };
        first.edition.fit(&fit).unwrap();
        let wrong = Fit { role: "eye", ..fit };
        assert!(first.edition.fit(&wrong).unwrap_err().contains("Eye"));
        let other = Fit {
            function: Function::Eye,
            role: "eye",
            ..fit
        };
        assert!(first.edition.fit(&other).is_err());
    }
    // Two copies of a project add a different part each. Neither can be taken for the other.
    let (mut one, mut two) = (book.clone(), book.clone());
    let slot = |name: &str, function| SheetSlot {
        name: name.into(),
        function,
    };
    let eye = one.add_slot(slot("Eye", Function::Eye), [40; 3]).unwrap();
    let tail = two.add_slot(slot("Tail", Function::Limb), [40; 3]).unwrap();
    assert_ne!(eye, tail);
    assert!(eye.starts_with("part/4-") && tail.starts_with("part/4-"));
    one.remove_slot(&eye).unwrap();
    assert_ne!(
        one.add_slot(slot("Eye", Function::Eye), [40; 3]).unwrap(),
        eye
    );

    // The order of the slots on the bench and their names are not part of a look.
    let mut named = book.clone();
    named.sheet.as_mut().unwrap().get_mut(&leg).unwrap().name = "Shin".into();
    assert_eq!(bake(&named).edition.key(), first.edition.key());

    let dir = tempfile::tempdir().unwrap();
    first.write(&book, dir.path()).unwrap();
    let mut swapped = book.clone();
    swapped
        .sheet
        .as_mut()
        .unwrap()
        .get_mut(&leg)
        .unwrap()
        .function = Function::Wing;
    let (_, rig) = book.lay_out("Bench", None).unwrap();
    assert!(swapped.validate(&rig).unwrap_err().contains("function"));
    // Not even by way of a project that forgot the slot.
    let (_, forged) = swapped.lay_out("Bench", None).unwrap();
    let why = crate::creature_kit::history::check_slots(dir.path(), &forged);
    assert!(why.unwrap_err().contains("was a Limb"));
    crate::creature_kit::history::check_slots(dir.path(), &rig).unwrap();

    let mut less = book.clone();
    less.remove_slot(&foot).unwrap();
    less.parts.get_mut(&leg).unwrap().right = false;
    let lost = bake(&less).edition.lost_since(&first.edition);
    assert_eq!(lost.len(), 2, "{lost:?}");
    assert!(
        lost.iter()
            .any(|l| l.contains(&foot) && l.contains("removed"))
    );
    assert!(
        lost.iter()
            .any(|l| l.contains(&leg) && l.contains("right side"))
    );
    assert!(first.edition.lost_since(&first.edition).is_empty());
}

#[test]
fn adding_a_part_leaves_the_rest_of_a_saved_project_alone() {
    let (mut book, leg, foot) = sheet();
    let (mut game, rig) = book.lay_out("Bench", None).unwrap();
    let moved = rig.roles[&leg].actor.clone();
    let mut place = game.actor(&moved).unwrap().placement();
    place.position = [-3., 2., 1.];
    game.actor_mut(&moved)
        .unwrap()
        .components
        .set_placement(place);
    let color = "#ffffff".into();
    let rock = Actor::new("Rock", Visual::Sphere { color, radius: 1. });
    let rock = game.add_actor(rock);
    game.world.camera.position = [9., 9., 9.];
    let before = book.clone();
    let slot = SheetSlot {
        name: "Claw".into(),
        function: Function::Contact,
    };
    let claw = book.add_slot(slot, [60, 40, 50]).unwrap();
    book.remove_slot(&foot).unwrap();
    let saved = Some((game.clone(), rig.clone(), &before));
    let (after, next) = book.lay_out("Bench", saved).unwrap();
    assert_eq!(
        after.actor(&moved).unwrap().placement().position,
        [-3., 2., 1.]
    );
    assert_eq!(after.world.camera.position, [9.; 3]);
    assert!(after.actor(&rock).is_some());
    assert!(after.actor(&rig.roles[&foot].actor).is_none());
    assert_eq!(next.roles.len(), 3);
    let baked = book.bake(&after, &next).unwrap();
    assert_eq!(baked.edition.size_mm(&claw), Some([60, 40, 50]));
}

#[test]
fn a_part_takes_the_exact_size_it_is_given_around_its_own_middle() {
    let (mut book, leg, _) = sheet();
    for size in [[90, 420, 90], [90, 180, 90], [240, 100, 130]] {
        let face = book.parts.get_mut(&leg).unwrap();
        let mark = face.stencil.clone();
        face.resize(size).unwrap();
        assert_eq!(face.size_mm().unwrap(), size.map(i32::from));
        assert_eq!(face.stencil, mark);
        assert_eq!(bake(&book).edition.size_mm(&leg), Some(size.map(i32::from)));
    }
    // The locked marking no longer fits on a part this small, so nothing changes.
    let face = book.parts.get_mut(&leg).unwrap();
    let before = face.clone();
    assert!(
        face.resize([40, 40, 40])
            .unwrap_err()
            .contains("leaves its host")
    );
    assert!(face.resize([90, 9000, 90]).is_err());
    assert_eq!(*face, before);
    face.layers[0].bend = Some(Bend {
        left: false,
        limit: 60,
        offset: 40,
        locked: true,
    });
    face.span = 120;
    face.resize([260, 200, 130]).unwrap();
    assert_eq!(face.size_mm().unwrap(), [260, 200, 130]);
    assert_eq!(face.layers[0].bend.unwrap().offset, 40);
}

#[test]
fn a_look_from_before_right_sides_and_limits_still_opens_and_stays_in_its_format() {
    let shoe =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/creature_kit/interop/marsh-shoe");
    let old = Edition::current(&shoe).unwrap();
    let mut book = load(&shoe).unwrap();
    assert!(book.sheet.is_none());
    let fit = Fit {
        slot: "part/1",
        function: Function::Support,
        role: "foot",
        reflected: false,
        size_mm: [140; 3],
    };
    old.fit(&fit).unwrap();
    // A book without the new fields writes none of them, so its look keeps the first format.
    let written = serde_json::to_string(&book).unwrap();
    assert!(
        ["right", "stretch", "sheet"]
            .iter()
            .all(|w| !written.contains(&format!("\"{w}\"")))
    );
    let again = |book: &Book| {
        let (game, rig) = book.standalone("Shoe", Function::Support).unwrap();
        book.bake(&game, &rig).unwrap()
    };
    let plain = again(&book);
    assert_eq!(plain.edition.format(), 1);
    assert_eq!(plain.edition.size_mm("part/1"), Some([140; 3]));
    book.parts.get_mut("part/1").unwrap().right = true;
    assert_eq!(again(&book).edition.format(), 2);
}

#[test]
fn a_repaint_or_a_lost_file_changes_only_who_wears_that_look() {
    let (book, leg, foot) = sheet();
    let old = bake(&book);
    let dir = tempfile::tempdir().unwrap();
    old.write(&book, dir.path()).unwrap();
    let mut painted = book.clone();
    painted.parts.get_mut(&leg).unwrap().materials[0].base = [200, 40, 30];
    let new = bake(&painted);
    new.write(&painted, dir.path()).unwrap();
    let (was, now) = (old.edition.key(), new.edition.key());
    assert_ne!(was, now);
    assert_eq!(Edition::current(dir.path()).unwrap().key(), now);

    let closet = Closet::new(dir.path());
    // Another check of files that didn't change hashes nothing again.
    let [a, b] = [&closet, &Closet::new(dir.path())].map(|c| c.edition(was).unwrap());
    assert!(std::sync::Arc::ptr_eq(&a, &b));
    let worn = |c: &Closet, key: &KitRef| c.fit(key, &ask(&leg, 180)).map(model);
    let (a, b) = (worn(&closet, was).unwrap(), worn(&closet, now).unwrap());
    assert_ne!(a.0, b.0);
    assert_eq!(a, model(old.edition.fit(&ask(&leg, 180)).unwrap()));
    let foot = Fit {
        slot: &foot,
        function: Function::Support,
        role: "foot",
        reflected: true,
        size_mm: [140; 3],
    };
    assert_eq!(closet.fit(was, &foot), closet.fit(now, &foot));

    // A running game keeps the look it already checked. The next one says what is gone.
    std::fs::remove_file(dir.path().join(&a.0)).unwrap();
    assert_eq!(worn(&closet, was).unwrap(), a);
    let next = Closet::new(dir.path());
    let why = worn(&next, was).unwrap_err();
    assert!(why.contains(&a.0) && why.contains("restore"), "{why}");
    assert_eq!(worn(&next, now).unwrap(), b);
    // Asking again reads nothing again, and a restored file counts from the next start.
    old.write(&book, dir.path()).unwrap();
    assert!(worn(&next, was).is_err());
    assert_eq!(worn(&Closet::new(dir.path()), was).unwrap(), a);

    let index = format!("assets/creatures/editions/{}.json", was.digest);
    std::fs::remove_file(dir.path().join(&index)).unwrap();
    let last = Closet::new(dir.path());
    assert!(worn(&last, was).unwrap_err().contains(&index));
    assert_eq!(worn(&last, now).unwrap(), b);
    let mut other = now.clone();
    other.family = "someone".into();
    assert!(worn(&last, &other).is_err());
}

#[test]
fn a_look_opens_from_a_game_that_has_no_folder() {
    let (book, leg, _) = sheet();
    let baked = bake(&book);
    let made = tempfile::tempdir().unwrap();
    baked.write(&book, made.path()).unwrap();
    let game = made.path().join("not on this disk");
    let key = baked.edition.key();
    assert!(Edition::open(&game, key).is_err());
    let index = format!("assets/creatures/editions/{}.json", key.digest);
    let bytes = std::fs::read(made.path().join(&index)).unwrap();
    // A game ships its assets. The project's own notes stay at home.
    vfs::hold(
        &game,
        baked.assets.clone().into_iter().chain([(index, bytes)]),
    );
    let closet = Closet::new(&game);
    assert_eq!(
        closet.fit(key, &ask(&leg, 180)),
        baked.edition.fit(&ask(&leg, 180))
    );
    assert!(Edition::current(&game).is_err());
    vfs::release(&game, |_| false);
    assert!(Edition::open(&game, key).is_err());
}
