use super::*;
use crate::space::{Node, PLANES, Surface};

#[test]
fn moving_leaf_envelopes_contain_corners_for_local_and_world_turns() {
    let mut scene = Space::default();
    let half = DVec4::new(17., 350., 6., 7400.);
    for (id, parent, at, basis) in [
        (
            "Root",
            "",
            DVec4::splat(4000.),
            Turn::new("XW", 37., "YZ", -67.),
        ),
        (
            "Elbow",
            "Root",
            DVec4::new(1200., -230., 3400., -58000.),
            Turn::new("XY", -23., "ZW", 81.),
        ),
        (
            "End",
            "Elbow",
            DVec4::new(-6500., 300., -82., 2130.),
            Turn::new("XZ", -42., "YW", -13.),
        ),
    ] {
        scene.nodes.push(Node {
            id: id.into(),
            parent: parent.into(),
            local: Pose {
                at,
                basis: basis.unwrap().at(1.),
            },
            shape: Shape::Box { half },
            role: Role::Moving,
            color: "#FFCC33".into(),
            surface: Surface::default(),
        });
    }
    let leaf = scene.leaves().unwrap()[2];
    for local in [false, true] {
        for (first, second) in PLANES.into_iter().zip(PLANES.into_iter().rev()) {
            for angles in [
                None,
                Some((0., -126.)),
                Some((720., 0.)),
                Some((-520.8, 300.)),
            ] {
                let motion = Motion {
                    local,
                    turn: angles.map(|(a, b)| Turn::new(first, a, second, b).unwrap()),
                    shift: DVec4::new(258., 401., -604., -1210.),
                };
                let bounds = Envelope::new(leaf, motion);
                for step in 0..=128 {
                    let t = step as f64 / 128.;
                    let root = motion.pose(scene.nodes[0].local, t);
                    for mask in 0..16 {
                        let corner = half
                            * DVec4::from_array(std::array::from_fn(|i| {
                                if (mask >> i) & 1 == 0 { -1. } else { 1. }
                            }));
                        let tip = scene.nodes[2].local.point(corner);
                        let p = root.point(scene.nodes[1].local.point(tip));
                        assert!(bounds.min.cmple(p).all() && bounds.max.cmpge(p).all());
                    }
                }
            }
        }
    }
}
