//! Check every possible occluder up to the selected surface.
use super::{Cell, TILE, Value, World, json};

#[derive(Default)]
pub(super) struct Path {
    tiles: Vec<(Cell, f32)>,
    bodies: Vec<(u64, f32)>,
}

impl Path {
    pub(super) fn visit(&mut self, cell: Cell, distance: f32) {
        let tile = cell.map(|x| x.div_euclid(TILE));
        if !self.tiles.iter().rev().any(|(prev, _)| *prev == tile) {
            self.tiles.push((tile, distance));
        }
    }

    pub(super) fn body(&mut self, id: u64, distance: f32) {
        self.bodies.push((id, distance));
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
        for (at, _) in self
            .tiles
            .into_iter()
            .take_while(|(_, d)| owner.is_none() || *d <= limit)
        {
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
