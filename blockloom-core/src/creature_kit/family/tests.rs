use super::*;
use crate::creature_kit::Function;
use glam::Vec2;

fn manual() -> Family {
    let mut f = Family::blank();
    f.name = "Tower".into();
    let base = f.add(None, Role::Anchor, Socket::Top).unwrap();
    let body = f.add(Some(base), Role::Plate, Socket::Top).unwrap();
    let wing = f.add(Some(body), Role::Plate, Socket::Left).unwrap();
    f.mirror(wing).unwrap();
    f.add(Some(body), Role::Eye, Socket::Front).unwrap();
    f.add(Some(body), Role::Grip, Socket::Top).unwrap();
    f.action = Action::Lift;
    f
}

#[test]
fn slide_seams_and_handed_paint_survive_the_whole_stroke() {
    let mut f = manual();
    f.parts.reverse();
    let s = f.qualify().unwrap();
    let piece = |name: &str| s.pieces.iter().find(|p| p.path == name).unwrap();
    for step in 0..=160 {
        let point = |p: &Piece| p.motion.at(1. - step as f32 / 160., step as f32 / 2.);
        for p in &s.pieces {
            let Some(mount) = &p.socket else { continue };
            let host = piece(mount);
            let offset = (point(p) - point(host)).abs();
            let shared = (host.size + p.size) * 0.5 - offset;
            if p.function == Function::Mark {
                assert!(
                    (offset + p.size * 0.5)
                        .cmple(host.size * 0.5 + Vec2::splat(0.001))
                        .all()
                );
            } else {
                assert!(shared.min_element() >= 7.999, "{}", p.path);
            }
        }
        for tag in ["", "/upper", "/point", "/lower", "/rim"] {
            let left = point(piece(&format!("part/3{tag}")));
            let right = point(piece(&format!("part/4{tag}")));
            assert_eq!(left * Vec2::new(-1., 1.), right);
        }
        assert!(point(piece("part/3/point")).x < point(piece("part/3/upper")).x);
    }
}

#[test]
fn protected_faces_and_unselected_limbs_do_not_reroll() {
    let mut f = manual();
    f.parts[2].lock_mark = true;
    f.parts[3].lock_size = true;
    let mut varied = false;
    for seed in 0..48 {
        let proposal = f.propose(seed, &BTreeSet::from([3, 4])).unwrap();
        let left = proposal.part(3).unwrap();
        let right = proposal.part(4).unwrap();
        assert_eq!(left.pattern, Pattern::Chevron);
        assert_eq!(left.ink, Ink::Rose);
        assert_eq!((right.width, right.height, right.pulse), (88, 44, 10));
        assert_eq!(f.part(2), proposal.part(2));
        let alone = f.propose(seed, &BTreeSet::from([3])).unwrap();
        assert_eq!(Some(left), alone.part(3));
        assert_eq!(alone, f.propose(seed, &BTreeSet::from([3])).unwrap());
        varied |= left.pulse != 10 && left.width != 88 && right.pattern != Pattern::Chevron;
    }
    assert!(varied);
    assert!(f.propose(1, &BTreeSet::new()).is_err());
}

#[test]
fn ids_are_not_recycled_and_invalid_joint_graphs_explain_the_fix() {
    let mut f = manual();
    assert!(f.remove(2).unwrap_err().contains("depends"));
    f.remove(4).unwrap();
    assert_eq!(f.mirror(3).unwrap(), 7);
    f.parts[1].parent = Some(3);
    assert!(f.qualify().unwrap_err().contains("cycle"));
    f.parts[1].parent = Some(1);
    f.parts[1].height = 88;
    assert!(f.qualify().unwrap_err().contains("moving seam"));
    f.parts[1].height = 112;
    f.parts[1].pattern = Pattern::Band;
    assert!(f.qualify().unwrap_err().contains("band"));
    let mut f = manual();
    f.mirror(3).unwrap();
    assert!(f.qualify().unwrap_err().contains("overlaps"));
}

#[test]
fn clearance_includes_cargo_consumed_travel_and_full_sense_coordinates() {
    let mut f = manual();
    f.parts[5].width = 20;
    f.habitat.gap = 12;
    let err = f.qualify().unwrap_err();
    assert!(err.contains("Carried item"), "{err}");
    f.habitat.gap += 1;
    let layout = f.qualify().unwrap();
    let eye = layout
        .pieces
        .iter()
        .find(|p| p.part == 5 && p.function == Function::Eye)
        .unwrap();
    assert_eq!(
        layout.range,
        eye.motion
            .centre
            .extend(50.)
            .distance((layout.origin + Vec2::Y * 26.).extend(70.))
    );
    f.range = layout.range.ceil() as u16 - 1;
    assert!(f.qualify().unwrap_err().contains("eye"));
    f.range = 180;
    f.habitat.gap -= 1;
    f.action = Action::Store;
    assert!(f.qualify().is_ok());
}

#[test]
fn graph_bindings_hold_after_native_project_io_and_refuse_swapped_roles() {
    let f = manual();
    let (game, mut rig) = build(&f).unwrap();
    let folder = tempfile::tempdir().unwrap();
    let dir = crate::project::create_project(&game, folder.path()).unwrap();
    let mut loaded = crate::project::read_project_dir(&dir).unwrap();
    review_project(&f, &loaded, &rig).unwrap();
    assert!(
        game.scenes == loaded.scenes,
        "A saved scene changed on reload"
    );
    rig.roles.get_mut("part/4").unwrap().socket = Some("part/1".into());
    assert!(review_project(&f, &loaded, &rig).is_err());
    rig.roles.get_mut("part/4").unwrap().socket = Some("part/2".into());
    let target = &rig.roles["part/4/point"].actor;
    loaded
        .actor_mut(target)
        .unwrap()
        .components
        .placement_mut()
        .position[0] += 1.;
    assert!(review_project(&f, &loaded, &rig).is_err());
}
