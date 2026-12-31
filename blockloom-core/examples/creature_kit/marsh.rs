//! The authored ground and obstacles are also the inputs to the motion check.
use super::rig::{Part, Plan, Pose, Walk};
use glam::Vec3;

pub fn habitat() -> Pose {
    let mut out = Vec::new();
    let mut add = |name: &str, color, p, size| out.push(Part::brick(name, color, p, size));
    add("Mud", "#775F4A", [0., -0.15, 1.], [7.7, 0.3, 1.86]);
    add("Lagoon", "#308C94", [0., -0.15, -1.], [7.7, 0.3, 1.86]);
    add("Shelf", "#8C6555", [0., 0.548, 1.], [0.84, 0.136, 1.64]);
    add("Moss", "#799748", [0., 0.64, 1.], [0.92, 0.066, 1.69]);
    for side in [-1., 1.] {
        add(
            &format!("Post {side}"),
            "#A18468",
            [0., 0.24, 1. + side * 0.757],
            [0.64, 0.48, 0.115],
        );
    }
    for x in [-1., 0., 1.] {
        add(
            &format!("Reef {x}"),
            "#DB9165",
            [x, 0.073, -1.],
            [0.088, 0.146, 1.17],
        );
    }
    for i in 0..19 {
        let x = (i as f32 - 9.) * 0.39;
        let h = 0.24 + (i * 11 % 7) as f32 * 0.07;
        add(
            &format!("Reed {i}"),
            if i % 2 == 0 { "#609760" } else { "#326B61" },
            [x, h / 2., -1.87],
            [0.044, h, 0.045],
        );
        add(
            &format!("Rush {i}"),
            "#C48845",
            [x, h, -1.87],
            [0.072, 0.14, 0.075],
        );
        for (j, z) in [-1.68, -0.32].into_iter().enumerate() {
            add(
                &format!("Ripple {i} {j}"),
                "#68C4BA",
                [x, 0.004, z + 0.047 * (i % 3) as f32],
                [0.08 + h * 0.23, 0.008, 0.024],
            );
        }
    }
    out
}

pub fn barrier(plan: Plan) -> Part {
    Part::brick(
        "Dam",
        "#B64230",
        [-1.25, 0.55, plan.lane()],
        [0.12, 1.10, 1.65],
    )
}

#[derive(Debug, PartialEq)]
pub struct Hit {
    pub tick: usize,
    pub role: String,
    pub obstacle: String,
}

// Each key interval is a pure translation of a fixed box.
// The union bounds enclose even the intermediate poses in that interval.
pub fn obstruction(walk: &Walk, stage: &Pose) -> Option<Hit> {
    for (tick, pair) in walk.windows(2).enumerate() {
        for (a, b) in pair[0].iter().zip(&pair[1]) {
            let lo = a.at.min(b.at) - a.half;
            let hi = a.at.max(b.at) + a.half;
            for block in stage {
                let floor = matches!(block.role.as_str(), "Mud" | "Lagoon");
                let pad = if floor && a.role.ends_with(" Toe") {
                    -0.00001
                } else {
                    0.001
                };
                let extent = block.half + Vec3::splat(pad);
                if lo.cmple(block.at + extent).all() && hi.cmpge(block.at - extent).all() {
                    return Some(Hit {
                        tick: tick + 1,
                        role: a.role.clone(),
                        obstacle: block.role.clone(),
                    });
                }
            }
        }
    }
    None
}

pub fn qualify(plan: Plan, walk: &Walk, stage: &Pose) -> Result<(), String> {
    let floor = if plan == Plan::Crawler {
        "Mud"
    } else {
        "Lagoon"
    };
    let ground = stage
        .iter()
        .find(|p| p.role == floor)
        .ok_or_else(|| format!("Missing {floor}: restore the lane"))?;
    let planted = |a: &Part| {
        let d = (a.at - ground.at).abs() + a.half;
        a.role.ends_with(" Toe")
            && d.x <= ground.half.x
            && d.z <= ground.half.z
            && (a.at.y - a.half.y - ground.at.y - ground.half.y).abs() < 0.00001
    };
    if walk.len() < 2 {
        return Err("Incomplete track: bake a full walk".into());
    }
    for (tick, pair) in walk.windows(2).enumerate() {
        if pair[0].len() != pair[1].len()
            || pair[0].iter().zip(&pair[1]).any(|(a, b)| {
                a.role != b.role || a.half != b.half || !a.at.is_finite() || !b.at.is_finite()
            })
        {
            return Err(format!("Rig changed at tick {tick}: check role bindings"));
        }
        let supported = pair[0]
            .iter()
            .zip(&pair[1])
            .any(|(a, b)| planted(a) && planted(b) && a.at.distance(b.at) < 0.0001);
        if !supported {
            return Err(format!(
                "{plan:?} unsupported at tick {tick}: restore the lane"
            ));
        }
    }
    if let Some(hit) = obstruction(walk, stage) {
        return Err(format!(
            "{plan:?} {} hits {} at tick {}: {}",
            hit.role,
            hit.obstacle,
            hit.tick,
            if plan == Plan::Crawler {
                "lower hip or narrow width"
            } else {
                "increase lift"
            }
        ));
    }
    Ok(())
}
