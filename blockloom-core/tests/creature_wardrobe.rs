//! Real looks behind the wardrobe a project opens: real models, files and sizes, asked for
//! by 515's own questions.
use blockloom_core::{
    creature::{
        Plan,
        body::{Making, Occasion, Wardrobe, fitting},
        plan::{Quat, Vec3},
        recipe::{Family, KitRef, Role, Wears},
        starters::{Starter, Stuff},
        wardrobe,
    },
    creature_kit::{
        Function, Profile, appearance as kit,
        surface::{SheetSlot, Template},
    },
    scene::Visual,
};
use std::{path::Path, sync::Arc};

fn open(dir: &Path) -> Arc<dyn Wardrobe + Send + Sync> {
    wardrobe::open(Some(dir))
}

/// Bakes a leg of this length, and answers with the reference another project would save.
fn publish(dir: &Path, long: u16) -> (KitRef, String) {
    let mut book = Template {
        name: "Foot".into(),
        function: Function::Support,
        profile: Profile::Smooth,
        diameter: 140,
    }
    .begin()
    .unwrap();
    let slot = SheetSlot {
        name: "Leg".into(),
        function: Function::Limb,
    };
    let leg = book.add_slot(slot, [90, long, 90]).unwrap();
    let (game, rig) = book.lay_out("Mossback", None).unwrap();
    let baked = book.bake(&game, &rig).unwrap();
    baked.write(&book, dir).unwrap();
    let copied = std::fs::read(dir.join("looks.json")).unwrap();
    (serde_json::from_slice(&copied).unwrap(), leg)
}

fn leg<'a>(kit: &'a KitRef, slot: &'a str) -> Occasion<'a> {
    Occasion {
        kit,
        family: "mossback",
        version: "f8de8be6eeba640fcc92c70c3b7de778",
        who: None,
        revision: None,
        path: "leg.0l",
        number: None,
        slot,
        function: "Limb",
        role: Role::Limb,
        reflected: false,
        size: [90, 180, 90],
    }
}

#[test]
fn a_birth_on_trial_a_new_part_and_a_grown_body_are_all_dressed_alike() {
    let dir = tempfile::tempdir().unwrap();
    let (kit, slot) = publish(dir.path(), 180);
    let worn = open(dir.path());
    let trial = leg(&kit, &slot);
    let look = worn.wear(&trial).unwrap();
    let part = Occasion {
        who: Some("mossback_1"),
        revision: Some(3),
        ..trial.clone()
    };
    let grown = Occasion {
        number: Some(21),
        path: "leg.4l",
        ..part.clone()
    };
    assert_eq!(worn.wear(&part).unwrap(), look);
    assert_eq!(worn.wear(&grown).unwrap(), look);
    // Coming back to a saved game asks again, and gets the same.
    let again = open(dir.path());
    assert_eq!(again.wear(&grown).unwrap(), look);
    let right = Occasion {
        reflected: true,
        ..grown
    };
    let other = worn.wear(&right).unwrap();
    assert_ne!(other, look);
    // The answer is a picture at its own size. Nothing in it can push or be bumped into.
    for look in [look, other] {
        let Visual::Model { path, scale, .. } = look else {
            panic!("a worn look is a model")
        };
        assert!(path.starts_with("assets/creatures/"));
        assert_eq!(scale, [1.; 3]);
    }
}

#[test]
fn both_ends_of_a_gene_need_a_look_of_their_own_size() {
    let dir = tempfile::tempdir().unwrap();
    for (long, other) in [(180, 420), (420, 180)] {
        let (kit, slot) = publish(dir.path(), long);
        let worn = open(dir.path());
        for reflected in [false, true] {
            let ask = |size| Occasion {
                reflected,
                size: [90, size, 90],
                ..leg(&kit, &slot)
            };
            worn.wear(&ask(i64::from(long))).unwrap();
            let why = worn.wear(&ask(other)).unwrap_err();
            assert!(why.contains(&other.to_string()), "{why}");
        }
    }
}

