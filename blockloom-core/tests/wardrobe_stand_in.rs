//! STAND-IN. A toy wardrobe behind the real questions a body asks. It says
//! that the questions fit a kit of looks, not that any kit can be worn yet.
use blockloom_core::creature::Plan;
use blockloom_core::creature::body::{Making, Occasion, Wardrobe, fitting};
use blockloom_core::creature::plan::{Quat, Vec3};
use blockloom_core::creature::recipe::{Family, Gene, KitRef, Role, Wears};
use blockloom_core::creature::starters::{Starter, Stuff};
use blockloom_core::physics::spec::ColliderShape;
use blockloom_core::scene::Visual;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

/// What was asked, without who asked: path, slot, function, role, side, size.
type Asked = (String, String, String, Role, bool, [i64; 3]);

/// The same, and who asked: somebody, their body's revision, the part's number.
type Question = (Asked, Option<String>, Option<u64>, Option<u64>);

/// Files by slot, side and size, of one edition.
struct Toy {
    kit: KitRef,
    rack: BTreeMap<(String, bool, [i64; 3]), String>,
    asked: RefCell<Vec<Question>>,
}

impl Wardrobe for Toy {
    fn wear(&self, on: &Occasion) -> Result<Visual, String> {
        self.asked.borrow_mut().push((
            (
                on.path.into(),
                on.slot.into(),
                on.function.into(),
                on.role,
                on.reflected,
                on.size,
            ),
            on.who.map(String::from),
            on.revision,
            on.number,
        ));
        if *on.kit != self.kit {
            return Err("No such edition: restore its files".into());
        }
        let file = self.rack.get(&(on.slot.into(), on.reflected, on.size));
        let path = file.ok_or(format!("{} has no look of {:?} mm", on.slot, on.size))?;
        Ok(Visual::Model {
            path: path.clone(),
            tint: "#ffffff".into(),
            scale: [1.0; 3],
            animation: String::new(),
        })
    }
}

fn kit(digits: &str) -> KitRef {
    KitRef {
        family: "e384d370462749348699c2c78baeaec3".into(),
        profile: "Smooth".into(),
        digest: digits.repeat(32),
    }
}

/// A crawler with legs so long that wears a slot named after each part.
fn crawler(long: i64) -> Family {
    let mut family = Starter::Crawler.family("mossback", "mossback", &Stuff::default());
    let recipe = &mut family.recipe;
    let gene = recipe.gene("leg_length").unwrap();
    recipe.genes[gene].value = long;
    recipe.kit = Some(kit("83"));
    for part in &mut recipe.parts {
        part.wears = Some(Wears {
            slot: part.id.clone(),
            function: "Limb".into(),
        });
    }
    family
}

fn toy(sizes: &[i64]) -> Toy {
    let mut rack = BTreeMap::new();
    for long in sizes {
        for side in [false, true] {
            rack.insert(
                ("leg".into(), side, [90, *long, 90]),
                format!("{long}-{side}.glb"),
            );
        }
    }
    // Only the plain side of a foot was made.
    rack.insert(("foot".into(), false, [140; 3]), "sole.glb".into());
    Toy {
        kit: kit("83"),
        rack,
        asked: RefCell::default(),
    }
}

type Owner<'a> = Option<(&'a str, u64)>;

/// What every part looks like and is, by its path, and why it is plain.
fn made(
    family: &Family,
    toy: &Toy,
    who: Owner,
) -> BTreeMap<String, (Visual, ColliderShape, Option<String>)> {
    let recipe = &family.recipe;
    assert_eq!(recipe.check(), []);
    let plan = Plan::grown(recipe, &recipe.genes()).unwrap();
    let all: Vec<usize> = (0..plan.parts.len()).collect();
    let numbers: Vec<(usize, u64)> = (all.iter())
        .map(|at| (*at, if who.is_some() { *at as u64 + 3 } else { 0 }))
        .collect();
    let limbs = Making {
        recipe,
        plan: &plan,
        family: &family.id,
        name: "One",
        looks: &|_| None,
        wardrobe: toy,
        version: &recipe.digest(),
        who,
        numbers: &numbers,
    }
    .whole(&all, Vec3::ZERO, Quat::IDENTITY);
    let one = |limb: blockloom_core::creature::body::Limb| {
        let path = plan.parts[limb.at].path.clone();
        let look = limb.actor.visual().unwrap().clone();
        (path, (look, limb.solid, limb.plain))
    };
    limbs.into_iter().map(one).collect()
}

fn questions(toy: &Toy) -> BTreeSet<Asked> {
    toy.asked.borrow().iter().map(|a| a.0.clone()).collect()
}

#[test]
fn a_toy_wardrobe_fits_both_sides_and_both_bounds_with_and_without_an_owner() {
    let toy = toy(&[180, 420]);
    for long in [180, 420, 300] {
        let family = crawler(long);
        let trial = made(&family, &toy, None);
        assert!(
            toy.asked
                .borrow()
                .iter()
                .all(|a| (&a.1, a.2, a.3) == (&None, None, None))
        );
        assert_eq!(trial, made(&family, &toy, Some(("mossback_1", 1))));
        assert_eq!(trial, made(&family, &toy, Some(("mossback_9", 40))));
        assert!(toy.asked.borrow().iter().all(|a| a.3 != Some(0)));
        toy.asked.borrow_mut().clear();
        for (path, side) in [("leg.0l", false), ("leg.0r", true), ("tail.0/leg.0r", true)] {
            let (look, solid, plain) = &trial[path];
            // The solid is the plan's, whatever it wears.
            assert_eq!(
                *solid,
                ColliderShape::Capsule {
                    radius: 0.045,
                    height: long as f32 / 1000.0,
                    axis: Default::default()
                }
            );
            match (long, look) {
                (300, Visual::Capsule { height, .. }) => {
                    // As long as its collider, which counts the caps.
                    assert!((*height - 0.21).abs() < 1e-6, "{height}");
                    assert!(plain.as_ref().unwrap().contains("[90, 300, 90]"));
                }
                (_, Visual::Model { path, .. }) => {
                    assert_eq!(*path, format!("{long}-{side}.glb"));
                    assert_eq!(*plain, None);
                }
                other => panic!("{other:?}"),
            }
        }
        // `side` is One on both feet. The right one is a mirror image all the
        // same, and was never made.
        assert!(matches!(trial["leg.0l/foot.0"].0, Visual::Model { .. }));
        assert!(matches!(trial["leg.0r/foot.0"].0, Visual::Sphere { .. }));
    }
}

