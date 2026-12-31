use super::{Cut, EPS, mesh::sphere};
use crate::space::{Result, Shape, Solid, Space};
use glam::{DVec3, DVec4};
use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct Pick {
    pub object: String,
    pub point: DVec4,
    pub local: DVec4,
    pub distance: f64,
    pub sides: u8,
    pub uv: [f64; 2],
}

impl Pick {
    pub(crate) fn label(&self) -> String {
        let cm = self
            .point
            .to_array()
            .map(|n| ((n * 100.).round() / 100. + 0.).to_string());
        format!("{}  ({}) cm", self.object, cm.join(", "))
    }
}

impl Solid {
    // A submitted f32 vertex can extend beyond the analytic surface.
    // Pad for vertex, scale and translation rounding only to find candidates.
    fn pick_bounds(self) -> Self {
        let scale = self.pose.at.truncate().abs().max_element() + self.shape.radius();
        let slack = scale * 8. * f32::EPSILON as f64 + EPS;
        let shape = match self.shape {
            Shape::Ball { radius } => Shape::Ball {
                radius: radius + slack,
            },
            Shape::Box { half } => Shape::Box { half: half + slack },
        };
        Self { shape, ..self }
    }

    // Only a unique, front-facing entry counts. A ray starting inside
    // sees a rear surface, never a synthetic editable cap.
    fn ray(self, origin: DVec4, dir: DVec4) -> Option<(f64, f64)> {
        let p = self.pose.inverse().point(origin);
        let d = self.pose.basis.transpose() * dir;
        match self.shape {
            Shape::Box { half } => {
                let (mut near, mut far) = (f64::NEG_INFINITY, f64::INFINITY);
                for i in 0..4 {
                    if d[i].abs() < 1e-12 {
                        if p[i].abs() > half[i] + EPS {
                            return None;
                        }
                    } else {
                        let a = (-half[i] - p[i]) / d[i];
                        let b = (half[i] - p[i]) / d[i];
                        near = near.max(a.min(b));
                        far = far.min(a.max(b));
                    }
                }
                (near <= far).then_some((near, far))
            }
            Shape::Ball { radius } => {
                let t = -p.dot(d);
                let disc = radius * radius - (p + t * d).length_squared();
                (disc >= 0.).then(|| (t - disc.sqrt(), t + disc.sqrt()))
            }
        }
    }
}

// Check the same f32 faces submitted for drawing. Near silhouettes the
// analytic sphere may be slightly larger than its display tessellation.
fn drawn_depth(cut: &Cut, origin: DVec3, dir: DVec3, instanced: bool) -> Option<f64> {
    let mut best = f64::INFINITY;
    let mut test = |p: DVec3, q: DVec3, r: DVec3| {
        let [a, b, c] = [p, q, r].map(|v| (v * 0.01).as_vec3().as_dvec3() * 100.);
        let (e, f) = (b - a, c - a);
        let h = dir.cross(f);
        let det = e.dot(h);
        if det <= 1e-12 {
            return;
        }
        let s = origin - a;
        let u = s.dot(h) / det;
        if !(-EPS..=1. + EPS).contains(&u) {
            return;
        }
        let m = s.cross(e);
        let v = dir.dot(m) / det;
        let depth = f.dot(m) / det;
        if v >= -EPS && u + v <= 1. + EPS && depth > 0. {
            best = best.min(depth);
        }
    };
    match cut {
        Cut::Polyhedron(faces) => {
            for face in faces {
                let p = &face.points;
                for pair in p[1..].windows(2) {
                    test(p[0], pair[0], pair[1]);
                }
            }
        }
        Cut::Sphere(c, r) => {
            let s = sphere();
            let p = |i: u32| {
                let n = s.points[i as usize];
                if instanced {
                    let center = (*c * 0.01).as_vec3();
                    (center + n.as_vec3() * (*r * 0.01) as f32).as_dvec3() * 100.
                } else {
                    *c + n * *r
                }
            };
            for &[a, b, d] in s.indices.as_chunks::<3>().0 {
                test(p(a), p(b), p(d));
            }
        }
        _ => {}
    }
    best.is_finite().then_some(best)
}

impl Space {
    pub fn pick(&self, ray: [f64; 7]) -> Result<Option<String>> {
        Ok(self.probe(ray)?.map(|hit| hit.object))
    }
    pub fn probe(&self, ray: [f64; 7]) -> Result<Option<Pick>> {
        let [x, y, z, dx, dy, dz, reach] = ray;
        let origin = DVec4::new(x * 100., y * 100., z * 100., self.slice);
        let direction = DVec4::new(dx, dy, dz, 0.);
        if !origin.is_finite()
            || origin.abs().max_element() > 1e7
            || !direction.is_normalized()
            || !(0.01..=10000.).contains(&reach)
        {
            return Err(
                "Invalid ray: use a nearby origin, unit direction and positive reach".into(),
            );
        }
        let dir = direction.normalize();
        let mut hits = vec![];
        let mut displayed = vec![];
        for leaf in self.leaves()? {
            let s = self.in_view(leaf.solid);
            let Some((start, end)) = s.pick_bounds().ray(origin, dir) else {
                continue;
            };
            if end < 0. || start > reach * 100. {
                continue;
            }
            let cut = s.cut(self.slice);
            if !cut.visible() {
                continue;
            }
            if let Some(depth) = drawn_depth(
                &cut,
                origin.truncate(),
                dir.truncate(),
                !self.textures.contains_key(&leaf.node.id),
            ) && depth <= reach * 100.
            {
                displayed.push((depth, &leaf.node.id));
            }
            if let Some((near, far)) = s.ray(origin, dir)
                && far >= 0.
                && near <= reach * 100.
            {
                hits.push((near, far, leaf.node, s));
            }
        }
        if hits.is_empty() && displayed.is_empty() {
            return Ok(None);
        }
        hits.sort_by(|a, b| a.0.total_cmp(&b.0));
        displayed.sort_by(|a, b| a.0.total_cmp(&b.0));
        let ambiguous =
            || "Ambiguous section: move the camera or select by ID in Four space".to_owned();
        let (t, end, node, s) = hits.first().ok_or_else(ambiguous)?;
        let &(drawn, displayed_id) = displayed.first().ok_or_else(ambiguous)?;
        let guard = (t.abs() * 1e-6).max(1e-4);
        if displayed_id != &node.id
            || *t <= guard
            || end - t <= guard
            || displayed
                .get(1)
                .is_some_and(|other| other.0 - drawn <= guard)
            || hits
                .get(1)
                .is_some_and(|other| other.0 - t.max(drawn) <= guard)
        {
            return Err(ambiguous());
        }
        let q = origin + dir * *t;
        let local = s.pose.inverse().point(q);
        let mut sides = 0u8;
        if let Shape::Box { half } = s.shape {
            for i in 0..4 {
                if (local[i].abs() - half[i]).abs() <= EPS
                    && s.pose.basis.col(i).truncate().length() > EPS
                {
                    sides |= 1 << (2 * i + usize::from(local[i] > 0.));
                }
            }
            if sides == 0 {
                return Err(ambiguous());
            }
        }
        let face = (sides != 0).then(|| sides.trailing_zeros() as usize);
        Ok(Some(Pick {
            object: node.id.clone(),
            point: self.frame.point(q),
            local,
            distance: *t,
            sides,
            uv: node.surface.uv(local, face),
        }))
    }
}