#[test]
fn every_refusal_is_a_sentence_and_none_of_them_stops_the_others() {
    let dir = tempfile::tempdir().unwrap();
    let (kit, slot) = publish(dir.path(), 180);
    let worn = open(dir.path());
    let ok = leg(&kit, &slot);
    let missing = KitRef {
        digest: "0".repeat(64),
        ..kit.clone()
    };
    let escape = KitRef {
        digest: "../".repeat(30),
        ..kit.clone()
    };
    let paper = KitRef {
        profile: "Planar".into(),
        ..kit.clone()
    };
    let cases = [
        (
            Occasion {
                kit: &missing,
                ..ok.clone()
            },
            "restore",
        ),
        (
            Occasion {
                kit: &escape,
                ..ok.clone()
            },
            "restore",
        ),
        (
            Occasion {
                kit: &paper,
                ..ok.clone()
            },
            "Smooth or Cubic",
        ),
        (
            Occasion {
                slot: "part/9",
                ..ok.clone()
            },
            "no such slot",
        ),
        (
            Occasion {
                function: "Support",
                ..ok.clone()
            },
            "doesn't fit a limb",
        ),
        (
            Occasion {
                function: "leg",
                ..ok.clone()
            },
            "Unknown function",
        ),
        (
            Occasion {
                role: Role::Foot,
                ..ok.clone()
            },
            "doesn't fit a foot",
        ),
        (
            Occasion {
                size: [0; 3],
                ..ok.clone()
            },
            "Wrong size",
        ),
    ];
    for (ask, word) in cases {
        let why = worn.wear(&ask).unwrap_err();
        assert!(why.contains(word) && why.contains(": "), "{word}: {why}");
        // The panel puts the part's name in front.
        assert!(why.starts_with(char::is_uppercase), "{why}");
        assert!(!why.contains(&slot), "{why}");
        worn.wear(&ok).unwrap();
    }
}

#[test]
fn a_repaint_reaches_nobody_until_a_recipe_names_it() {
    let dir = tempfile::tempdir().unwrap();
    let (old, slot) = publish(dir.path(), 180);
    let before = open(dir.path()).wear(&leg(&old, &slot));
    let mut book = blockloom_core::creature_kit::surface::load(dir.path()).unwrap();
    book.parts.get_mut(&slot).unwrap().materials[0].base = [190, 60, 40];
    let (game, rig) = book.lay_out("Mossback", None).unwrap();
    let baked = book.bake(&game, &rig).unwrap();
    baked.write(&book, dir.path()).unwrap();
    let new: KitRef =
        serde_json::from_slice(&std::fs::read(dir.path().join("looks.json")).unwrap()).unwrap();
    assert_ne!(new, old);
    let worn = open(dir.path());
    assert_eq!(worn.wear(&leg(&old, &slot)), before);
    assert_ne!(worn.wear(&leg(&new, &slot)), before);
    assert!(
        baked
            .edition
            .lost_since(
                &kit::Edition::open(
                    dir.path(),
                    &kit::KitRef::read(&old.family, &old.profile, &old.digest).unwrap()
                )
                .unwrap()
            )
            .is_empty()
    );
}

/// A crawler with legs so long, whose legs and feet wear a look made for them.
fn dressed(dir: &Path, long: i64, made: u16) -> Family {
    let mut family = Starter::Crawler.family("mossback", "mossback", &Stuff::default());
    let (kit, leg) = publish(dir, made);
    let recipe = &mut family.recipe;
    let gene = recipe.gene("leg_length").unwrap();
    recipe.genes[gene].value = long;
    recipe.kit = Some(kit);
    for part in &mut recipe.parts {
        let (slot, function) = match part.id.as_str() {
            "leg" => (leg.clone(), "Limb"),
            "foot" => ("part/1".into(), "Support"),
            _ => continue,
        };
        part.wears = Some(Wears {
            slot,
            function: function.into(),
        });
    }
    family
}

fn body(family: &Family, wardrobe: &dyn Wardrobe) -> Vec<blockloom_core::creature::body::Limb> {
    let recipe = &family.recipe;
    let plan = Plan::grown(recipe, &recipe.genes()).unwrap();
    let all: Vec<usize> = (0..plan.parts.len()).collect();
    Making {
        recipe,
        plan: &plan,
        family: &family.id,
        name: "Moss",
        looks: &|_| None,
        wardrobe,
        version: &recipe.digest(),
        who: None,
        numbers: &[],
    }
    .whole(&all, Vec3::ZERO, Quat::IDENTITY)
}

