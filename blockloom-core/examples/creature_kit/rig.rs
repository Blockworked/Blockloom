//! A bead rig. Only centres translate between keys, never rotating a proxy.
use super::recipe::{Form, Mark};
use blockloom_core::{
    creature_motion::{Gait, GaitInput, GaitSettings, Leg},
    limb,
};
use glam::Vec3;

#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub role: String,
    pub color: &'static str,
    pub half: Vec3,

    pub at: Vec3,
}
pub type Pose = Vec<Part>;
pub type Walk = Vec<Pose>;

impl Part {
    pub fn brick(role: &str, color: &'static str, at: [f32; 3], size: [f32; 3]) -> Self {
        Self {
            role: role.into(),
            color,
            half: Vec3::from(size) * 0.5,

            at: at.into(),
        }
    }
    fn bead(role: &str, color: &'static str, at: Vec3, r: f32) -> Self {
        Self {
            role: role.into(),
            color,
            half: Vec3::splat(r),

            at,
        }
    }
}

const INK: &str = "#182638";
const GOLD: &str = "#FFB439";
const IVORY: &str = "#FFF0C0";
const JADE: &str = "#128582";
const SEA: &str = "#164A60";
const RED: &str = "#DB4932";

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Plan {
    Crawler,
    Wader,
}
use Plan::*;

impl Plan {
    pub fn name(self) -> &'static str {
        match self {
            Crawler => "Crawler",
            Wader => "Wader",
        }
    }
    pub fn lane(self) -> f32 {
        match self {
            Crawler => 1.,
            Wader => -1.,
        }
    }
    pub fn cycles(self) -> usize {
        match self {
            Crawler => 12,
            Wader => 5,
        }
    }
}

fn trunk(plan: Plan, f: &Form) -> Pose {
    let (w, l) = (f32::from(f.width) * 0.001, f32::from(f.length) * 0.001);
    let mut parts = vec![];
    let mut add = |name: &str, color, at, size| parts.push(Part::brick(name, color, at, size));
    let crawler = plan == Crawler;
    if crawler {
        add("Hull", SEA, [0., 0., 0.], [l, 0.15, w]);
        add(
            "Mantle",
            JADE,
            [-0.04, 0.10, 0.],
            [l * 0.87, 0.11, w * 0.94],
        );
        add("Crown", SEA, [-0.04, 0.18, 0.], [l * 0.65, 0.06, w * 0.72]);
        add("Snout", GOLD, [l * 0.5, -0.01, 0.], [0.17, 0.105, w * 0.60]);
        for (i, side) in [-1., 1.].into_iter().enumerate() {
            add(
                &format!("Flipper {i}"),
                JADE,
                [-l * 0.52, 0., side * w * 0.28],
                [0.21, 0.08, w * 0.25],
            );
        }
    } else {
        add("Hull", IVORY, [0., 0.05, 0.], [l, 0.24, w]);
        add("Tail", INK, [-l * 0.53, 0.11, 0.], [0.27, 0.1, w * 0.75]);
        add("Neck", IVORY, [l * 0.38, 0.32, 0.], [0.13, 0.51, 0.14]);
        add(
            "Mask",
            INK,
            [l * 0.38 + 0.045, 0.565, 0.],
            [0.29, 0.18, 0.235],
        );
        add(
            "Bill",
            GOLD,
            [l * 0.38 + 0.32, 0.53, 0.],
            [0.32, 0.079, 0.12],
        );
        add(
            "Crest",
            RED,
            [l * 0.38 - 0.07, 0.68, 0.],
            [0.27, 0.07, 0.11],
        );
        for (i, side) in [-1., 1.].into_iter().enumerate() {
            add(
                &format!("Wing {i}"),
                RED,
                [-l * 0.14, 0.06, side * w * 0.49],
                [l * 0.74, 0.18, 0.084],
            );
        }
    }
    // The maker's mark has its own attachment chart on the cap or both wings.
    let (count, width) = match f.mark {
        Mark::Pearl => (1, 0.124),
        Mark::Bars => (2, 0.056),
        Mark::Ladder => (3, 0.039),
    };
    for i in 0..count {
        let x = (i as f32 - (count - 1) as f32 * 0.5) * 0.119;
        if crawler {
            add(
                &format!("Mark {i}"),
                GOLD,
                [x - 0.04, 0.215, 0.],
                [width, 0.025, if count == 1 { 0.124 } else { 0.36 }],
            );
        } else {
            for (side, label) in [(-1., "Far"), (1., "Near")] {
                add(
                    &format!("Mark {label} {i}"),
                    IVORY,
                    [x - l * 0.14, 0.06, side * (w * 0.49 + 0.043)],
                    [width, 0.116, 0.018],
                );
            }
        }
    }
    for (i, side) in [-1., 1.].into_iter().enumerate() {
        let (eye, r) = if crawler {
            (Vec3::new(l * 0.46, 0.09, side * w * 0.35), 0.087)
        } else {
            (Vec3::new(l * 0.38 + 0.09, 0.59, side * 0.11), 0.062)
        };
        parts.push(Part::bead(&format!("Eye {i}"), IVORY, eye, r));
        parts.push(Part::bead(
            &format!("Pupil {i}"),
            INK,
            eye + Vec3::new(0.61, 0., side * 0.55) * r,
            r * 0.65,
        ));
    }
    parts
}

