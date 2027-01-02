//! cargo run --locked -p blockloom-core --example coastal_trail -- examples/coastal-trail
//!
//! Writes the coastal trail into a folder that already holds its assets: a
//! walk from a windswept headland through a sheltered grove to a wrack line.
//! Everything that grows is placed by ecology rules, so the project this
//! writes is a starting point to edit, and running it again starts over.

use blockloom_core::animation::TweenEasing;
use blockloom_core::blocks::{
    Instruction, InstructionKind, ListDef, ListItem, Strand, VariableDef,
};
use blockloom_core::cinematic::{Cutscene, Shot};
use blockloom_core::components::ActorComponent;
use blockloom_core::physics::presets::PlayerPreset;
use blockloom_core::physics::{ColliderShape, ColliderSpec};
use blockloom_core::project::{self, Actor, Project};
use blockloom_core::scene::{Axis, Mode, Visual};
use blockloom_core::sky::SkyKind;
use blockloom_core::terrain::ecology::{
    EcologyMask, EcologyRule, RuleEffect, RulePreset, RuleSide, RuleSource,
};
use blockloom_core::terrain::store::{self, Grid, GridKind};
use blockloom_core::terrain::{
    GrassLayer, Heightfield, LayerRules, ScatterLayer, ScatterShape, Shape, TerrainLayer,
    TerrainSpec,
};
use blockloom_core::value::{Evaluated, Op, Value};
use blockloom_core::water::{WaterKind, WaterSpec};
use glam::Vec2;
use std::path::{Path, PathBuf};

const SIDE: u32 = 513;
const SIZE: f32 = 256.0;
const HEIGHT: f32 = 40.0;
/// The terrain's foot, under the sea at 0.
const FLOOR: f32 = -8.0;

/// The trail as X and Z, from the lookout to the far end of the beach.
const TRAIL: [[f32; 2]; 12] = [
    [-96.0, 34.0],
    [-80.0, 22.0],
    [-66.0, 4.0],
    [-50.0, -8.0],
    [-34.0, -12.0],
    [-18.0, -26.0],
    [0.0, -34.0],
    [18.0, -28.0],
    [30.0, -12.0],
    [44.0, 2.0],
    [66.0, 9.0],
    [100.0, 4.0],
];

