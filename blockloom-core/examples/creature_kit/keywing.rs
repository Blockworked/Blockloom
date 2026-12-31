//! Scarlet keywing. Units are eighth-metres, or 12.5 pixels in the paper stage.
use blockloom_core::{
    creature_kit::{
        Function::*,
        Profile::{self, *},
        draw, swept_ball, swept_overlap,
    },
    creature_motion::{Flight, FlightInput, FlightSettings},
};
use glam::Vec3;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const GRAB: usize = 70;
pub const RELEASE: usize = 238;
pub const END: usize = 300;
pub const CALL: usize = 132;
pub const QUIET: usize = 164;
pub const FAMILY: &str = "shore.scarlet-keywing";
pub const REQUIRED: &[(&str, blockloom_core::creature_kit::Function)] = &[
    ("breast", Body),
    ("head", Body),
    ("eye", Eye),
    ("crest", Signal),
    ("wing", Wing),
    ("badge", Mark),
    ("jaw", Hinge),
    ("upper.tip", Contact),
    ("lower.tip", Contact),
    ("key", Cargo),
    ("handle", Cargo),
];

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Bird {
    pub version: u32,
    pub profile: Profile,
    pub seed: Option<u64>,
    pub span: u32,
    pub bill: u32,
    pub cadence: u32,
    pub badge: String,
    pub load: u32,
    pub locks: BTreeSet<String>,
}
pub const FIELDS: [&str; 5] = ["span", "bill", "cadence", "badge", "load"];

