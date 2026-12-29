//! Canvas ports and integer controls for the closed set of simulation nodes.
use blockloom_core::simulation::{Init, MAX_PARTICLES, MAX_SIDE, Op};
use blockloom_plugin_api::{
    generation::{NodeSchema, PortSchema, PortType},
    schema::{FieldSchema, FieldType},
};

pub(super) fn catalog() -> [(&'static str, Op); 10] {
    let particles = Init::Particles {
        count: 256,
        seed: 42,
    };
    let grid = Init::Ink {
        width: 96,
        height: 54,
        seed: 12,
    };
    [
        ("particles", Op::Seed { init: particles }),
        ("particle_delay", Op::Delay { init: particles }),
        ("drift", Op::Drift { dx: 128, dy: 64 }),
        ("ink", Op::Seed { init: grid }),
        ("grid_delay", Op::Delay { init: grid }),
        ("diffuse", Op::Diffuse { divisor: 6 }),
        ("flow", Op::Flow { dx: 1, dy: 0 }),
        (
            "terrain",
            Op::Terrain {
                width: 96,
                height: 54,
                seed: 42,
            },
        ),
        ("terrace", Op::Terrace { levels: 6 }),
        ("blend", Op::Blend { weight: 50 }),
    ]
}

pub(super) fn title(op: Op) -> &'static str {
    match op {
        Op::Seed {
            init: Init::Particles { .. },
        } => "Particles",
        Op::Seed {
            init: Init::Ink { .. },
        } => "Ink",
        Op::Delay {
            init: Init::Particles { .. },
        } => "Particle delay",
        Op::Delay {
            init: Init::Ink { .. },
        } => "Grid delay",
        _ => op.label(),
    }
}

pub(super) fn hint(op: Op) -> &'static str {
    match op {
        Op::Seed { .. } => "Start from the same seed on each step.",
        Op::Delay { .. } => "Start with the seed, then use the previous step's Next input.",
        Op::Terrain { .. } => "Generate a decorative height field. Collision stays unchanged.",
        Op::Drift { .. } => "Move and wrap points. Each axis spans 65536 units.",
        Op::Flow { .. } => "Shift the entire grid by whole cells, wrapping at the edges.",
        Op::Diffuse { .. } => "Spread ink to adjacent cells. A larger divisor slows the spread.",
        Op::Terrace { .. } => "Group nearby heights into levels.",
        Op::Blend { .. } => "Mix two matching grids. Weight is the percentage from B.",
    }
}

pub(super) fn ty(op: Op) -> PortType {
    match op {
        Op::Seed {
            init: Init::Particles { .. },
        }
        | Op::Delay {
            init: Init::Particles { .. },
        }
        | Op::Drift { .. } => PortType::Points,
        _ => PortType::Field,
    }
}

pub(super) fn inputs(op: Op) -> &'static [&'static str] {
    match op {
        Op::Seed { .. } | Op::Terrain { .. } => &[],
        Op::Delay { .. } => &["Next"],
        Op::Blend { .. } => &["A", "B"],
        _ => &["In"],
    }
}

pub(super) fn output(op: Op) -> &'static str {
    match op {
        Op::Delay { .. } => "Previous",
        _ if ty(op) == PortType::Points => "Points",
        _ => "Grid",
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Param {
    pub name: &'static str,
    pub value: i64,
    min: i64,
    max: i64,
}

impl Param {
    pub fn parse(self, text: &str) -> Result<i64, String> {
        text.trim()
            .parse()
            .ok()
            .filter(|n| (self.min..=self.max).contains(n))
            .ok_or_else(|| {
                format!(
                    "{} is invalid: enter an integer from {} to {}",
                    self.name, self.min, self.max
                )
            })
    }
}

// Keep the inspector and the canvas's editable values in one table.
enum Slot<'a> {
    Signed(&'a mut i32),
    Unsigned(&'a mut u32),
}

fn slots(op: &mut Op) -> Vec<(Param, Slot<'_>)> {
    fn unsigned<'a>(name: &'static str, n: &'a mut u32, min: u32, max: u32) -> (Param, Slot<'a>) {
        (
            Param {
                name,
                value: (*n).into(),
                min: min.into(),
                max: max.into(),
            },
            Slot::Unsigned(n),
        )
    }
    fn signed<'a>(name: &'static str, n: &'a mut i32, min: i64, max: i64) -> (Param, Slot<'a>) {
        (
            Param {
                name,
                value: (*n).into(),
                min,
                max,
            },
            Slot::Signed(n),
        )
    }
    match op {
        Op::Delay {
            init: Init::Particles { count, seed },
        }
        | Op::Seed {
            init: Init::Particles { count, seed },
        } => vec![
            unsigned("Count", count, 1, MAX_PARTICLES),
            unsigned("Seed", seed, 0, u32::MAX),
        ],
        Op::Delay {
            init:
                Init::Ink {
                    width,
                    height,
                    seed,
                },
        }
        | Op::Seed {
            init:
                Init::Ink {
                    width,
                    height,
                    seed,
                },
        }
        | Op::Terrain {
            width,
            height,
            seed,
        } => vec![
            unsigned("Width", width, 1, MAX_SIDE),
            unsigned("Height", height, 1, MAX_SIDE),
            unsigned("Seed", seed, 0, u32::MAX),
        ],
        Op::Drift { dx, dy } => vec![
            signed("X", dx, -32768, 32767),
            signed("Y", dy, -32768, 32767),
        ],
        Op::Flow { dx, dy } => vec![signed("X", dx, -256, 256), signed("Y", dy, -256, 256)],
        Op::Diffuse { divisor } => vec![unsigned("Divisor", divisor, 4, 256)],
        Op::Terrace { levels } => vec![unsigned("Levels", levels, 2, 256)],
        Op::Blend { weight } => vec![unsigned("Weight", weight, 0, 100)],
    }
}

pub(super) fn params(mut op: Op) -> Vec<Param> {
    slots(&mut op).into_iter().map(|(param, _)| param).collect()
}

pub(super) fn set(op: &mut Op, name: &str, value: i64) -> Result<(), String> {
    let (param, slot) = slots(op)
        .into_iter()
        .find(|(p, _)| p.name == name)
        .ok_or("Unknown field: select the node again")?;
    if !(param.min..=param.max).contains(&value) {
        return Err(format!(
            "{name} is out of range: enter {} to {}",
            param.min, param.max
        ));
    }
    match slot {
        Slot::Signed(n) => *n = value as i32,
        Slot::Unsigned(n) => *n = value as u32,
    }
    Ok(())
}

pub(super) fn schema(op: Op, name: String, title: String) -> NodeSchema {
    let port = |name: &str| PortSchema {
        name: name.into(),
        ty: ty(op),
        optional: false,
    };
    NodeSchema {
        name,
        title,
        category: String::new(),
        description: hint(op).into(),
        inputs: inputs(op).iter().map(|name| port(name)).collect(),
        outputs: vec![port(output(op))],
        params: params(op)
            .into_iter()
            .map(|p| FieldSchema {
                name: p.name.into(),
                ty: FieldType::Int {
                    min: Some(p.min),
                    max: Some(p.max),
                },
                default: Some(p.value.into()),
                description: String::new(),
                ui: None,
            })
            .collect(),
        version: 1,
        margin: 0,
        cacheable: false,
    }
}
