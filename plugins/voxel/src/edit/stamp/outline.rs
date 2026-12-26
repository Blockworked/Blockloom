//! A single disposable wire mesh. It never contributes terrain, bodies or picks.
use super::*;
use crate::{ColliderKind, MeshData, terrain_effect};

const NAME: &str = "tools/stamp";

pub(crate) struct Outline {
    generation: u64,
    revision: u64,
    epoch: u64,
    anchors: Vec<Cell>,
}

pub(super) struct Mark {
    pub clear: bool,
    pub destructive: bool,
}

impl World {
    pub(crate) fn stamp_outdated(&self) -> bool {
        self.stamp_outline.as_ref().is_some_and(|o| {
            o.generation != self.lod_generation
                || o.revision != self.grid.revision()
                || o.epoch != self.coverage.epoch
                || o.anchors.iter().any(|&at| !self.grid.resident_at(at))
        })
    }

    pub(crate) fn hide_stamp(&mut self) -> Option<Value> {
        self.stamp_outline
            .take()
            .map(|_| json!({"effect":"remove_mesh","name":NAME}))
    }

    pub(super) fn show_stamp(
        &mut self,
        preview: Value,
        read: impl FnOnce(&str) -> Result<String, String>,
    ) -> Value {
        if preview == "" {
            let effects: Vec<_> = self.hide_stamp().into_iter().collect();
            return json!({"status":"hidden","effects":effects});
        }
        let draw = recheck(self, preview, read).and_then(|p| {
            let blocked = p.blocked.is_some();
            let mesh = outline(self, &p.marks, blocked);
            mesh.check().map_err(Failure::invalid)?;
            let mut pages = BTreeMap::new();
            for &cell in p.marks.keys() {
                pages.insert(cell.map(|v| v.div_euclid(grid::SECTION)), cell);
            }
            self.stamp_outline = Some(Outline {
                generation: self.lod_generation,
                revision: self.grid.revision(),
                epoch: self.coverage.epoch,
                anchors: pages.into_values().collect(),
            });
            Ok(
                json!({"status":p.report["status"],"counts":p.report["counts"],
                "effects":[terrain_effect(&mesh,false)]}),
            )
        });
        draw.unwrap_or_else(|failure| {
            let mut result = failure.report();
            let effects: Vec<_> = self.hide_stamp().into_iter().collect();
            result["effects"] = json!(effects);
            result
        })
    }
}

fn outline(world: &World, marks: &BTreeMap<Cell, Mark>, blocked: bool) -> MeshData {
    let base = *marks.keys().next().expect("stamp contains a write");
    let mut mesh = MeshData {
        name: NAME.into(),
        positions: Vec::new(),
        normals: Vec::new(),
        colors: Vec::new(),
        indices: Vec::new(),
        origin: [0, 1, 2].map(|a| world.origin[a] + base[a] as f32 * world.voxel),
        emission: Some([0.09; 3]),
        roughness: 1.,
        transition_ms: 0,
        collider: false,
        collider_kind: ColliderKind::Trimesh,
        collider_boxes: Vec::new(),
        member: None,
        blend: Default::default(),
        texture_layers: Vec::new(),
        layers: Vec::new(),
        gpu: None,
        uvs: Vec::new(),
        texture: None,
        body: None,
        cull_cell: None,
    };
    for (&at, mark) in marks {
        let color = match (mark.destructive, blocked, mark.clear) {
            (true, true, _) => [1., 0.045, 0.09, 1.],
            (true, false, _) => [1., 0.43, 0.02, 1.],
            (_, _, true) => [0.23, 0.51, 1., 1.],
            _ => [0.065, 1., 0.56, 1.],
        };
        for axis in 0..3 {
            for side in [-1_i32, 1] {
                let mut far = at;
                if let Some(n) = at[axis].checked_add(side) {
                    far[axis] = n;
                    if marks.contains_key(&far) {
                        continue;
                    }
                }
                let sign = side as f32;
                let mut normal = [0.; 3];
                normal[axis] = sign;
                let mut strip = |points: [[f32; 2]; 4]| {
                    let i = (mesh.positions.len() / 3) as u32;
                    for [x, y] in points {
                        let mut p = [0, 1, 2].map(|a| (at[a] - base[a]) as f32 + 0.5);
                        p[axis] += sign * 0.509;
                        p[(axis + 1) % 3] += sign * x;
                        p[(axis + 2) % 3] += y;
                        mesh.positions.extend(p.map(|v| v * world.voxel));
                        mesh.normals.extend(normal);
                        mesh.colors.extend(color);
                    }
                    mesh.indices.extend([i, i + 1, i + 2, i, i + 2, i + 3]);
                };
                for turn in 0..4 {
                    let mut frame = [[-0.46, -0.46], [0.46, -0.46], [0.41, -0.41], [-0.41, -0.41]];
                    for _ in 0..turn {
                        frame = frame.map(|[x, y]| [-y, x]);
                    }
                    strip(frame);
                }
                // Minus means clear. A diagonal flags replacement, a cross blocks it.
                if mark.clear {
                    strip([
                        [-0.27, -0.036],
                        [0.27, -0.036],
                        [0.27, 0.036],
                        [-0.27, 0.036],
                    ]);
                }
                if mark.destructive {
                    let slash = [[-0.32, -0.27], [-0.27, -0.32], [0.32, 0.27], [0.27, 0.32]];
                    strip(slash);
                    if blocked {
                        strip(slash.map(|[x, y]| [-y, x]));
                    }
                }
            }
        }
    }
    mesh
}
