use super::*;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

const MIB: u64 = 1 << 20;
const MAX_READS: usize = 4;

// No generated code or backing buffers until every node and dependency checks out.
#[derive(Default)]
struct Schedule {
    ordered: Vec<Node>,
    slots: BTreeMap<u32, usize>,
    resources: Vec<Shape>,
    delays: Vec<(usize, usize)>,
    readbacks: Vec<usize>,
    budget: Budget,
}

impl Graph {
    pub fn validate(&self) -> Result<(), String> {
        self.schedule().map(drop)
    }

    pub fn compile(&self) -> Result<Plan, String> {
        let Schedule {
            ordered,
            slots,
            resources,
            delays,
            readbacks,
            budget,
        } = self.schedule()?;
        let output = slots[&self.output];
        let mut stages = Vec::new();
        let mut seeds = Vec::new();
        let mut history = Vec::new();
        let mut hash = Sha256::new();
        hash.update(b"blockloom.simulation.u32.v1\0");
        // Canvas positions and document ordering don't change an executable.
        let identity = (self.version, self.output, self.gpu, self.fallback);
        hash.update(serde_json::to_vec(&identity).map_err(|e| e.to_string())?);
        for (slot, node) in ordered.iter().enumerate() {
            let identity = (node.id, node.op, &node.inputs);
            hash.update(serde_json::to_vec(&identity).map_err(|e| e.to_string())?);
            match node.op {
                Op::Seed { init } | Op::Delay { init } => {
                    let values = init.values();
                    // The initial snapshot is part of the recipe, including its generator.
                    for value in &values {
                        hash.update(value.to_le_bytes());
                    }
                    if matches!(node.op, Op::Delay { .. }) {
                        history.push(values);
                    } else {
                        seeds.push((slot, values));
                    }
                }
                op => {
                    let shape = resources[slot];
                    let kernel = shader::kernel(node, shape)
                        .map_err(|msg| format!("Node {} ({}): {msg}", node.id, op.label()))?;
                    hash.update(serde_json::to_vec(&kernel).map_err(|e| e.to_string())?);
                    stages.push(Stage {
                        node: node.id,
                        op,
                        kernel,
                        inputs: node.inputs.iter().map(|id| slots[id]).collect(),
                        output: slot,
                        groups: [shape.words().div_ceil(GROUP), 1, 1],
                    });
                }
            }
        }
        Ok(Plan(Arc::new(Program {
            revision: format!("{:x}", hash.finalize()),
            shape: resources[output],
            stages,
            resources,
            output,
            readbacks,
            budget,
            seeds,
            history,
            delays,
            gpu: self.gpu,
            fallback: self.fallback,
            resource_ids: ordered.iter().map(|n| n.id).collect(),
            terrain: ordered.iter().any(|n| matches!(n.op, Op::Terrain { .. })),
        })))
    }

    fn schedule(&self) -> Result<Schedule, String> {
        if self.version != VERSION {
            return Err(format!(
                "Unknown simulation version {}: open it with a compatible editor",
                self.version
            ));
        }
        if self.nodes.is_empty() || self.nodes.len() > MAX_NODES {
            return Err(format!(
                "Invalid simulation size: use 1 to {MAX_NODES} nodes"
            ));
        }
        let mut pending = BTreeMap::new();
        for node in &self.nodes {
            let id = node.id;
            if id == 0 || pending.insert(id, node).is_some() {
                return Err(format!(
                    "Invalid node ID {id}: use a unique positive number"
                ));
            }
            if node.position.iter().any(|n| n.unsigned_abs() > 1_000_000) {
                return Err(format!(
                    "Node {id} is outside the canvas: move it closer to the origin"
                ));
            }
            let ports = node.op.arity();
            if node.inputs.len() != ports {
                return Err(format!(
                    "Node {id} ({}): connect exactly {ports} inputs",
                    node.op.label()
                ));
            }
            node.op
                .validate()
                .map_err(|e| format!("Node {id} ({}): {e}", node.op.label()))?;
        }
        if !pending.contains_key(&self.output) {
            return Err("Missing simulation output: select an existing node".to_owned());
        }
        for node in &self.nodes {
            for (port, id) in node.inputs.iter().enumerate() {
                if !pending.contains_key(id) {
                    return Err(format!(
                        "Node {} reads missing node {id}: connect input {}",
                        node.id,
                        port + 1
                    ));
                }
            }
        }
        // Reachability includes temporal dependencies, unlike within-step ordering.
        let mut reachable = BTreeSet::new();
        let mut stack = vec![self.output];
        while let Some(id) = stack.pop() {
            if reachable.insert(id) {
                stack.extend(&pending[&id].inputs);
            }
        }
        if let Some(id) = pending.keys().find(|id| !reachable.contains(*id)) {
            return Err(format!(
                "Node {id} is unused: connect it to the output or remove it"
            ));
        }
        let mut schedule = Schedule::default();
        while !pending.is_empty() {
            let Some((&id, &node)) = pending.iter().find(|(_, node)| {
                matches!(node.op, Op::Delay { .. })
                    || node
                        .inputs
                        .iter()
                        .all(|input| schedule.slots.contains_key(input))
            }) else {
                return Err(format!(
                    "Cycle before node {}: insert a Delay with an initial value",
                    pending.keys().next().unwrap()
                ));
            };
            let shape = schedule.shape(node)?;
            schedule.budget.add(node.op, shape)?;
            schedule.slots.insert(id, schedule.ordered.len());
            schedule.resources.push(shape);
            schedule.ordered.push(node.clone());
            pending.remove(&id);
        }
        schedule.readbacks.push(schedule.slots[&self.output]);
        for (slot, node) in schedule.ordered.iter().enumerate() {
            if let Op::Delay { .. } = node.op {
                let source = schedule.slots[&node.inputs[0]];
                if schedule.resources[source] != schedule.resources[slot] {
                    return Err(format!(
                        "Node {} (Delay): match the initial type and size to node {}",
                        node.id, node.inputs[0]
                    ));
                }
                schedule.delays.push((slot, source));
                if !schedule.readbacks.contains(&source) {
                    schedule.readbacks.push(source);
                }
            }
        }
        if schedule.budget.dispatches == 0 {
            return Err("Simulation has no operation: add a Drift, Flow, Terrain, Diffuse, Blend or Terrace node".into());
        }
        if schedule.readbacks.len() > MAX_READS {
            return Err(format!(
                "Too many outputs: use at most {MAX_READS} distinct buffers for Delay inputs and the display"
            ));
        }
        schedule.budget.readback_bytes = schedule
            .readbacks
            .iter()
            .map(|&slot| u64::from(schedule.resources[slot].words()) * 4)
            .sum();
        if schedule.budget.readback_bytes > MIB {
            return Err(
                "Simulation reads more than 1 MiB: reduce the grid or particle count".into(),
            );
        }
        Ok(schedule)
    }
}

