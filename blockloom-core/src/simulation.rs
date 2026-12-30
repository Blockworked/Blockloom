//! Closed, visual-only simulations. Node IDs name immutable buffer versions.
//! Delay is the only way to read an earlier step. No graph port emits game effects.

mod compiler;
mod reference;
mod shader;

use blockloom_plugin_api::compute::LoadoutKernel;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

pub const VERSION: u32 = 1;
pub const MAX_NODES: usize = 32;
pub const MAX_SIDE: u32 = 256;
pub const MAX_PARTICLES: u32 = 65_536;
const GROUP: u32 = 64;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Graph {
    pub version: u32,
    #[serde(deserialize_with = "bounded::<_, _, MAX_NODES>")]
    pub nodes: Vec<Node>,
    pub output: u32,
    pub gpu: bool,
    pub fallback: Fallback,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Node {
    pub id: u32,
    pub op: Op,
    /// Source node IDs, ordered by input port. Zero is reserved for unfinished drafts.
    #[serde(deserialize_with = "bounded::<_, _, 2>")]
    pub inputs: Vec<u32>,
    pub position: [i32; 2],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", deny_unknown_fields)]
pub enum Op {
    /// Emits the initial value, then its input from the last accepted step.
    Delay {
        init: Init,
    },
    Seed {
        init: Init,
    },
    Terrain {
        width: u32,
        height: u32,
        seed: u32,
    },
    /// Four-neighbor gather with sealed edges and signed truncation toward zero.
    Diffuse {
        divisor: u32,
    },
    /// Drift in 1/65536 of a field per step, wrapping at its edges.
    Drift {
        dx: i32,
        dy: i32,
    },
    /// Move a grid by whole cells, wrapping at its edges.
    Flow {
        dx: i32,
        dy: i32,
    },
    /// Percentage of the second grid to mix into the first.
    Blend {
        weight: u32,
    },
    Terrace {
        levels: u32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", deny_unknown_fields)]
pub enum Init {
    Particles { count: u32, seed: u32 },
    Ink { width: u32, height: u32, seed: u32 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Fallback {
    Cpu,
    Hide,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Preset {
    Fireflies,
    Islands,
    Ink,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Shape {
    /// Stable slot order, low 16 bits X and high 16 bits Y.
    Particles { count: u32 },
    /// Row-major scalar values in 0..=65535.
    Grid { width: u32, height: u32 },
}

impl Shape {
    pub fn words(self) -> u32 {
        match self {
            Self::Particles { count } => count,
            Self::Grid { width, height } => width.saturating_mul(height),
        }
    }
}

impl Init {
    pub fn shape(self) -> Shape {
        match self {
            Self::Particles { count, .. } => Shape::Particles { count },
            Self::Ink { width, height, .. } => Shape::Grid { width, height },
        }
    }
}

impl Op {
    pub fn label(self) -> &'static str {
        match self {
            Self::Delay { .. } => "Delay",
            Self::Seed { .. } => "Seed",
            Self::Terrain { .. } => "Terrain",
            Self::Diffuse { .. } => "Diffuse",
            Self::Drift { .. } => "Drift",
            Self::Blend { .. } => "Blend",
            Self::Flow { .. } => "Flow",
            Self::Terrace { .. } => "Terrace",
        }
    }

    pub fn arity(self) -> usize {
        match self {
            Self::Seed { .. } | Self::Terrain { .. } => 0,
            Self::Blend { .. } => 2,
            _ => 1,
        }
    }
}

impl Graph {
    pub fn preset(preset: Preset) -> Self {
        let node = |id, op, inputs| Node {
            id,
            op,
            inputs,
            position: [
                32 + 230 * (id as i32 - 1),
                if id == 2 && preset != Preset::Islands {
                    211
                } else {
                    56
                },
            ],
        };
        let nodes = match preset {
            Preset::Fireflies => vec![
                node(
                    1,
                    Op::Delay {
                        init: Init::Particles {
                            count: 256,
                            seed: 321,
                        },
                    },
                    vec![2],
                ),
                node(2, Op::Drift { dx: 37, dy: 22 }, vec![1]),
            ],
            Preset::Islands => vec![
                node(
                    1,
                    Op::Terrain {
                        width: 160,
                        height: 90,
                        seed: 71,
                    },
                    vec![],
                ),
                node(2, Op::Diffuse { divisor: 5 }, vec![1]),
                node(3, Op::Terrace { levels: 12 }, vec![2]),
            ],
            Preset::Ink => vec![
                node(
                    1,
                    Op::Delay {
                        init: Init::Ink {
                            width: 96,
                            height: 54,
                            seed: 37,
                        },
                    },
                    vec![3],
                ),
                node(2, Op::Diffuse { divisor: 8 }, vec![1]),
                node(3, Op::Flow { dx: 1, dy: 0 }, vec![2]),
            ],
        };
        Self {
            version: VERSION,
            output: nodes.last().unwrap().id,
            nodes,
            gpu: true,
            fallback: Fallback::Cpu,
        }
    }
}

/// Only complete, understood graphs can enter a project or a player.
pub(crate) fn saved<'de, D: serde::Deserializer<'de>>(de: D) -> Result<Option<Graph>, D::Error> {
    let graph = Option::<Graph>::deserialize(de)?;
    if let Some(recipe) = &graph {
        recipe.validate().map_err(serde::de::Error::custom)?;
    }
    Ok(graph)
}

/// An immutable schedule shared by the CPU evaluator and the render world.
#[derive(Debug, Clone)]
pub struct Plan(Arc<Program>);

impl std::ops::Deref for Plan {
    type Target = Program;

    fn deref(&self) -> &Program {
        &self.0
    }
}

#[derive(Debug)]
pub struct Program {
    pub revision: String,
    pub gpu: bool,
    pub fallback: Fallback,
    pub shape: Shape,
    pub stages: Vec<Stage>,
    /// One buffer per node, no reuse across live versions.
    pub resources: Vec<Shape>,
    pub resource_ids: Vec<u32>,
    pub output: usize,
    /// Outlet first, then any other distinct inputs to Delay.
    pub readbacks: Vec<usize>,
    pub budget: Budget,
    seeds: Vec<(usize, Vec<u32>)>,
    history: Vec<Vec<u32>>,
    /// (previous version, input to retain) as resource indices.
    pub delays: Vec<(usize, usize)>,
    terrain: bool,
}

#[derive(Debug, Clone)]
pub struct Stage {
    pub node: u32,
    pub kernel: LoadoutKernel,
    /// Resource indices in binding order. The last binding is the output.
    pub inputs: Vec<usize>,
    pub output: usize,
    pub groups: [u32; 3],
    op: Op,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Budget {
    pub storage_bytes: u64,
    pub upload_bytes: u64,
    pub readback_bytes: u64,
    pub dispatches: u32,
    pub invocations: u64,
    /// Padded invocations weighted by the operator. No timing guarantee.
    pub work: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct State {
    revision: String,
    tick: u64,
    history: Vec<Vec<u32>>,
}

impl State {
    pub fn tick(&self) -> u64 {
        self.tick
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub output: Vec<u32>,
    pub next: State,
}

// Reject an oversized document before collecting the whole list.
fn bounded<'de, D, T, const MAX: usize>(de: D) -> Result<Vec<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    struct Limit<T, const MAX: usize>(std::marker::PhantomData<T>);
    impl<'de, T: Deserialize<'de>, const MAX: usize> serde::de::Visitor<'de> for Limit<T, MAX> {
        type Value = Vec<T>;

        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            write!(f, "at most {MAX} items")
        }

        fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<Vec<T>, A::Error> {
            let mut items = Vec::new();
            while let Some(value) = seq.next_element()? {
                if items.len() == MAX {
                    return Err(serde::de::Error::invalid_length(MAX + 1, &self));
                }
                items.push(value);
            }
            Ok(items)
        }
    }
    de.deserialize_seq(Limit::<T, MAX>(std::marker::PhantomData))
}

#[cfg(test)]
mod tests;
