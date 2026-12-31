//! The kit behind the seam agreed with study 515. The kit, its files and the adapter are
//! real. `seam` is a STAND-IN with the agreed shape, so this says nothing about how 515
//! calls it. On the joint branch, replace `seam` with 515's own module.
use blockloom_core::{
    creature_kit::{
        Function, Profile, appearance as kit,
        surface::{SheetSlot, Template},
    },
    scene::Visual,
};
use seam::*;
use std::path::Path;

mod seam {
    use super::Visual;
    use serde::{Deserialize, Serialize};

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct KitRef {
        pub family: String,
        pub profile: String,
        pub digest: String,
    }

    #[allow(dead_code)]
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
    #[serde(rename_all = "snake_case")]
    pub enum Role {
        Trunk,
        Limb,
        Foot,
        Eye,
        Mouth,
        Leaf,
        Mark,
    }

    #[allow(dead_code)]
    #[derive(Debug, Clone)]
    pub struct Occasion<'a> {
        pub kit: &'a KitRef,
        pub family: &'a str,
        pub version: &'a str,
        pub who: Option<&'a str>,
        pub revision: Option<u64>,
        pub path: &'a str,
        pub number: Option<u64>,
        pub slot: &'a str,
        pub function: &'a str,
        pub role: Role,
        pub reflected: bool,
        pub size: [i64; 3],
    }

    pub trait Wardrobe {
        fn wear(&self, on: &Occasion) -> Result<Visual, String>;
    }
}

include!("../examples/creature_kit/interop/wardrobe_515.rs");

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
    let worn = Worn(kit::Closet::new(dir.path()));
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
    let again = Worn(kit::Closet::new(dir.path()));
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
        let worn = Worn(kit::Closet::new(dir.path()));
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
    let worn = Worn(kit::Closet::new(dir.path()));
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
            "part/9",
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
        worn.wear(&ok).unwrap();
    }
}

#[test]
fn a_repaint_reaches_nobody_until_a_recipe_names_it() {
    let dir = tempfile::tempdir().unwrap();
    let (old, slot) = publish(dir.path(), 180);
    let before = Worn(kit::Closet::new(dir.path())).wear(&leg(&old, &slot));
    let mut book = blockloom_core::creature_kit::surface::load(dir.path()).unwrap();
    book.parts.get_mut(&slot).unwrap().materials[0].base = [190, 60, 40];
    let (game, rig) = book.lay_out("Mossback", None).unwrap();
    let baked = book.bake(&game, &rig).unwrap();
    baked.write(&book, dir.path()).unwrap();
    let new: KitRef =
        serde_json::from_slice(&std::fs::read(dir.path().join("looks.json")).unwrap()).unwrap();
    assert_ne!(new, old);
    let worn = Worn(kit::Closet::new(dir.path()));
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
