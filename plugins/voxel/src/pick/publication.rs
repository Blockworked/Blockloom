//! Check every possible occluder up to the selected surface.
use super::{Assembly, Cell, TILE, Value, World, json};

fn tile(cell: Cell) -> Cell {
    cell.map(|x| x.div_euclid(TILE))
}

#[derive(Default)]
pub(super) struct Path {
    cells: Vec<(Cell, f32)>,
    bodies: Vec<(u64, f32)>,
}

impl Path {
    pub(super) fn visit(&mut self, cell: Cell, distance: f32, display: bool) {
        // Uploads cover the entire tile. Fixed collision can cover individual cells.
        if !display
            || !self
                .cells
                .iter()
                .rev()
                .any(|(prev, _)| tile(*prev) == tile(cell))
        {
            self.cells.push((cell, distance));
        }
    }

    pub(super) fn body(&mut self, id: u64, distance: f32) {
        self.bodies.push((id, distance));
    }

    pub(super) fn pending(
        self,
        world: &mut World,
        owner: Option<u64>,
        limit: f32,
        read: &mut impl FnMut(&Value) -> Option<Value>,
    ) -> Option<Value> {
        let end = if owner.is_some() {
            self.cells.partition_point(|(_, d)| *d <= limit)
        } else {
            self.cells.len()
        };
        // A fluid surface also checks the cell above, sometimes in a different tile.
        let mut requested = std::collections::BTreeSet::new();
        for group in self.cells[..end].chunk_by(|a, b| tile(a.0) == tile(b.0)) {
            let at = tile(group[0].0);
            let crossed = group.iter().map(|&(cell, _)| (cell, cell));
            if let Some((cell, _)) = world.coverage.pending(at, crossed, &mut |q| {
                if requested.insert(at) { read(q) } else { None }
            }) {
                return Some(json!({"status":"not_ready","hit":false,"distance":-1.,
                    "cell":cell,"tile":at,"collision_ready":false,"collision":world.coverage.status(at)}));
            }
        }
        for (id, d) in self.bodies {
            // The selected member supplies its own receipt alongside the hit.
            if owner == Some(id) || d > limit {
                continue;
            }
            let (ready, receipt) = world.fixed_member(&world.assemblies[&id], read);
            if !ready {
                return Some(json!({"status":"not_ready","hit":false,"distance":-1.,
                    "assembly":id,"collision_ready":false,"collision":receipt}));
            }
        }
        None
    }

    /// Arm all required uploads together. Report the first barrier or the last receipt.
    pub(super) fn check(
        self,
        world: &mut World,
        owner: Option<u64>,
        limit: f32,
        read: &mut impl FnMut(&Value) -> Option<Value>,
    ) -> Value {
        let mut fixed = true;
        let mut count = 0;
        let mut report = json!({"status":"ready"});
        let mut record = |proof: Value| {
            let installed = proof["fixed"] == true;
            if report["status"] == "ready" && (fixed || proof["status"] != "ready") {
                report = proof;
            }
            fixed &= installed;
            count += 1;
        };
        // A nested subcell ray can round a hit slightly before its outer cell.
        for (cell, _) in self
            .cells
            .into_iter()
            .take_while(|(_, d)| owner.is_none() || *d <= limit)
        {
            let at = tile(cell);
            let mut proof = world.inspect_display(at, read);
            proof["tile"] = json!(at);
            record(proof);
        }
        for (id, _) in self
            .bodies
            .into_iter()
            .filter(|(id, d)| owner == Some(*id) || *d <= limit)
        {
            let body = &world.assemblies[&id];
            let request = json!({"group":crate::assembly::name(id),"epoch":world.coverage.epoch,
                "incarnation":body.incarnation,"revision":body.shape_revision,"count":1,
                "display":{"count":1}});
            let mut proof = match read(&request) {
                Some(value) if world.coverage.epoch != 0 => crate::coverage::display(
                    &request,
                    &value,
                    body.installed(&request, &value, world.voxel),
                ),
                _ => json!({"status":"unavailable"}),
            };
            proof["assembly"] = json!(id);
            record(proof);
        }
        report["fixed"] = json!(fixed);
        report["groups"] = json!(count);
        report
    }
}

impl World {
    pub(super) fn fixed_member(
        &self,
        body: &Assembly,
        read: &mut impl FnMut(&Value) -> Option<Value>,
    ) -> (bool, Value) {
        let epoch = self.coverage.epoch;
        let request = json!({"group":crate::assembly::name(body.id),"epoch":epoch,"incarnation":body.incarnation,
            "revision":body.shape_revision,"count":1});
        let receipt = (epoch != 0)
            .then(|| read(&request))
            .flatten()
            .unwrap_or_default();
        (body.installed(&request, &receipt, self.voxel), receipt)
    }

    pub(crate) fn inspect_display(
        &mut self,
        at: Cell,
        read: &mut impl FnMut(&Value) -> Option<Value>,
    ) -> Value {
        if self.coverage.epoch == 0 {
            return json!({"status":"unavailable"});
        }
        if self.packed_terrain()
            || self.settings.gpu_meshing
            || self.surface != crate::Surface::Cubes
        {
            return json!({"status":"unsupported"});
        }
        self.coverage.inspect(at, read)
    }
}