impl Bird {
    pub fn authored(profile: Profile) -> Self {
        Self {
            version: 1,
            profile,
            seed: None,
            span: 6,
            bill: 10,
            cadence: 24,
            badge: "sun".into(),
            load: 5,
            locks: BTreeSet::new(),
        }
    }
    pub fn validate(&self) -> Result<(), String> {
        if self.profile == Profile::Blocks {
            return Err("Missing keyed art: choose smooth, cubic or paper".into());
        }
        if self.version != 1 {
            return Err(
                "Unknown keywing source: open the baked project or migrate version 1".into(),
            );
        }
        for (name, value, lo, hi) in [
            ("span", self.span, 5, 9),
            ("bill", self.bill, 9, 13),
            ("cadence", self.cadence, 15, 35),
            ("load", self.load, 4, 9),
        ] {
            if !(lo..=hi).contains(&value) {
                return Err(format!("Invalid {name} {value}: use {lo} to {hi}"));
            }
        }
        if !matches!(self.badge.as_str(), "sun" | "twin" | "bar") {
            return Err("Unknown wing badge: choose sun, twin or bar".into());
        }
        for k in &self.locks {
            if !FIELDS.contains(&k.as_str()) {
                return Err(format!(
                    "Missing protected role {k}: check the family and lock name"
                ));
            }
        }
        Ok(())
    }
    pub fn roll(&mut self, seed: u64, subset: &[&str]) -> Result<(), String> {
        self.validate()?;
        for k in subset {
            if !FIELDS.contains(k) {
                return Err(format!("Unknown trait {k}: choose from {FIELDS:?}"));
            }
        }
        self.seed = Some(seed);
        for k in FIELDS {
            if self.locks.contains(k) || (!subset.is_empty() && !subset.contains(&k)) {
                continue;
            }
            let n = draw(seed, FAMILY, k);
            match k {
                "span" => self.span = 5 + n % 5,
                "bill" => self.bill = 9 + n % 5,
                "cadence" => self.cadence = 15 + n % 21,
                "load" => self.load = 4 + n % 6,
                "badge" => self.badge = ["sun", "twin", "bar"][n as usize % 3].into(),
                _ => unreachable!(),
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    pub key: String,
    pub kind: blockloom_core::creature_kit::Function,
    pub socket: Option<&'static str>,
    pub at: Vec3,
    pub size: Vec3,
    pub color: &'static str,
    pub round: bool,
}
pub type Clip = Vec<Vec<Piece>>;
pub struct Port {
    pub gap: f32,
}
impl Port {
    pub fn new(blocked: bool) -> Self {
        Self {
            gap: if blocked { 2.25 } else { 3.75 },
        }
    }
    pub fn blocks(&self) -> [(Vec3, Vec3); 2] {
        [-1., 1.].map(|s| {
            (
                Vec3::new(0., s * (self.gap + 5.), 0.),
                Vec3::new(1., 10., 3.),
            )
        })
    }
}

const SCARLET: &str = "#D92D3B";
const SUN: &str = "#FFBB38";
const DARK: &str = "#282040";
const CREAM: &str = "#FFF2BC";
pub const FLASH: &str = "#54FFDA";
pub const REST: &str = "#F66C38";

fn ramp(t: usize, a: usize, b: usize) -> f32 {
    let u = ((t as f32 - a as f32) / (b - a) as f32).clamp(0., 1.);
    u * u * (3. - 2. * u)
}

// The two halves close around the narrow handle before pulling the key
// through the gate. The whole head stays outside on the near side.
fn pose(b: &Bird, t: usize, flap: f32) -> Vec<Piece> {
    let mut out = vec![];
    let mut add = |name: &str, kind, socket, at: Vec3, size: [f32; 3], color, round| {
        out.push(Piece {
            key: name.into(),
            kind,
            socket,
            at,
            size: size.into(),
            color,
            round,
        })
    };
    let travel = ramp(t, 80, 224);
    let dx = -4. * (1. - ramp(t, 0, 38)) - 12. * travel - 3. * ramp(t, 270, 300);
    let rise = 2. * ramp(t, 198, 224) - 2. * ramp(t, 270, 300);
    let tip = Vec3::new(4. + dx, rise, 0.);
    let bill = b.bill as f32;
    let hinge = tip - Vec3::X * bill;
    let head = hinge - Vec3::X * 1.5;
    let root = head + Vec3::new(-3., -1., 0.);
    let span = b.span as f32;
    let v = Vec3::new;
    // Each adapter authors its own silhouette, sockets and mark chart.
    let (eye, _wing, patch) = match b.profile {
        Profile::Blocks => unreachable!("Keywing profiles checked before baking"),
        Smooth => {
            add("breast", Body, None, root, [7.; 3], SCARLET, true);
            add("head", Body, Some("breast"), head, [5.; 3], SCARLET, true);
            add(
                "tail",
                Body,
                Some("breast"),
                root - v(3., 0.6, 0.),
                [3.6; 3],
                DARK,
                true,
            );
            let wing = root + v(-1., flap, 2.5);
            add(
                "wing",
                Wing,
                Some("breast"),
                wing,
                [span * 0.76; 3],
                "#881748",
                true,
            );
            add(
                "far.wing",
                Wing,
                Some("breast"),
                wing - v(0., 0., 5.),
                [span * 0.76; 3],
                "#881748",
                true,
            );
            (head + v(0.8, 0.6, 2.2), wing, wing + v(0., 0., span * 0.36))
        }
        Cubic => {
            add("breast", Body, None, root, [7., 5., 5.], SCARLET, false);
            add(
                "head",
                Body,
                Some("breast"),
                head,
                [4., 5., 4.],
                SCARLET,
                false,
            );
            add(
                "tail",
                Body,
                Some("breast"),
                root - v(4., 0., 0.),
                [4., 2., 3.],
                DARK,
                false,
            );
            let wing = root + v(-1., flap, 2.5);
            add(
                "wing",
                Wing,
                Some("breast"),
                wing,
                [span, 4., 2.],
                "#881748",
                false,
            );
            add(
                "far.wing",
                Wing,
                Some("breast"),
                wing - v(0., 0., 5.),
                [span, 4., 2.],
                "#881748",
                false,
            );
            (head + v(0.75, 0.7, 2.), wing, wing + v(0., 0., 1.))
        }
        Planar => {
            add("breast", Body, None, root, [7., 6., 1.], SCARLET, false);
            add(
                "bib",
                Body,
                Some("breast"),
                root + v(1., -1., 1.),
                [4.; 3],
                CREAM,
                true,
            );
            add(
                "head",
                Body,
                Some("breast"),
                head + v(0., 0., 2.),
                [5.; 3],
                SCARLET,
                true,
            );
            for j in 0..3 {
                add(
                    &format!("tail.{j}"),
                    Body,
                    Some("breast"),
                    root + v(-3.5 - j as f32 * 0.5, j as f32 - 1., -1.),
                    [4., 0.85, 1.],
                    DARK,
                    false,
                )
            }
            let wing = root + v(-1.5, flap, 3.);
            add(
                "wing",
                Wing,
                Some("breast"),
                wing,
                [span, 3.5, 1.],
                "#881748",
                false,
            );
            (head + v(0.8, 0.55, 4.), wing, wing + v(0., 0., 1.))
        }
    };
    let round = b.profile != Cubic;
    add(
        "eye",
        Eye,
        Some("head"),
        eye,
        [1.8; 3].map(|s| if round { s } else { 2. }),
        CREAM,
        round,
    );
    add(
        "iris",
        Body,
        Some("eye"),
        eye + v(0.3, 0., 0.65),
        [1.; 3],
        DARK,
        round,
    );
    let signal = if (CALL..QUIET).contains(&t) { 1. } else { 0. };
    add(
        "crest",
        Signal,
        Some("head"),
        head + v(-0.5, 2.25 + signal * 0.95, 0.),
        [2.; 3],
        REST,
        round,
    );
    let double = b.badge == "twin";
    let mark = match b.badge.as_str() {
        "sun" => [2.; 3],
        "bar" => [3., 1., 1.],
        _ => [1.; 3],
    };
    add(
        "badge",
        Mark,
        Some("wing"),
        patch - v(if double { 0.8 } else { 0. }, 0., 0.),
        mark,
        SUN,
        round && b.badge != "bar",
    );
    if double {
        add(
            "badge.2",
            Mark,
            Some("wing"),
            patch + v(0.8, 0., 0.),
            mark,
            SUN,
            round,
        )
    }
    add("jaw", Hinge, Some("head"), hinge, [2.; 3], SUN, round);
    let angle = 0.05 * (1. - ramp(t, 40, 64) + ramp(t, 244, 266));
    for (name, s) in [("upper", 1.), ("lower", -1.)] {
        let dir = v(angle.cos(), s * angle.sin(), 0.);
        let count = b.bill * 2;
        for j in 1..=count {
            let end = j == count;
            let role = if end {
                format!("{name}.tip")
            } else {
                format!("{name}.{j}")
            };
            let p = hinge + v(0., s, 0.) + dir * (j as f32 * 0.5);
            add(
                &role,
                if end { Contact } else { Limb },
                Some("jaw"),
                p,
                [1.; 3],
                SUN,
                round,
            );
        }
    }
    // Only the parent relation will move the key at runtime.
    let handle = v(4. - 12. * travel, 2. * ramp(t, 198, 224), 0.);
    add(
        "handle",
        Cargo,
        Some("key"),
        handle,
        [2., 1., 1.],
        "#72EDCB",
        false,
    );
    let size = b.load as f32;
    add(
        "key",
        Cargo,
        None,
        handle + v(0.9 + size * 0.5, 0., 0.),
        [size; 3],
        "#169782",
        round,
    );
    out
}

pub fn compile(b: &Bird) -> Result<Clip, String> {
    b.validate()?;
    let mut flight = Flight::default();
    let settings = FlightSettings {
        frequency: b.cadence as f32 / 10.,
        ..Default::default()
    };
    Ok((0..=END)
        .map(|t| {
            let p = flight.tick(
                &settings,
                1. / 60.,
                &FlightInput {
                    airborne: true,
                    effort: 1.,
                    ..Default::default()
                },
            );
            pose(b, t, p.shoulder.raise)
        })
        .collect())
}

pub fn clearance(clip: &Clip, port: &Port, profile: Profile) -> Result<(), String> {
    if clip.len() != END + 1 {
        return Err("Missing keys: bake the entire attempt".into());
    }
    for (tick, frames) in clip.windows(2).enumerate() {
        if (GRAB..=RELEASE).contains(&tick) {
            let find = |role: &str| {
                frames[0]
                    .iter()
                    .find(|p| p.key == role)
                    .ok_or_else(|| format!("Missing {role}: restore the grip"))
            };
            let handle = find("handle")?;
            for (key, sign) in [("upper.tip", 1.), ("lower.tip", -1.)] {
                let tip = find(key)?;
                let offset = Vec3::Y * sign * (tip.size.y + handle.size.y) * 0.5;
                if (tip.at - handle.at - offset).length() > 0.0001 {
                    return Err(format!(
                        "Lost {key} at {tick}: align both jaws with the handle"
                    ));
                }
            }
        }
        if frames[0].len() != frames[1].len()
            || frames[0].iter().zip(&frames[1]).any(|(a, b)| {
                a.key != b.key || a.size != b.size || !a.at.is_finite() || !b.at.is_finite()
            })
        {
            return Err(format!(
                "Rig changed at tick {tick}: restore a continuous binding"
            ));
        }
        for (a, b) in frames[0].iter().zip(&frames[1]) {
            for (centre, size) in port.blocks() {
                let project = |v: Vec3| {
                    if profile == Planar {
                        v.truncate().extend(0.)
                    } else {
                        v
                    }
                };
                let hit = if a.round && profile != Cubic {
                    swept_ball(
                        project(a.at),
                        project(b.at),
                        a.size.x * 0.5,
                        project(centre),
                        project(size) * 0.5,
                    )
                } else {
                    swept_overlap(
                        project(a.at),
                        project(b.at),
                        project(a.size) * 0.5,
                        project(centre),
                        project(size) * 0.5,
                    )
                };
                if hit {
                    return Err(format!(
                        "{} strikes gate at tick {tick}: widen the port or reduce the load",
                        a.key
                    ));
                }
            }
        }
    }
    Ok(())
}