fn smooth(a: f32, b: f32, v: f32) -> f32 {
    let t = ((v - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn noise(x: f32, z: f32, seed: u32) -> f32 {
    let at = |i: f32, j: f32| {
        let mut n = (i as i32 as u32).wrapping_mul(0x9E37_79B9)
            ^ (j as i32 as u32).wrapping_mul(0x85EB_CA6B)
            ^ seed.wrapping_mul(0xC2B2_AE35);
        n = (n ^ (n >> 15)).wrapping_mul(0x2C1B_3C6D);
        n = (n ^ (n >> 12)).wrapping_mul(0x297A_2D39);
        (n ^ (n >> 15)) as f32 / u32::MAX as f32
    };
    let (i, j) = (x.floor(), z.floor());
    let (u, v) = (smooth(0.0, 1.0, x - i), smooth(0.0, 1.0, z - j));
    let top = at(i, j) + (at(i + 1.0, j) - at(i, j)) * u;
    let low = at(i, j + 1.0) + (at(i + 1.0, j + 1.0) - at(i, j + 1.0)) * u;
    top + (low - top) * v
}

/// Rolls between -1 and 1.
fn fbm(x: f32, z: f32, seed: u32) -> f32 {
    let (mut sum, mut amp, mut scale) = (0.0, 0.5, 1.0);
    for octave in 0..5 {
        sum += (noise(x * scale, z * scale, seed + octave) * 2.0 - 1.0) * amp;
        (amp, scale) = (amp * 0.5, scale * 2.0);
    }
    sum
}

/// Metres south of which the sea lies.
fn coast(x: f32) -> f32 {
    let bay = smooth(-22.0, 52.0, x);
    72.0 + (20.0 - 72.0) * bay + 4.0 * (x / 19.0).sin() * (1.0 - bay * 0.6)
}

/// Metres over the sea, before the trail is worn into it.
fn land(x: f32, z: f32) -> f32 {
    let inland = coast(x) - z + fbm(x / 26.0, z / 26.0, 4) * 5.0;
    let beach = smooth(-12.0, 48.0, x);
    // A shelving beach with a dune behind it, and a cliff round the headland.
    let strand = if inland < 0.0 {
        inland * 0.09
    } else {
        inland * 0.055 + 1.6 * smooth(20.0, 31.0, inland) - 0.5 * smooth(33.0, 46.0, inland)
    };
    let cliff = if inland < 0.0 {
        inland * 0.35
    } else {
        9.5 * (1.0 - (-inland / 9.0).exp()) + inland * 0.045
    };
    let base = cliff + (strand - cliff) * beach;
    let over = smooth(0.0, 24.0, inland);
    // The ridge that keeps the west wind off the grove.
    let ridge = 9.5 * (-((x + 42.0 + z * 0.12) / 15.0).powi(2)).exp();
    let hollow = 2.2 * (-(((x - 6.0) / 30.0).powi(2) + ((z + 30.0) / 26.0).powi(2))).exp();
    let back = 11.0 * smooth(-64.0, -118.0, z);
    base + over * (ridge - hollow + back + fbm(x / 34.0, z / 34.0, 9) * 2.4)
        + over * fbm(x / 7.0, z / 7.0, 21) * 0.35
}

/// A smooth run through the trail's points, every half metre or so.
fn trail() -> Vec<Vec2> {
    let p = |k: i32| Vec2::from(TRAIL[k.clamp(0, TRAIL.len() as i32 - 1) as usize]);
    let mut out = Vec::new();
    for k in 0..TRAIL.len() as i32 - 1 {
        let (a, b, c, d) = (p(k - 1), p(k), p(k + 1), p(k + 2));
        for n in 0..40 {
            let t = n as f32 / 40.0;
            out.push(
                0.5 * (2.0 * b
                    + (c - a) * t
                    + (2.0 * a - 5.0 * b + 4.0 * c - d) * t * t
                    + (3.0 * b - a - 3.0 * c + d) * t * t * t),
            );
        }
    }
    out.push(p(TRAIL.len() as i32 - 1));
    out
}

fn nearest(trail: &[Vec2], at: Vec2) -> (Vec2, f32) {
    let all = trail.iter().map(|p| (*p, p.distance(at)));
    all.min_by(|a, b| a.1.total_cmp(&b.1)).expect("a trail")
}

struct Ground {
    field: Heightfield,
    splat: Grid,
    grove: Grid,
    lookout: Grid,
}

fn ground() -> Ground {
    let shape = Shape {
        size: [SIZE; 2],
        height: HEIGHT,
        side: SIDE,
    };
    let trail = trail();
    let mut field = Heightfield::flat(SIDE, 0.0);
    let mut weights = Vec::new();
    let [mut grove, mut lookout] = [(); 2].map(|()| Grid::new(GridKind::Mask8, SIDE));
    for j in 0..SIDE {
        for i in 0..SIDE {
            let [x, z] = shape.local(i as f32, j as f32);
            let k = field.index(i, j);
            let (on, far) = nearest(&trail, Vec2::new(x, z));
            let wild = land(x, z);
            // Feet level a trail across the slope and wear it in a little.
            let worn = wild + (land(on.x, on.y) - 0.1 - wild) * (1.0 - smooth(0.6, 3.2, far));
            field.samples[k] = ((worn - FLOOR) / HEIGHT).clamp(0.0, 1.0);

            let ragged = fbm(x / 2.3, z / 2.3, 31) * 0.35;
            let path = 1.0 - smooth(0.55, 1.15, far + ragged);
            let heart = Vec2::new((x - 4.0) / 40.0, (z + 30.0) / 28.0).length();
            let wood = 1.0 - smooth(0.72, 1.08, heart + fbm(x / 11.0, z / 11.0, 40) * 0.35);
            let litter = (wood * 0.92 * (1.0 - path) * 255.0) as u8;
            weights.push([0, 0, litter, (path * 255.0) as u8]);
            let set = |grid: &mut Grid, v: f32| {
                if let Some(map) = grid.mask_mut() {
                    map[k] = (v * 255.0) as u8;
                }
            };
            set(&mut grove, wood);
            let camp = Vec2::from(TRAIL[0]).distance(Vec2::new(x, z));
            set(&mut lookout, 1.0 - smooth(3.4, 3.9, camp + ragged));
        }
    }
    Ground {
        field,
        splat: Grid::from_weights(SIDE, &weights),
        grove,
        lookout,
    }
}

/// A scatter layer wearing the three weights of one model.
fn model(name: &str, file: &str, seed: u32, near: f32, far: f32, cull: f32) -> ScatterLayer {
    let path = |suffix: &str| format!("assets/nature/{file}{suffix}.gltf");
    ScatterLayer {
        name: name.into(),
        model: path(""),
        model_lod1: path("_far"),
        billboard: path("_speck"),
        lod1_distance: near,
        billboard_distance: far,
        cull_distance: cull,
        shape: ScatterShape::Bush,
        color: "#FFFFFF".into(),
        seed,
        tint: 0.12,
        clumping: 0.0,
        slope: [0.0, 40.0],
        align: 0.0,
        sink: 0.02,
        radius: 0.3,
        ..ScatterLayer::default()
    }
}

fn rule(preset: RulePreset, of: &str) -> EcologyRule {
    EcologyRule::preset(preset, of)
}

/// The sea's reach as a rule: metres over the water it grows between.
fn tide(name: &str, from: f32, to: f32, fade: f32) -> EcologyRule {
    EcologyRule {
        name: name.into(),
        from,
        to,
        fade,
        ..rule(RulePreset::Debris, "Sea")
    }
}

/// Keeps a layer up where only land plants live.
fn dry() -> EcologyRule {
    EcologyRule {
        name: "Above the spring tide".into(),
        source: RuleSource::Height,
        from: 2.1,
        to: 100.0,
        fade: 0.5,
        ..tide("", 0.0, 0.0, 0.0)
    }
}

fn clear_of_trail(to: f32, fade: f32) -> EcologyRule {
    EcologyRule {
        name: "Clear of the trail".into(),
        to,
        fade,
        size: 1.0,
        ..rule(RulePreset::PathEdge, "Trail")
    }
}

fn beside_boulders(to: f32, side: RuleSide) -> EcologyRule {
    EcologyRule {
        name: "By the boulders too".into(),
        source: RuleSource::Actor,
        of: "Boulder*".into(),
        side,
        to,
        fade: 2.0,
        effect: RuleEffect::Grow,
        amount: 1.0,
        ..EcologyRule::default()
    }
}

fn off(what: &str) -> EcologyRule {
    rule(RulePreset::KeepOff, what)
}

fn rocks() -> Vec<ScatterLayer> {
    let exposed = EcologyRule {
        name: "Where the wind strips the soil".into(),
        from: 0.0,
        to: 0.3,
        fade: 0.3,
        ..rule(RulePreset::Exposed, "")
    };
    vec![
        ScatterLayer {
            density: 1.1,
            spacing: 5.0,
            clumping: 0.7,
            clump_size: 22.0,
            scale: [0.5, 1.5],
            shape: ScatterShape::Rock,
            collide: true,
            radius: 0.85,
            sink: 0.14,
            align: 0.7,
            tint: 0.1,
            rules: vec![exposed.clone(), dry(), clear_of_trail(0.9, 1.0)],
            ..model(
                "Rocks: slabs",
                "namaqualand_boulder_02/rock_slab",
                11,
                26.0,
                70.0,
                190.0,
            )
        },
        ScatterLayer {
            density: 16.0,
            spacing: 1.3,
            scale: [0.25, 0.8],
            shape: ScatterShape::Rock,
            radius: 0.45,
            sink: 0.08,
            align: 0.8,
            rules: vec![
                EcologyRule {
                    name: "Broken off the slabs".into(),
                    source: RuleSource::Layer,
                    to: 0.6,
                    fade: 2.6,
                    amount: 0.97,
                    ..rule(RulePreset::Cluster, "Rocks: slabs")
                },
                beside_boulders(0.5, RuleSide::Around),
                dry(),
                clear_of_trail(0.3, 0.7),
            ],
            ..model(
                "Rocks: rubble",
                "namaqualand_boulder_05/rock_small",
                12,
                12.0,
                34.0,
                80.0,
            )
        },
    ]
}

fn wood() -> Vec<ScatterLayer> {
    let grove = || EcologyRule {
        name: "In the painted grove".into(),
        ..rule(RulePreset::Painted, "Grove")
    };
    let sheltered = EcologyRule {
        name: "Out of the wind".into(),
        from: 0.45,
        to: 1.0,
        fade: 0.3,
        ..rule(RulePreset::Exposed, "")
    };
    let tree = |layer: ScatterLayer, more: Vec<EcologyRule>| ScatterLayer {
        density: 2.1,
        spacing: 4.6,
        scale: [0.85, 1.35],
        shape: ScatterShape::Tree,
        collide: true,
        radius: 0.34,
        sink: 0.1,
        rules: [
            vec![grove(), sheltered.clone(), clear_of_trail(1.2, 0.8)],
            more,
        ]
        .concat(),
        ..layer
    };
    let log = |layer: ScatterLayer| ScatterLayer {
        density: 1.1,
        spacing: 7.0,
        shape: ScatterShape::Rock,
        collide: true,
        align: 1.0,
        rules: vec![
            grove(),
            EcologyRule {
                from: 1.0,
                to: 7.0,
                ..rule(RulePreset::Understory, "Trees*")
            },
            clear_of_trail(1.6, 0.6),
        ],
        ..layer
    };
    vec![
        tree(
            model(
                "Trees: leaning",
                "island_tree_01/tree_leaning",
                21,
                16.0,
                60.0,
                170.0,
            ),
            vec![],
        ),
        tree(
            model(
                "Trees: low",
                "island_tree_02/tree_low",
                22,
                16.0,
                60.0,
                170.0,
            ),
            vec![EcologyRule {
                name: "Room for the leaning ones".into(),
                to: 2.2,
                fade: 1.0,
                ..off("Trees: leaning")
            }],
        ),
        ScatterLayer {
            scale: [0.8, 1.15],
            radius: 0.4,
            length: 4.0,
            sink: 0.24,
            ..log(model(
                "Logs: stout",
                "dead_tree_trunk_02/log",
                31,
                14.0,
                40.0,
                95.0,
            ))
        },
        ScatterLayer {
            density: 1.8,
            scale: [0.7, 1.2],
            radius: 0.13,
            length: 3.0,
            sink: 0.05,
            ..log(model(
                "Logs: thin",
                "dead_tree_trunk/log_thin",
                32,
                12.0,
                34.0,
                80.0,
            ))
        },
    ]
}

fn brush() -> Vec<ScatterLayer> {
    vec![
        ScatterLayer {
            density: 3.4,
            spacing: 2.8,
            scale: [0.45, 0.95],
            radius: 0.9,
            rules: vec![
                EcologyRule {
                    name: "At the edge of the trees".into(),
                    from: 2.0,
                    to: 6.0,
                    fade: 2.0,
                    ..rule(RulePreset::Understory, "Trees*")
                },
                dry(),
                clear_of_trail(1.1, 2.0),
                off("Logs*"),
            ],
            ..model(
                "Bushes: wide",
                "searsia_burchellii/bush_wide",
                41,
                12.0,
                34.0,
                130.0,
            )
        },
        ScatterLayer {
            density: 26.0,
            spacing: 1.5,
            scale: [0.55, 1.05],
            radius: 0.45,
            rules: vec![
                EcologyRule {
                    name: "In the lee of rocks".into(),
                    to: 1.8,
                    fade: 1.4,
                    amount: 0.985,
                    size: 1.3,
                    ..rule(RulePreset::Shelter, "Rocks: slabs")
                },
                beside_boulders(3.2, RuleSide::Lee),
                dry(),
                off("Rocks*"),
                clear_of_trail(0.4, 1.4),
            ],
            ..model(
                "Bushes: small",
                "searsia_lucida/bush_round",
                42,
                11.0,
                30.0,
                100.0,
            )
        },
        ScatterLayer {
            density: 130.0,
            spacing: 0.7,
            scale: [0.6, 1.3],
            radius: 0.4,
            align: 0.5,
            slope: [0.0, 50.0],
            rules: vec![
                EcologyRule {
                    from: 0.3,
                    to: 2.6,
                    fade: 2.0,
                    ..rule(RulePreset::Understory, "Trees*")
                },
                EcologyRule {
                    name: "Thick along the logs".into(),
                    to: 0.5,
                    fade: 1.0,
                    effect: RuleEffect::Grow,
                    amount: 1.0,
                    size: 1.2,
                    ..rule(RulePreset::Cluster, "Logs*")
                },
                off("Trees*"),
                off("Logs*"),
                rule(RulePreset::PathEdge, "Trail"),
            ],
            ..model("Ferns", "fern_02/fern", 51, 8.0, 20.0, 55.0)
        },
        ScatterLayer {
            density: 170.0,
            spacing: 0.5,
            scale: [0.6, 1.1],
            radius: 0.1,
            rules: vec![
                EcologyRule {
                    name: "In the rot along the logs".into(),
                    to: 0.35,
                    fade: 0.7,
                    amount: 1.0,
                    ..rule(RulePreset::Cluster, "Logs*")
                },
                off("Logs*"),
                clear_of_trail(0.1, 0.9),
            ],
            ..model(
                "Periwinkles",
                "periwinkle_plant/periwinkle",
                52,
                7.0,
                16.0,
                36.0,
            )
        },
        ScatterLayer {
            density: 60.0,
            spacing: 0.8,
            scale: [0.7, 1.5],
            radius: 0.1,
            length: 0.4,
            align: 1.0,
            sink: 0.0,
            rules: vec![
                EcologyRule {
                    name: "Shed by the trees".into(),
                    from: 0.0,
                    to: 1.2,
                    fade: 1.6,
                    ..rule(RulePreset::Understory, "Trees*")
                },
                clear_of_trail(0.0, 0.6),
            ],
            ..model("Bark", "bark_debris_01/bark", 53, 6.0, 14.0, 30.0)
        },
    ]
}

fn heath() -> Vec<ScatterLayer> {
    vec![
        ScatterLayer {
            density: 60.0,
            spacing: 0.9,
            scale: [0.5, 1.15],
            radius: 0.3,
            align: 0.9,
            sink: 0.05,
            rules: vec![
                EcologyRule {
                    name: "In the lee of rocks".into(),
                    to: 1.0,
                    fade: 1.0,
                    amount: 0.99,
                    ..rule(RulePreset::Shelter, "Rocks*")
                },
                beside_boulders(1.6, RuleSide::Lee),
                dry(),
                off("Rocks*"),
                clear_of_trail(0.3, 1.0),
            ],
            ..model(
                "Succulents",
                "cheiridopsis_succulent/succulent",
                61,
                8.0,
                20.0,
                50.0,
            )
        },
        ScatterLayer {
            density: 55.0,
            spacing: 0.7,
            clumping: 0.9,
            clump_size: 7.0,
            scale: [0.7, 1.2],
            radius: 0.15,
            align: 0.4,
            layer: 0,
            rules: vec![
                EcologyRule {
                    name: "Open ground only".into(),
                    source: RuleSource::Mask,
                    of: "Grove".into(),
                    from: 0.1,
                    to: 1.0,
                    fade: 0.1,
                    effect: RuleEffect::Less,
                    ..EcologyRule::default()
                },
                dry(),
                off("Rocks*"),
                rule(RulePreset::PathEdge, "Trail"),
            ],
            ..model("Gazanias", "flower_gazania/gazania", 62, 7.0, 18.0, 42.0)
        },
        ScatterLayer {
            density: 170.0,
            spacing: 0.55,
            clumping: 0.5,
            clump_size: 5.0,
            scale: [0.9, 2.1],
            radius: 0.15,
            slope: [0.0, 46.0],
            rules: vec![
                EcologyRule {
                    name: "Thinner where the grove shades it".into(),
                    source: RuleSource::Mask,
                    of: "Grove".into(),
                    from: 0.5,
                    to: 1.0,
                    fade: 0.5,
                    effect: RuleEffect::Less,
                    amount: 0.9,
                    ..EcologyRule::default()
                },
                EcologyRule {
                    name: "Kept low by the wind".into(),
                    source: RuleSource::Shelter,
                    from: 0.0,
                    to: 0.15,
                    fade: 0.4,
                    effect: RuleEffect::Less,
                    amount: 0.45,
                    size: 0.6,
                    ..EcologyRule::default()
                },
                dry(),
                off("Rocks*"),
                rule(RulePreset::PathEdge, "Trail"),
            ],
            ..model("Tussocks", "grass_medium_02/tussock", 63, 7.0, 18.0, 48.0)
        },
        ScatterLayer {
            density: 70.0,
            spacing: 0.9,
            clumping: 0.85,
            clump_size: 6.0,
            scale: [1.0, 2.4],
            radius: 0.2,
            align: 1.0,
            rules: vec![
                tide("On the foot of the dune", 1.5, 2.6, 0.4),
                clear_of_trail(0.2, 0.8),
            ],
            ..model(
                "Iceplants",
                "crystalline_iceplant/iceplant",
                64,
                7.0,
                18.0,
                42.0,
            )
        },
    ]
}

fn wrack() -> Vec<ScatterLayer> {
    let left = |layer: ScatterLayer, rules: Vec<EcologyRule>| ScatterLayer {
        slope: [0.0, 24.0],
        align: 1.0,
        rules,
        ..layer
    };
    let line = || tide("Left by the last high tide", 0.6, 0.84, 0.12);
    vec![
        ScatterLayer {
            density: 9.0,
            spacing: 2.6,
            scale: [0.6, 1.5],
            radius: 0.14,
            length: 2.0,
            sink: 0.05,
            collide: true,
            shape: ScatterShape::Rock,
            ..left(
                model(
                    "Driftwood: trunks",
                    "dead_quiver_trunk/driftwood",
                    71,
                    12.0,
                    34.0,
                    90.0,
                ),
                vec![tide("Thrown up by storms", 0.75, 1.15, 0.3)],
            )
        },
        ScatterLayer {
            density: 190.0,
            spacing: 0.55,
            clumping: 0.5,
            clump_size: 4.0,
            scale: [0.35, 0.9],
            radius: 0.12,
            length: 1.2,
            sink: 0.02,
            ..left(
                model(
                    "Driftwood: branches",
                    "dry_branches_medium_01/branch",
                    72,
                    8.0,
                    22.0,
                    55.0,
                ),
                vec![line()],
            )
        },
        ScatterLayer {
            density: 150.0,
            spacing: 0.6,
            scale: [0.35, 0.9],
            radius: 0.1,
            length: 1.2,
            sink: 0.01,
            ..left(
                model(
                    "Driftwood: roots",
                    "root_cluster_02/roots",
                    73,
                    8.0,
                    20.0,
                    46.0,
                ),
                vec![line()],
            )
        },
        ScatterLayer {
            density: 60.0,
            spacing: 0.6,
            scale: [0.6, 1.3],
            radius: 0.06,
            sink: 0.005,
            ..left(
                model("Shells", "lambis_shell/shell", 74, 5.0, 11.0, 26.0),
                vec![
                    tide("Below the wrack", 0.15, 0.7, 0.15),
                    EcologyRule {
                        name: "Caught in the driftwood".into(),
                        to: 0.25,
                        fade: 0.4,
                        effect: RuleEffect::More,
                        amount: 3.0,
                        ..rule(RulePreset::Cluster, "Driftwood*")
                    },
                ],
            )
        },
        ScatterLayer {
            density: 90.0,
            spacing: 0.6,
            clumping: 0.9,
            clump_size: 5.0,
            scale: [0.4, 1.3],
            radius: 0.11,
            sink: 0.02,
            shape: ScatterShape::Rock,
            ..left(
                model(
                    "Pebbles",
                    "namaqualand_rocks_01/pebble",
                    75,
                    6.0,
                    14.0,
                    34.0,
                ),
                vec![tide("Sorted by the waves", 0.0, 1.0, 0.3)],
            )
        },
    ]
}

fn grass() -> Vec<GrassLayer> {
    let thin = |shade: f32| {
        vec![
            dry(),
            EcologyRule {
                name: "Shaded out under the trees".into(),
                source: RuleSource::Layer,
                to: 2.2,
                fade: 2.0,
                effect: RuleEffect::Less,
                amount: shade,
                ..rule(RulePreset::KeepOff, "Trees*")
            },
            EcologyRule {
                name: "Cropped by the wind".into(),
                source: RuleSource::Shelter,
                from: 0.0,
                to: 0.15,
                fade: 0.4,
                effect: RuleEffect::Resize,
                size: 0.62,
                ..EcologyRule::default()
            },
            off("Rocks*"),
            off("Logs*"),
            rule(RulePreset::PathEdge, "Trail"),
        ]
    };
    // Turf is three fine grasses over each other: a low mat close by, one
    // green, and a few stalks gone to straw that show from further off.
    let turf = |name: &str, seed, density, cull, height, base: &str, tip: &str| GrassLayer {
        name: name.into(),
        layer: 0,
        density,
        height,
        width: 0.02,
        base_color: base.into(),
        tip_color: tip.into(),
        variation: 0.35,
        cull_distance: cull,
        max_slope: 44.0,
        seed,
        rules: thin(0.9),
        ..GrassLayer::default()
    };
    vec![
        turf(
            "Turf: mat",
            84,
            58.0,
            16.0,
            [0.09, 0.2],
            "#5F7034",
            "#9DAE5E",
        ),
        turf(
            "Turf: green",
            81,
            44.0,
            30.0,
            [0.14, 0.34],
            "#596A31",
            "#A9B567",
        ),
        turf(
            "Turf: straw",
            83,
            18.0,
            42.0,
            [0.2, 0.55],
            "#8C8450",
            "#D6C88E",
        ),
        GrassLayer {
            name: "Marram".into(),
            layer: -1,
            density: 30.0,
            height: [0.35, 0.8],
            width: 0.02,
            base_color: "#5F6B3A".into(),
            tip_color: "#C3BC86".into(),
            cull_distance: 52.0,
            max_slope: 40.0,
            seed: 82,
            rules: vec![
                tide("On the dune", 1.9, 3.6, 0.5),
                EcologyRule {
                    name: "Only behind the beach".into(),
                    source: RuleSource::Shore,
                    of: "Sea".into(),
                    from: 15.0,
                    to: 44.0,
                    fade: 6.0,
                    effect: RuleEffect::Only,
                    ..EcologyRule::default()
                },
                rule(RulePreset::PathEdge, "Trail"),
            ],
            ..GrassLayer::default()
        },
    ]
}

fn paint(name: &str, color: &str, files: &str, metres: f32, rules: LayerRules) -> TerrainLayer {
    TerrainLayer {
        name: name.into(),
        color: color.into(),
        albedo_texture: format!("assets/ground/{files}_diffuse.jpg"),
        normal_texture: format!("assets/ground/{files}_normal.jpg"),
        roughness_texture: format!("assets/ground/{files}_rough.jpg"),
        texel_density: 1.0 / metres,
        rules,
        ..TerrainLayer::default()
    }
}

fn terrain(dir: &Path) -> Result<TerrainSpec, String> {
    let made = ground();
    let mask = |name: &str, grid: &Grid, keep_clear: bool| -> Result<EcologyMask, String> {
        Ok(EcologyMask {
            name: name.into(),
            map: store::save(dir, grid)?,
            keep_clear,
        })
    };
    let mut spec = TerrainSpec {
        size: [SIZE; 2],
        height: HEIGHT,
        resolution: SIDE,
        heights: store::save(dir, &Grid::from_heights(&made.field))?,
        splat: store::save(dir, &made.splat)?,
        layers: vec![
            paint(
                "Turf",
                "#CDD3AE",
                "forrest_ground_01",
                3.0,
                LayerRules::default(),
            ),
            paint(
                "Sand",
                "#DCE0CE",
                "withered_grass",
                3.5,
                LayerRules {
                    enabled: true,
                    slope: [0.0, 32.0],
                    height: [-100.0, 2.0 - FLOOR],
                    softness: 0.25,
                    ..LayerRules::default()
                },
            ),
            paint(
                "Litter",
                "#8C96BC",
                "forest_leaves_02",
                3.0,
                LayerRules::default(),
            ),
            paint(
                "Trail",
                "#FFFFFF",
                "rocky_trail",
                2.4,
                LayerRules::default(),
            ),
        ],
        grass: grass(),
        scatter: [rocks(), wood(), brush(), heath(), wrack()].concat(),
        ..TerrainSpec::default()
    };
    spec.texturing.stochastic = true;
    spec.texturing.macro_strength = 0.45;
    spec.texturing.macro_size = 37.0;
    spec.ecology.wind = 90.0;
    spec.ecology.masks = vec![
        mask("Grove", &made.grove, false)?,
        mask("Lookout", &made.lookout, true)?,
    ];
    spec.normalize();
    Ok(spec)
}

fn boulder(name: &str, file: &str, [x, z]: [f32; 2], turn: f32, scale: f32) -> Actor {
    let mut actor = Actor::new(
        name,
        Visual::Model {
            path: format!("assets/nature/{file}.gltf"),
            tint: "#FFFFFF".into(),
            scale: [scale; 3],
            animation: String::new(),
        },
    );
    actor.components.remove("Body");
    let place = actor.components.placement_mut();
    place.position = [x, height(x, z) - 0.25 * scale, z];
    place.rotation = [0.0, turn, 0.0];
    actor
}

/// The ground as the trail leaves it.
fn height(x: f32, z: f32) -> f32 {
    let (on, far) = nearest(&trail(), Vec2::new(x, z));
    let wild = land(x, z);
    wild + (land(on.x, on.y) - 0.1 - wild) * (1.0 - smooth(0.6, 3.2, far))
}

/// How far apart the guide's steps are, and how long each takes: the pace of
/// somebody looking round.
const STEP: f32 = 1.5;
const STEP_SECONDS: f32 = 1.0;

/// The whole walk at eye height with nobody at the keys: T starts it. An
/// actor follows four lists, and the camera looks out of it.
fn guided() -> (Actor, Cutscene) {
    let fine = trail();
    let mut stops = vec![fine[0]];
    for &at in &fine {
        if at.distance(stops[stops.len() - 1]) >= STEP {
            stops.push(at);
        }
    }
    // Eyes go to where the path will be, not to where it bends next.
    let turn = |k: usize| {
        let ahead = stops[(k + 5).min(stops.len() - 1)] - stops[k.min(stops.len() - 6)];
        (-ahead.x).atan2(-ahead.y).to_degrees()
    };
    let mut guide = Actor::blank("Guide", Mode::ThreeD);
    guide.components.remove("Look");
    let eye = |at: Vec2| [at.x, height(at.x, at.y) + 1.65, at.y];
    guide.components.placement_mut().position = eye(stops[0]);
    guide.components.placement_mut().rotation = [0.0, turn(0), 0.0];

    let mut lists = [const { Vec::new() }; 4];
    for (k, &at) in stops.iter().enumerate().skip(1) {
        let [x, y, z] = eye(at);
        for (list, v) in lists.iter_mut().zip([x, y, z, turn(k)]) {
            list.push(ListItem::Number(f64::from((v * 100.0).round() / 100.0)));
        }
    }
    let steps = lists[0].len();
    for (name, items) in ["x", "y", "z", "turn"].into_iter().zip(lists) {
        guide.graph.lists.push(ListDef {
            name: name.into(),
            items,
            editor_visible: false,
            editor_x: 0,
            editor_y: 0,
        });
    }
    // Feet and eyes each keep their own count, so turning never stops a step.
    for name in ["step", "look"] {
        guide.graph.variables.push(VariableDef {
            name: name.into(),
            value: Evaluated::Number(1.0),
        });
    }
    let at = |list: &str| Value::Op {
        op: Op::from_name("ListItem"),
        args: vec![
            Value::Var {
                name: if list == "turn" { "look" } else { "step" }.into(),
            },
            Value::text(list),
        ],
        saved: Box::new(Value::number(0.0)),
    };
    let seconds = || Value::number(f64::from(STEP_SECONDS));
    let set = |name: &str, value: f64| InstructionKind::SetVariable {
        name: name.into(),
        value: Value::number(value),
    };
    let on = |name: &str| InstructionKind::ChangeVariable {
        name: name.into(),
        value: Value::number(1.0),
    };
    let repeat = |body: [InstructionKind; 2]| InstructionKind::Repeat {
        count: Value::number(steps as f64),
        body: body.into_iter().map(Instruction::new).collect(),
    };
    let walking = [
        InstructionKind::Glide {
            seconds: seconds(),
            x: at("x"),
            y: at("y"),
            z: at("z"),
            easing: TweenEasing::Linear,
        },
        on("step"),
    ];
    let looking = [
        InstructionKind::TweenRotation {
            axis: Axis::Y,
            degrees: at("turn"),
            seconds: seconds(),
            easing: TweenEasing::Linear,
        },
        on("look"),
    ];
    let pressed = || Instruction::new(InstructionKind::WhenKeyPressed { key: "t".into() });
    guide.graph.push_strand(Strand::with_instructions(
        40,
        40,
        vec![
            pressed(),
            Instruction::new(set("step", 1.0)),
            Instruction::new(InstructionKind::PlayCutscene {
                cutscene: Value::text("Guided walk"),
            }),
            Instruction::new(repeat(walking)),
        ],
    ));
    guide.graph.push_strand(Strand::with_instructions(
        40,
        320,
        vec![
            pressed(),
            Instruction::new(set("look", 1.0)),
            Instruction::new(repeat(looking)),
        ],
    ));
    let walk = Cutscene {
        name: "Guided walk".into(),
        shots: vec![Shot {
            camera: "Guide".into(),
            fov: Some(65.0),
            dur: steps as f32 * STEP_SECONDS + 2.0,
            path: Vec::new(),
        }],
        ..Cutscene::default()
    };
    (guide, walk)
}

fn build(dir: &Path) -> Result<Project, String> {
    let mut project = Project::starter("Coastal trail", Mode::ThreeD);
    let mut library = project.physics.materials.clone();
    let (scene, settings) = project.active_scene_and_settings();
    scene.actors.retain(|a| a.name != "Ground");
    scene.migrate_physics(&mut library);
    let player = scene
        .actors
        .iter()
        .find(|a| a.name == "Player")
        .map(|a| a.id.clone())
        .ok_or("the starter project lost its player")?;
    let preset = PlayerPreset::FirstPerson3d;
    scene.apply_player_preset(&mut settings.input, &player, preset, true, &library)?;
    let [x, z] = TRAIL[0];
    let walker = scene.actor_mut(&player).ok_or("the player went missing")?;
    // Nobody sees their own body, and a ball's shadow gives it away. It stays
    // solid, and the pace is a walk.
    walker.components.insert(ActorComponent::Render {
        visible: false,
        layer: 0,
    });
    if let Some(mut motor) = walker.components.character_motor().cloned() {
        motor.walk_speed = 2.4;
        motor.sprint_speed = 5.0;
        walker
            .components
            .insert(ActorComponent::CharacterMotor { motor });
    }
    let place = walker.components.placement_mut();
    place.position = [x, height(x, z) + 1.1, z];
    // Facing down the trail.
    let ahead = Vec2::from(TRAIL[1]) - Vec2::from(TRAIL[0]);
    place.rotation = [0.0, (-ahead.x).atan2(-ahead.y).to_degrees(), 0.0];

    let mut ground = Actor::blank("Coast", Mode::ThreeD);
    ground.components.remove("Look");
    ground.components.placement_mut().position = [0.0, FLOOR, 0.0];
    ground.components.insert(ActorComponent::Terrain {
        terrain: terrain(dir)?,
    });
    scene.add_actor(ground);

    let mut sea = Actor::blank("Sea", Mode::ThreeD);
    sea.components.remove("Look");
    let mut water = WaterSpec {
        kind: WaterKind::Ocean,
        depth: 30.0,
        ..WaterSpec::default()
    };
    water.waves.amplitude = 0.1;
    water.waves.wavelength = 11.0;
    water.waves.direction = 20.0;
    // A calm day: a wind sea would wash right over the wrack line.
    water.waves.follow_wind = false;
    water.waves.wind = 0.0;
    water.look.shallow = "#4F8F86".into();
    water.look.deep = "#123C4C".into();
    water.foam.shore = 0.05;
    water.foam.amount = 0.6;
    sea.components.insert(ActorComponent::Water { water });
    scene.add_actor(sea);

    for (name, file, at, turn, scale) in [
        (
            "Boulder: lookout",
            "namaqualand_boulder_03/boulder_tall",
            [-83.0, 31.0],
            35.0,
            1.5,
        ),
        (
            "Boulder: bend",
            "namaqualand_boulder_04/boulder_wide",
            [-60.0, -7.0],
            110.0,
            1.3,
        ),
        (
            "Boulder: tide",
            "namaqualand_boulder_04/boulder_wide",
            [72.0, 15.5],
            250.0,
            1.1,
        ),
    ] {
        let id = scene.add_actor(boulder(name, file, at, turn, scale));
        let mesh = format!("assets/nature/{file}_far.gltf");
        let solid = ColliderSpec::new(ColliderShape::TriangleMesh { mesh });
        scene.add_collider(&id, solid, &library)?;
    }

    let (guide, walk) = guided();
    scene.add_actor(guide);

    let world = &mut scene.world;
    world.cutscenes.push(walk);
    world.sky.kind = SkyKind::Physical;
    world.lighting.light_direction = [7.0, 8.0, 12.0];
    world.lighting.light_color = "#FFF8EE".into();
    world.lighting.illuminance = 60_000.0;
    world.lighting.ambient_color = "#CFE0F5".into();
    world.lighting.ambient_brightness = 1500.0;
    world.fog.aerial.enabled = true;
    world.fog.aerial.distance = 900.0;
    world.post.exposure_ev = 12.4;
    world.wind.direction = 90.0;
    world.wind.speed = 5.0;
    world.wind.gust = 3.0;
    project.physics.materials = library;
    project.physics.stamp();
    project.normalize();
    Ok(project)
}

fn main() -> Result<(), String> {
    let out = std::env::args_os().nth(1).map(PathBuf::from);
    let out = out.ok_or("Say where: the folder that holds the trail's assets")?;
    if !out.join("assets/nature").is_dir() {
        return Err(format!("{} holds no assets/nature", out.display()));
    }
    blockloom_core::init();
    let project = build(&out)?;
    project::save_project(&project, &out)?;
    println!("{}", project::project_file(&out).display());
    Ok(())
}
