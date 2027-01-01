//! Voxelize locally on a fixed lattice. No runtime plugin is implied by this mesh.
use super::*;
const CELL: f32 = 3.125;
impl Form<'_> {
    pub fn grid(&self) -> Result<Mesh, String> {
        let mut solid = BTreeMap::new();
        let index = |p: Vec3| (p / CELL).floor().as_ivec3().to_array();
        let mut remaining = 750_000;
        for l in &self.strips {
            let [x0, y0, z0] = index(l.min);
            let [x1, y1, z1] = index(l.max);
            for x in x0..=x1 {
                for y in y0..=y1 {
                    remaining -= 1;
                    if remaining <= 0 {
                        return Err("Lattice too large: reduce the part bounds".into());
                    }
                    let xy = (Vec2::new(x as f32, y as f32) + 0.5) * CELL;
                    let Some((a, b)) = l.cap(xy) else { continue };
                    let ink = bytes(self.sample(l, xy, false));
                    for z in z0..=z1 {
                        remaining -= 1;
                        if remaining <= 0 {
                            return Err("Lattice too large: reduce the part bounds".into());
                        }
                        let w = (z as f32 + 0.5) * CELL;
                        if a <= w && w <= b {
                            solid.insert([x as i16, y as i16, z as i16], (ink, l.region));
                        }
                    }
                }
            }
        }
        if solid.is_empty() || solid.len() > 48_000 {
            return Err(
                "Empty or oversized lattice: cover 1 to 48000 cell centres at 3.125 cm pitch"
                    .into(),
            );
        }
        let mut mesh = Mesh {
            cells: solid.keys().copied().collect(),
            ..Default::default()
        };
        let axes = [Vec3::X, Vec3::Y, Vec3::Z];
        // Cull interior faces, including the boundaries between overlapping materials.
        for (&key, &(ink, region)) in &solid {
            for axis in 0..3 {
                for dir in [-1, 1] {
                    let mut side = key;
                    side[axis] += dir;
                    if solid.contains_key(&side) {
                        continue;
                    }
                    let n = axes[axis] * dir as f32;
                    let u = axes[(axis + 1) % 3] * (dir as f32 * 0.5 * CELL);
                    let v = axes[(axis + 2) % 3] * (0.5 * CELL);
                    let p = (Vec3::from_array(key.map(f32::from)) + 0.5 + 0.5 * n) * CELL;
                    let i = mesh.vertices.len() as u32;
                    if i >= 240_000 {
                        return Err("Too many exposed cells: simplify the contour".into());
                    }
                    for pos in [p - u - v, p + u - v, p + u + v, p - u + v] {
                        mesh.vertex(pos, n, Vec2::ZERO, ink);
                    }
                    mesh.face(region, [i, i + 1, i + 2]);
                    mesh.face(region, [i, i + 2, i + 3]);
                }
            }
        }
        Ok(mesh)
    }
}