#[test]
fn a_real_body_is_dressed_at_both_ends_of_its_gene_and_plain_between_them() {
    let dir = tempfile::tempdir().unwrap();
    for long in [180, 420] {
        let family = dressed(dir.path(), long, long as u16);
        let recipe = &family.recipe;
        let plan = Plan::grown(recipe, &recipe.genes()).unwrap();
        let limbs = body(&family, &*open(dir.path()));
        for (path, size, mirrored) in [
            ("leg.0l", [90, long, 90], false),
            ("leg.0r", [90, long, 90], true),
            ("leg.0l/foot.0", [140; 3], false),
            ("leg.0r/foot.0", [140; 3], true),
        ] {
            let at = plan.find(path).unwrap();
            assert_eq!((plan.parts[at].size, plan.reflected(at)), (size, mirrored));
            let other = plan
                .find(
                    &path
                        .replace(".0l", ".0x")
                        .replace(".0r", ".0l")
                        .replace(".0x", ".0r"),
                )
                .unwrap();
            let Visual::Model {
                path: file, scale, ..
            } = limbs[at].actor.visual().unwrap()
            else {
                panic!("{path}: {:?}", limbs[at].plain)
            };
            assert!(dir.path().join(file).is_file());
            assert_eq!(*scale, [1.0; 3]);
            assert_ne!(limbs[at].actor.visual(), limbs[other].actor.visual());
        }
    }
    // Young ones come in lengths nobody baked. They are plain, say why, and are the same
    // bodies as without a kit.
    for between in [181, 182, 220, 300] {
        let family = dressed(dir.path(), between, 180);
        let mut bare = family.clone();
        bare.recipe.kit = None;
        bare.recipe.parts.iter_mut().for_each(|p| p.wears = None);
        let (worn, bare) = (
            body(&family, &*open(dir.path())),
            body(&bare, &*open(dir.path())),
        );
        assert_eq!(worn.len(), bare.len());
        for (one, other) in worn.iter().zip(&bare) {
            assert_eq!(one.solid, other.solid);
            let physics = |limb: &blockloom_core::creature::body::Limb| {
                let all = limb.actor.components.iter().filter(|c| c.name() != "Look");
                serde_json::to_string(&all.map(|c| c.name()).collect::<Vec<_>>()).unwrap()
            };
            assert_eq!(physics(one), physics(other));
            let part = &family.recipe.parts[Plan::grown(&family.recipe, &family.recipe.genes())
                .unwrap()
                .parts[one.at]
                .part];
            // A millimetre is within what a baked mesh is rounded by.
            let fits = part.id == "foot" || (part.id == "leg" && between == 181);
            let model = matches!(one.actor.visual(), Some(Visual::Model { .. }));
            assert_eq!(model, fits, "{} at {between}: {:?}", part.id, one.plain);
            if part.id == "leg" && !fits {
                let why = one.plain.as_ref().unwrap();
                assert!(why.starts_with("Wrong size") && why.contains(&between.to_string()));
                assert_eq!(one.actor.visual(), other.actor.visual());
            }
        }
        assert!(!fitting(&family, &*open(dir.path())).is_empty());
    }
}

#[test]
fn looks_are_read_when_they_are_asked_for_and_only_when_they_changed() {
    let dir = tempfile::tempdir().unwrap();
    let (kit, slot) = publish(dir.path(), 180);
    let ask = leg(&kit, &slot);
    let model = |look| match look {
        Ok(Visual::Model { path, .. }) => dir.path().join(path),
        other => panic!("{other:?}"),
    };
    let index = (dir.path()).join(format!("assets/creatures/editions/{}.json", kit.digest));
    let look = model(open(dir.path()).wear(&ask));
    for file in [&index, &look] {
        let was = std::fs::read(file).unwrap();
        // A game that runs keeps what it has.
        let playing = open(dir.path());
        playing.wear(&ask).unwrap();
        std::fs::remove_file(file).unwrap();
        playing.wear(&ask).unwrap();
        let name = file.file_name().unwrap().to_str().unwrap();
        for _ in 0..2 {
            let why = open(dir.path()).wear(&ask).unwrap_err();
            assert!(why.contains(name) && why.contains("restore"), "{why}");
        }
        // Damaged is as good as gone, whatever its length.
        let mut bad = was.clone();
        *bad.last_mut().unwrap() ^= 1;
        std::fs::write(file, &bad).unwrap();
        assert!(open(dir.path()).wear(&ask).unwrap_err().contains(name));
        let without = open(dir.path());
        assert!(without.wear(&ask).is_err());
        std::fs::write(file, &was).unwrap();
        assert!(without.wear(&ask).is_err(), "the next Play sees it");
        assert_eq!(model(open(dir.path()).wear(&ask)), look);
    }
    // Opening reads nothing, so it is the same for a folder that isn't there.
    let nowhere = open(&dir.path().join("nowhere"));
    assert!(nowhere.wear(&ask).unwrap_err().contains("restore"));
    // The same edition in another project is that project's own.
    let other = tempfile::tempdir().unwrap();
    assert!(open(other.path()).wear(&ask).is_err());
    let why = wardrobe::open(None).wear(&ask).unwrap_err();
    assert!(why.contains("save it first"), "{why}");
}
