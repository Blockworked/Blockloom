//! Families to begin with. Each is an ordinary recipe afterwards.

use super::mind::{Cue, Does, MindSpec, Mood, Until};
use super::recipe::*;
use std::collections::BTreeMap;

/// What a starter's parts are made of, by resource.
#[derive(Debug, Clone)]
pub struct Stuff {
    /// What it eats, and soft parts are made of.
    pub food: String,
    /// What hard parts are made of.
    pub hard: String,
    /// The name or tag of actors it goes to when it is hungry.
    pub feeder: String,
}

impl Default for Stuff {
    fn default() -> Self {
        Self {
            food: "nectar".into(),
            hard: "shell".into(),
            feeder: "Feeder".into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Starter {
    /// A low body with more and more segments, each on two short legs.
    Crawler,
    /// A small body high on long legs, with a neck and eyes.
    Strider,
    /// Three stubby feet under a stalk that only grows in the light.
    Reed,
}

impl Starter {
    pub const ALL: [Starter; 3] = [Starter::Crawler, Starter::Strider, Starter::Reed];

    pub fn name(self) -> &'static str {
        match self {
            Starter::Crawler => "Crawler",
            Starter::Strider => "Strider",
            Starter::Reed => "Reed",
        }
    }

    pub fn named(text: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|k| k.name().eq_ignore_ascii_case(text.trim()))
    }

    pub fn family(self, id: &str, kind: &str, stuff: &Stuff) -> Family {
        Family {
            id: id.to_string(),
            name: String::new(),
            kind: kind.to_string(),
            recipe: match self {
                Starter::Crawler => crawler(stuff),
                Starter::Strider => strider(stuff),
                Starter::Reed => reed(stuff),
            },
            ..Default::default()
        }
    }
}

fn gene(id: &str, name: &str, value: i64, least: i64, most: i64, step: i64) -> Gene {
    Gene {
        id: id.into(),
        name: name.into(),
        value,
        least,
        most,
        step,
        locked: false,
    }
}

fn cost(list: &[(&str, i64)]) -> BTreeMap<String, i64> {
    list.iter().map(|(r, n)| (r.to_string(), *n)).collect()
}

fn slot(id: &str, grows: &str, at: [i64; 3], turn: [i64; 3]) -> Slot {
    Slot {
        id: id.into(),
        grows: vec![grows.into()],
        at,
        turn: turn.map(Num::Is),
        ..Default::default()
    }
}

fn hinge(swing: i64, strength: i64) -> Hold {
    Hold {
        joint: HoldKind::Hinge,
        swing,
        strength,
    }
}

/// Wanders, goes to a feeder when it runs low, eats, and gets away from
/// whatever hurt it.
fn grazer(stuff: &Stuff, reach: u32) -> MindSpec {
    let until = |cue, then: &str, tell: &str| Until {
        cue,
        then: then.into(),
        tell: tell.into(),
    };
    let mood = |id: &str, does, speed, until| Mood {
        id: id.into(),
        does,
        speed,
        until,
    };
    let hungry = || Cue::Short {
        resource: stuff.food.clone(),
        below: 30,
    };
    MindSpec {
        moods: vec![
            mood(
                "wander",
                Does::Wander { reach },
                60,
                vec![
                    until(Cue::Hurt, "bolt", ""),
                    until(hungry(), "forage", ""),
                    until(Cue::Arrived, "rest", ""),
                    until(Cue::Stuck { seconds: 4 }, "rest", ""),
                ],
            ),
            mood(
                "rest",
                Does::Rest,
                0,
                vec![
                    until(Cue::Hurt, "bolt", ""),
                    until(Cue::After { seconds: 3 }, "wander", ""),
                ],
            ),
            mood(
                "forage",
                Does::Go {
                    to: stuff.feeder.clone(),
                },
                100,
                vec![
                    until(Cue::Hurt, "bolt", ""),
                    until(Cue::Arrived, "eat", "feed"),
                    until(Cue::Stuck { seconds: 5 }, "wander", ""),
                ],
            ),
            mood(
                "eat",
                Does::Rest,
                0,
                vec![
                    until(Cue::Hurt, "bolt", ""),
                    until(Cue::After { seconds: 2 }, "wander", ""),
                ],
            ),
            mood(
                "bolt",
                Does::Home,
                150,
                vec![until(Cue::After { seconds: 4 }, "wander", "")],
            ),
        ],
    }
}

fn eye() -> PartSpec {
    PartSpec {
        id: "eye".into(),
        name: "Eye".into(),
        role: Role::Eye,
        solid: Solid::Ball { radius: 55.into() },
        color: "#F4F1DE".into(),
        health: 3,
        regrows: 1,
        ..Default::default()
    }
}

/// A leg and the foot at the end of it.
fn legs(stuff: &Stuff, length: &str, color: &str, speed: i64) -> [PartSpec; 2] {
    [
        PartSpec {
            id: "leg".into(),
            name: "Leg".into(),
            role: Role::Limb,
            solid: Solid::Capsule {
                radius: 45.into(),
                length: length.into(),
            },
            color: color.into(),
            density: 300,
            hold: hinge(35, 60),
            cost: cost(&[(&stuff.food, 3)]),
            health: 8,
            regrows: 3,
            slots: vec![slot("foot", "foot", [0, 90, 0], [0; 3])],
            ..Default::default()
        },
        PartSpec {
            id: "foot".into(),
            name: "Foot".into(),
            role: Role::Foot,
            solid: Solid::Ball { radius: 70.into() },
            color: "#3D405B".into(),
            density: 300,
            cost: cost(&[(&stuff.food, 1)]),
            gives: cost(&[(super::body::SPEED, speed)]),
            health: 6,
            regrows: 3,
            ..Default::default()
        },
    ]
}

fn crawler(stuff: &Stuff) -> Recipe {
    let [leg, foot] = legs(stuff, "leg_length", "#6B8F71", 170);
    // Along a segment, down is its own Z.
    let on_segment = Slot {
        mirror: true,
        ..slot("leg", "leg", [100, 0, 40], [90, 25, 0])
    };
    let spikes = |id: &str, at, turn| Slot {
        order: 1,
        when: "field.light >= 20".into(),
        ..slot(id, "spike", at, turn)
    };
    let body = PartSpec {
        id: "head".into(),
        name: "Head".into(),
        role: Role::Trunk,
        solid: Solid::Box {
            size: ["width".into(), 260.into(), 420.into()],
        },
        color: "#81B29A".into(),
        cost: cost(&[(&stuff.food, 10)]),
        health: 30,
        gives: cost(&[(super::body::SPEED, 120)]),
        slots: vec![
            Slot {
                mirror: true,
                ..slot("leg", "leg", [100, -20, 0], [180, 0, -25])
            },
            Slot {
                mirror: true,
                ..slot("eye", "eye", [60, 60, -80], [-45, 0, 0])
            },
            Slot {
                chain: true,
                count: "segments".into(),
                ..slot("tail", "segment", [0, 0, 100], [90, 0, 0])
            },
        ],
        ..Default::default()
    };
    let segment = PartSpec {
        id: "segment".into(),
        name: "Segment".into(),
        role: Role::Trunk,
        solid: Solid::Box {
            size: ["width".into(), 380.into(), 230.into()],
        },
        color: "#A3B18A".into(),
        density: 120,
        hold: Hold {
            strength: 400,
            ..Default::default()
        },
        cost: cost(&[(&stuff.food, 6)]),
        health: 16,
        regrows: 2,
        slots: vec![
            // The next of the chain starts where this one ends.
            on_segment,
            spikes("spike", [0, 0, -100], [-90, 0, 0]),
        ],
        ..Default::default()
    };
    let spike = PartSpec {
        id: "spike".into(),
        name: "Spike".into(),
        role: Role::Mark,
        solid: Solid::Capsule {
            radius: 35.into(),
            length: "spike".into(),
        },
        color: "#E07A5F".into(),
        cost: cost(&[(&stuff.hard, 2)]),
        health: 4,
        regrows: 1,
        ..Default::default()
    };
    Recipe {
        root: "head".into(),
        parts: vec![body, segment, leg, foot, eye(), spike],
        genes: vec![
            gene("segments", "Segments", 2, 1, 5, 1),
            gene("leg_length", "Leg length", 260, 180, 420, 40),
            gene("width", "Width", 360, 260, 520, 40),
            gene("spike", "Spike length", 180, 80, 360, 60),
        ],
        breeding: Breeding::default(),
        mind: grazer(stuff, 8),
        ..Default::default()
    }
}

fn strider(stuff: &Stuff) -> Recipe {
    let [mut leg, foot] = legs(stuff, "shin", "#8D6A9F", 260);
    leg.id = "shin".into();
    leg.name = "Shin".into();
    leg.hold = hinge(30, 90);
    let thigh = PartSpec {
        id: "thigh".into(),
        name: "Thigh".into(),
        role: Role::Limb,
        solid: Solid::Capsule {
            radius: 60.into(),
            length: "thigh".into(),
        },
        color: "#A78BBA".into(),
        density: 250,
        hold: hinge(35, 140),
        cost: cost(&[(&stuff.food, 3)]),
        health: 10,
        regrows: 2,
        slots: vec![slot("shin", "shin", [0, 90, 0], [0, 0, 45])],
        ..Default::default()
    };
    let body = PartSpec {
        id: "body".into(),
        name: "Body".into(),
        role: Role::Trunk,
        solid: Solid::Box {
            size: [360.into(), 300.into(), 620.into()],
        },
        color: "#C9ADA7".into(),
        cost: cost(&[(&stuff.food, 12)]),
        health: 26,
        gives: cost(&[(super::body::SPEED, 80)]),
        slots: vec![
            Slot {
                mirror: true,
                count: "pairs".into(),
                step: [0, 0, 80],
                ..slot("leg", "thigh", [90, -30, -80], [180, 0, -50])
            },
            Slot {
                chain: true,
                count: "neck".into(),
                bend: [(-10).into(), 0.into(), 0.into()],
                ..slot("neck", "neck", [0, 80, -85], [-20, 0, 0])
            },
            Slot {
                order: 1,
                count: "crest".into(),
                step: [0, 0, 45],
                when: "field.light >= 20".into(),
                ..slot("crest", "plume", [0, 100, -50], [30, 0, 0])
            },
        ],
        ..Default::default()
    };
    let neck = PartSpec {
        id: "neck".into(),
        name: "Neck".into(),
        role: Role::Limb,
        solid: Solid::Capsule {
            radius: 65.into(),
            length: 260.into(),
        },
        color: "#D8BFD8".into(),
        density: 120,
        hold: hinge(20, 40),
        cost: cost(&[(&stuff.food, 2)]),
        health: 8,
        regrows: 1,
        slots: vec![Slot {
            mirror: true,
            ..slot("eye", "eye", [90, 60, -20], [0; 3])
        }],
        ..Default::default()
    };
    let plume = PartSpec {
        id: "plume".into(),
        name: "Plume".into(),
        role: Role::Mark,
        solid: Solid::Box {
            size: [40.into(), "plume".into(), 120.into()],
        },
        color: "#F2CC8F".into(),
        density: 40,
        cost: cost(&[(&stuff.hard, 1)]),
        health: 3,
        regrows: 2,
        ..Default::default()
    };
    Recipe {
        root: "body".into(),
        parts: vec![body, thigh, leg, foot, neck, eye(), plume],
        genes: vec![
            gene("pairs", "Pairs of legs", 2, 2, 3, 1),
            gene("thigh", "Thigh length", 300, 220, 420, 40),
            gene("shin", "Shin length", 380, 260, 560, 50),
            gene("neck", "Neck joints", 1, 1, 3, 1),
            gene("crest", "Plumes", 2, 0, 4, 1),
            gene("plume", "Plume length", 220, 100, 420, 60),
        ],
        breeding: Breeding {
            parents: 2,
            ..Default::default()
        },
        mind: grazer(stuff, 14),
        ..Default::default()
    }
}

fn reed(stuff: &Stuff) -> Recipe {
    let [mut leg, foot] = legs(stuff, "root_length", "#7F5539", 90);
    leg.hold = hinge(25, 120);
    let base = PartSpec {
        id: "bulb".into(),
        name: "Bulb".into(),
        role: Role::Trunk,
        solid: Solid::Ball { radius: 210.into() },
        color: "#9C6644".into(),
        cost: cost(&[(&stuff.food, 8)]),
        health: 24,
        gives: cost(&[(super::body::SPEED, 40)]),
        slots: vec![
            slot("front", "leg", [0, -50, -60], [210, 0, 0]),
            Slot {
                mirror: true,
                ..slot("leg", "leg", [60, -50, 30], [160, 0, -30])
            },
            Slot {
                chain: true,
                count: "joints".into(),
                // Each further joint asks for more light than the last.
                when: "field.light >= 15 * (amount + 1)".into(),
                ..slot("stalk", "stalk", [0, 90, 0], [0; 3])
            },
        ],
        ..Default::default()
    };
    let stalk = PartSpec {
        id: "stalk".into(),
        name: "Stalk".into(),
        role: Role::Limb,
        solid: Solid::Capsule {
            radius: 45.into(),
            length: "joint_length".into(),
        },
        color: "#606C38".into(),
        density: 90,
        hold: hinge(12, 80),
        cost: cost(&[(&stuff.food, 3)]),
        health: 6,
        regrows: 4,
        slots: vec![Slot {
            mirror: true,
            order: 1,
            when: "field.light >= 25".into(),
            ..slot("leaf", "leaf", [100, 60, 0], [0, 0, -60])
        }],
        ..Default::default()
    };
    let leaf = PartSpec {
        id: "leaf".into(),
        name: "Leaf".into(),
        role: Role::Leaf,
        solid: Solid::Box {
            size: [160.into(), "leaf".into(), 25.into()],
        },
        color: "#DDA15E".into(),
        density: 40,
        cost: cost(&[(&stuff.food, 1), (&stuff.hard, 1)]),
        gives: cost(&[("shade", 1)]),
        health: 3,
        regrows: 4,
        ..Default::default()
    };
    Recipe {
        root: "bulb".into(),
        parts: vec![base, leg, foot, stalk, leaf],
        genes: vec![
            gene("joints", "Joints", 3, 1, 6, 1),
            gene("joint_length", "Joint length", 260, 160, 380, 40),
            gene("leaf", "Leaf length", 260, 120, 460, 60),
            gene("root_length", "Root length", 220, 160, 320, 30),
        ],
        breeding: Breeding {
            grown: 60,
            ..Default::default()
        },
        mind: grazer(stuff, 5),
        ..Default::default()
    }
}