#[test]
fn sides_and_sizes_are_the_plans() {
    for long in [180, 420] {
        let toy = toy(&[]);
        made(&crawler(long), &toy, Some(("mossback_1", 1)));
        let asked: BTreeMap<String, Asked> = questions(&toy)
            .into_iter()
            .map(|a| (a.0.clone(), a))
            .collect();
        for (path, reflected) in [
            ("leg.0l", false),
            ("leg.0l/foot.0", false),
            ("leg.0r", true),
            ("leg.0r/foot.0", true),
        ] {
            assert_eq!(asked[path].4, reflected, "{path}");
        }
        for path in ["leg.0l", "leg.0r"] {
            assert_eq!(asked[path].5, [90, long, 90]);
            assert_eq!(asked[path].3, Role::Limb);
        }
    }
}

#[test]
fn reordered_lists_ask_the_same() {
    let family = crawler(300);
    let mut turned = family.clone();
    turned.recipe.parts.reverse();
    for part in &mut turned.recipe.parts {
        part.slots.reverse();
    }
    assert_ne!(family.recipe.digest(), turned.recipe.digest());
    let (a, b) = (toy(&[300]), toy(&[300]));
    let who = Some(("mossback_1", 1));
    let (one, other) = (made(&family, &a, who), made(&turned, &b, who));
    assert_eq!(questions(&a), questions(&b));
    assert_eq!(one, other);
}

#[test]
fn a_missing_edition_is_never_replaced_by_another() {
    let mut toy = toy(&[300]);
    let family = crawler(300);
    let dressed = made(&family, &toy, None);
    assert!(matches!(dressed["leg.0l"].0, Visual::Model { .. }));
    // Only a newer edition is left. Nothing of it is worn.
    toy.kit = kit("84");
    toy.asked.borrow_mut().clear();
    let bare = made(&family, &toy, None);
    for (path, (look, solid, plain)) in &bare {
        assert!(!matches!(look, Visual::Model { .. }), "{path}");
        assert_eq!(plain.as_deref(), Some("No such edition: restore its files"));
        assert_eq!(*solid, dressed[path].1, "{path}");
    }
    let told = fitting(&family, &toy);
    assert_eq!(told.len(), family.recipe.parts.len());
    assert!(told.iter().all(|(_, why)| why.starts_with("No such")));
}

#[test]
fn the_editor_asks_with_nobody_at_both_ends_of_the_genes() {
    let toy = toy(&[180, 420]);
    let family = crawler(300);
    let gene = family.recipe.gene("leg_length").unwrap();
    let (least, most) = (
        family.recipe.genes[gene].least,
        family.recipe.genes[gene].most,
    );
    let told = fitting(&family, &toy);
    let asked = toy.asked.borrow();
    assert!(
        asked
            .iter()
            .all(|a| (&a.1, a.2, a.3) == (&None, None, None))
    );
    let legs: BTreeSet<i64> = asked
        .iter()
        .filter(|a| a.0.1 == "leg")
        .map(|a| a.0.5[1])
        .collect();
    assert_eq!(legs, BTreeSet::from([least, 300, most]));
    // Each question once, however many parts would ask it.
    let mut same = BTreeSet::new();
    for (asked, ..) in asked.iter() {
        assert!(
            same.insert((asked.1.clone(), asked.4, asked.5)),
            "{asked:?}"
        );
    }
    assert!(
        told.iter().any(|(_, why)| why.contains("[90, 300, 90]")),
        "{told:?}"
    );
    // Nothing is asked for a family without a kit.
    let bare = Starter::Crawler.family("moss", "moss", &Stuff::default());
    assert_eq!(fitting(&bare, &toy), []);
}

/// The part in the middle of a choice is at neither end of its gene.
#[test]
fn the_editor_asks_for_every_part_a_gene_can_pick() {
    let mut family = crawler(300);
    let recipe = &mut family.recipe;
    let foot = recipe.parts[recipe.part("foot").unwrap()].clone();
    let mut kinds = Vec::new();
    for n in 0..3 {
        let mut part = foot.clone();
        part.id = format!("shoe_{n}");
        part.wears.as_mut().unwrap().slot = part.id.clone();
        kinds.push(part.id.clone());
        recipe.parts.push(part);
    }
    recipe.genes.push(Gene {
        id: "shoe".into(),
        value: 0,
        least: 0,
        most: 2,
        ..Default::default()
    });
    let leg = recipe.part("leg").unwrap();
    let slots = &mut recipe.parts[leg].slots;
    let slot = slots.iter_mut().find(|s| s.grows == ["foot"]).unwrap();
    (slot.grows, slot.pick) = (kinds.clone(), "shoe".into());
    assert_eq!(recipe.check(), []);
    let toy = toy(&[]);
    fitting(&family, &toy);
    let asked: BTreeSet<String> = questions(&toy).into_iter().map(|a| a.1).collect();
    assert!(kinds.iter().all(|k| asked.contains(k)), "{asked:?}");
}
