// GPUI has a `test` macro of its own, so take names one by one.
use super::{Function, Paint, Profile, Template, json};

fn paint() -> Paint {
    let book = Template {
        name: "Shell".into(),
        function: Function::Body,
        profile: Profile::Smooth,
        diameter: 300,
    }
    .begin()
    .unwrap();
    Paint::open(&json!({"family":book,"hints":[]})).unwrap()
}

#[test]
fn parts_are_added_named_sized_and_taken_back_one_step_at_a_time() {
    let mut p = paint();
    let start = p.book.clone();
    assert_eq!(p.title("part/1"), "Shell");
    p.add_part(" Leg ", Function::Limb).unwrap();
    let leg = p.role.clone();
    assert_eq!(p.title(&leg), "Leg");
    assert!(
        p.add_part("leg", Function::Support)
            .unwrap_err()
            .contains("already")
    );
    assert!(p.add_part("", Function::Support).is_err());
    assert_eq!(p.book.parts.len(), 2);
    p.size_part(1, 4).unwrap();
    assert_eq!(p.shown().size_mm().unwrap(), [140, 180, 140]);
    p.fine = true;
    p.size_part(0, -1).unwrap();
    assert_eq!(p.shown().size_mm().unwrap(), [139, 180, 140]);
    p.rename_part("Shin").unwrap();
    assert_eq!(p.title(&leg), "Shin");
    assert!(p.rename_part(" ").is_err());
    let full = p.book.clone();
    p.remove_part().unwrap();
    assert_eq!((p.role.as_str(), p.book.parts.len()), ("part/1", 1));
    assert!(p.remove_part().is_err());
    p.travel(true);
    assert_eq!((&p.role, &p.book), (&leg, &full));
    for _ in 0..4 {
        p.travel(true);
    }
    assert_eq!((p.role.as_str(), &p.book), ("part/1", &start));
}

#[test]
fn a_size_that_cannot_be_drawn_changes_nothing_and_names_the_part() {
    let mut p = paint();
    p.add_part("Leg", Function::Limb).unwrap();
    let before = p.book.clone();
    for _ in 0..13 {
        let _ = p.size_part(0, -1);
    }
    let small = p.shown().size_mm().unwrap();
    let why = p.size_part(0, -1).unwrap_err();
    assert!(why.starts_with("Leg "), "{why}");
    assert_eq!(p.shown().size_mm().unwrap(), small);
    assert_ne!(p.book, before);
}