struct Socket {
    name: String,
    hip: Vec3,
    side: f32,
    bone: f32,
}

pub fn walk(plan: Plan, f: &Form) -> Result<Walk, String> {
    let crawler = plan == Crawler;
    let height = f32::from(f.hip) * 0.001;
    let period = usize::from(f.period);
    let cycle = 5. / plan.cycles() as f32;
    let speed = cycle * 60. / period as f32;
    let duty = if crawler { 0.60 } else { 0.54 };
    let settings = GaitSettings {
        stride: cycle * duty,
        lift: f32::from(f.lift) * 0.001,
        walk_speed: speed,
        trot_speed: speed * 2.,
        duty,
        ..Default::default()
    };
    let mut legs = vec![];
    let mut sockets = vec![];
    let radius = if crawler { 0.049 } else { 0.049 };
    for row in 0..if crawler { 3 } else { 1 } {
        for (side, label) in [(-1., "Far"), (1., "Near")] {
            let x = if crawler {
                (1 - row) as f32 * f32::from(f.length) * 0.000375
            } else {
                0.
            };
            let z = side * f32::from(f.width) * 0.001 * if crawler { 0.45 } else { 0.29 };
            let spread = if crawler { 0.166 } else { 0.038 };
            let rest = Vec3::new(z + side * spread, radius, -x);
            let phase = if (row % 2 == 0) == (side > 0.) {
                0.
            } else {
                0.5
            };
            legs.push(Leg {
                rest,
                walk: phase,
                trot: phase,
            });
            let reach = Vec3::new(settings.stride * 0.5, height - radius, spread).length();
            sockets.push(Socket {
                name: format!("{label} {}", ["Front", "Mid", "Rear"][row as usize]),
                hip: Vec3::new(x, 0., z),
                side,
                bone: reach * 0.512,
            });
        }
    }
    let mut gait = Gait::cruising(legs, speed);
    let body = trunk(plan, f);
    let mut frames = Vec::new();
    for tick in 0..=period * plan.cycles() {
        let root = Vec3::new(
            -2.5 + cycle * tick as f32 / period as f32,
            height,
            plan.lane(),
        );
        let mut pose = body.clone();
        for p in &mut pose {
            p.at += root;
        }
        let steps = if tick == 0 {
            gait.pose(&settings)
        } else {
            gait.tick(
                &settings,
                1. / 60.,
                &GaitInput {
                    speed,
                    ..Default::default()
                },
            )
        };
        let mut contacts = 0;
        for (s, step) in sockets.iter().zip(steps) {
            let a = root + s.hip;
            let foot = step.foot;
            let target = Vec3::new(root.x - foot.z, foot.y, root.z + foot.x);
            let down = (target - a).normalize() * s.bone;
            let pole = if crawler {
                Vec3::Z * s.side
            } else {
                Vec3::new(-1., 0., s.side * 0.36)
            };
            let (upper, lower) = limb::two_bone(a, a + down, a + 2. * down, target, pole);
            let knee = a + upper * down;
            let ankle = knee + lower * (upper * down);
            if ankle.distance(target) > 0.0001 {
                return Err(format!("{} at tick {tick}: reduce lift or stride", s.name));
            }
            if step.in_stance {
                contacts += 1;
            }
            let r = radius * 0.86;
            let n = (s.bone / (1.7 * r)).ceil() as i32;
            for (name, start, end, color) in [
                ("Upper", a, knee, if crawler { JADE } else { RED }),
                ("Shin", knee, ankle, GOLD),
            ] {
                for j in 0..n {
                    let at = start.lerp(end, j as f32 / n as f32);
                    pose.push(Part::bead(&format!("{} {name} {j}", s.name), color, at, r));
                }
            }
            pose.push(Part::bead(
                &format!("{} Toe", s.name),
                if crawler { RED } else { INK },
                ankle,
                radius,
            ));
        }
        if contacts == 0 {
            return Err(format!("No support at {tick}: increase duty"));
        }
        frames.push(pose);
    }
    Ok(frames)
}