impl Schedule {
    fn shape(&self, node: &Node) -> Result<Shape, String> {
        match node.op {
            Op::Seed { init } | Op::Delay { init } => Ok(init.shape()),
            Op::Terrain { width, height, .. } => Ok(Shape::Grid { width, height }),
            op => {
                let shape = self.resources[self.slots[&node.inputs[0]]];
                let particles = matches!(op, Op::Drift { .. });
                if matches!(shape, Shape::Particles { .. }) != particles {
                    let kind = if particles { "particles" } else { "a grid" };
                    return Err(format!(
                        "Node {} ({}): connect {kind} to input 1",
                        node.id,
                        op.label()
                    ));
                }
                if let Some(second) = node.inputs.get(1)
                    && self.resources[self.slots[second]] != shape
                {
                    return Err(format!(
                        "Node {} (Blend): connect two grids with matching width and height",
                        node.id
                    ));
                }
                Ok(shape)
            }
        }
    }
}

impl Op {
    fn validate(self) -> Result<(), String> {
        match self {
            Self::Delay { init } | Self::Seed { init } => init.shape().validate(),
            Self::Terrain { width, height, .. } => Shape::Grid { width, height }.validate(),
            Self::Diffuse { divisor } if !(4..=256).contains(&divisor) => {
                Err("set the divisor to 4 through 256".into())
            }
            Self::Drift { dx, dy } if i16::try_from(dx).is_err() || i16::try_from(dy).is_err() => {
                Err("set both drift amounts to -32768 through 32767".into())
            }
            Self::Flow { dx, dy }
                if dx.unsigned_abs() > MAX_SIDE || dy.unsigned_abs() > MAX_SIDE =>
            {
                Err("use -256 to 256 cells of flow per axis".into())
            }
            Self::Blend { weight } if weight > 100 => Err("use a weight from 0 to 100".into()),
            Self::Terrace { levels } if !(2..=256).contains(&levels) => {
                Err("use 2 to 256 levels".into())
            }
            _ => Ok(()),
        }
    }
}

impl Shape {
    fn validate(self) -> Result<(), String> {
        match self {
            Self::Particles { count } if !(1..=MAX_PARTICLES).contains(&count) => {
                Err(format!("choose 1 to {MAX_PARTICLES} particles"))
            }
            Self::Grid { width, height }
                if !(1..=MAX_SIDE).contains(&width) || !(1..=MAX_SIDE).contains(&height) =>
            {
                Err(format!("use 1 to {MAX_SIDE} cells on each axis"))
            }
            _ => Ok(()),
        }
    }
}

impl Budget {
    fn add(&mut self, op: Op, shape: Shape) -> Result<(), String> {
        // Shape and graph caps bound every sum by 32 * 65536 * 256.
        let words = u64::from(shape.words());
        self.storage_bytes += (words * 4).next_multiple_of(16);
        let weight = match op {
            Op::Seed { .. } | Op::Delay { .. } => 0,
            Op::Blend { .. } | Op::Terrace { .. } => 8,
            Op::Drift { .. } | Op::Flow { .. } => 32,
            Op::Diffuse { .. } => 48,
            Op::Terrain { .. } => 256,
        };
        if weight == 0 {
            self.upload_bytes += words * 4;
        } else {
            let threads = words.next_multiple_of(u64::from(GROUP));
            self.dispatches += 1;
            self.invocations += threads;
            self.work += weight * threads;
        }
        if self.storage_bytes > 4 * MIB || self.upload_bytes > MIB {
            return Err("Simulation exceeds 4 MiB storage or 1 MiB upload: reduce dimensions or source count".into());
        }
        if self.invocations > (1 << 20) || self.work > (1 << 25) {
            return Err(
                "Simulation exceeds the step budget: use fewer stages or smaller buffers".into(),
            );
        }
        Ok(())
    }
}
