// A W section lives in metres only after tessellation. Picks use the source in cm.
use crate::space::{Result, Shape, Solid, Space};
use glam::{DMat3, DVec3, DVec4};
use serde_json::{Value, json};
use std::f64::consts::{PI, TAU};

const EPS: f64 = 1e-7;

#[derive(Debug)]
pub struct Face {
    pub side: usize,
    pub normal: DVec3,
    pub points: Vec<DVec3>,
}

#[derive(Debug)]
pub enum Cut {
    Empty,
    Tip,
    Polyhedron(Vec<Face>),
    Sphere(DVec3, f64),
}

impl Cut {
    pub fn visible(&self) -> bool {
        matches!(self, Self::Polyhedron(_) | Self::Sphere(..))
    }
}

impl Solid {
    pub fn cut(self, w: f64) -> Cut {
        let offset = w - self.pose.at.w;
        let center = self.pose.at.truncate();
        if offset.abs() > self.support(DVec4::W) {
            return Cut::Empty;
        }
        let half = match self.shape {
            Shape::Ball { radius } => {
                let r = (radius * radius - offset * offset).sqrt();
                return if r <= EPS {
                    Cut::Tip
                } else {
                    Cut::Sphere(center, r)
                };
            }
            Shape::Box { half } => half,
        };
        // Restrict the eight supporting half spaces to W=w. Duplicate
        // planes coincide at critical cuts and contribute just one face.
        let mut planes: Vec<(usize, DVec3, f64)> = vec![];
        for side in 0..8 {
            let n = self.pose.basis.col(side / 2) * if side % 2 == 0 { -1. } else { 1. };
            let length = n.truncate().length();
            let h = half[side / 2] - n.w * offset;
            if length < 1e-12 {
                if h < -EPS {
                    return Cut::Empty;
                }
                continue;
            }
            let (v, d) = (n.truncate() / length, h / length);
            if !planes
                .iter()
                .any(|(_, q, k)| q.abs_diff_eq(v, 1e-12) && (k - d).abs() < EPS)
            {
                planes.push((side, v, d));
            }
        }
        let mut vertices: Vec<DVec3> = vec![];
        for (i, &(_, a, x)) in planes.iter().enumerate() {
            for (j, &(_, b, y)) in planes.iter().enumerate().skip(i + 1) {
                for &(_, c, z) in &planes[j + 1..] {
                    let m = DMat3::from_cols(a, b, c).transpose();
                    if m.determinant().abs() < 1e-12 {
                        continue;
                    }
                    let p = m.inverse() * DVec3::new(x, y, z);
                    if planes.iter().all(|(_, n, d)| n.dot(p) <= d + EPS)
                        && !vertices.iter().any(|q| q.abs_diff_eq(p, EPS))
                    {
                        vertices.push(p);
                    }
                }
            }
        }
        let mut faces = Vec::new();
        for (side, n, d) in planes {
            let mut points: Vec<_> = vertices
                .iter()
                .copied()
                .filter(|p| (n.dot(*p) - d).abs() < EPS)
                .collect();
            if points.len() < 3 {
                continue;
            }
            if vertices.iter().all(|p| (n.dot(*p) - d).abs() < EPS) {
                return Cut::Tip;
            }
            let middle = points.iter().copied().sum::<DVec3>() / points.len() as f64;
            let u = n.any_orthonormal_vector();
            let v = n.cross(u);
            let angle = |p: DVec3| (p - middle).dot(v).atan2((p - middle).dot(u));
            points.sort_by(|a, b| angle(*a).total_cmp(&angle(*b)));
            for p in &mut points {
                *p += center;
            }
            faces.push(Face {
                side,
                normal: n,
                points,
            });
        }
        if faces.len() < 4 {
            Cut::Tip
        } else {
            Cut::Polyhedron(faces)
        }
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
                        if p[i].abs() > half[i] {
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

impl Space {
    pub fn pick(&self, ray: [f64; 7]) -> Result<Option<String>> {
        let [x, y, z, dx, dy, dz, reach] = ray;
        let origin = DVec4::new(x * 100., y * 100., z * 100., self.slice);
        let dir = DVec4::new(dx, dy, dz, 0.);
        if !origin.is_finite() || !dir.is_normalized() || !(0.01..=10000.).contains(&reach) {
            return Err("Invalid ray: use a unit direction and positive reach".into());
        }
        let mut hits = vec![];
        for leaf in self.leaves()? {
            if let Some((near, far)) = leaf.solid.ray(origin, dir.normalize())
                && far >= 0.
                && near <= reach * 100.
                && leaf.solid.cut(self.slice).visible()
            {
                hits.push((near, far, &leaf.node.id));
            }
        }
        hits.sort_by(|a, b| a.0.total_cmp(&b.0));
        let Some(&(t, end, id)) = hits.first() else {
            return Ok(None);
        };
        if t <= EPS || end - t <= EPS || hits.get(1).is_some_and(|h| h.0 - t <= EPS) {
            return Err("Ambiguous section: move the camera or select by ID in Four space".into());
        }
        Ok(Some(id.clone()))
    }
}

#[derive(Default)]
pub struct Mesh {
    positions: Vec<f32>,
    normals: Vec<f32>,
    colors: Vec<f32>,
    indices: Vec<u32>,
}

impl Mesh {
    fn face(&mut self, pts: &[DVec3], n: DVec3, color: [f32; 3]) {
        let base = (self.positions.len() / 3) as u32;
        for p in pts {
            self.positions.extend((*p * 0.01).as_vec3().to_array());
            self.normals.extend(n.as_vec3().to_array());
            self.colors.extend(color);
            self.colors.push(1.);
        }
        for i in 2..pts.len() as u32 {
            self.indices.extend([base, base + i - 1, base + i]);
        }
    }

    fn rod(&mut self, a: DVec3, b: DVec3, color: [f32; 3]) {
        if a.distance(b) < EPS {
            return;
        }
        let d = (b - a).normalize();
        let u = d.any_orthonormal_vector();
        let v = d.cross(u);
        for n in [u, v, -u, -v] {
            let s = d.cross(n);
            let (p, q) = ((n - s) * 0.7, (n + s) * 0.7);
            self.face(&[a + p, a + q, b + q, b + p], n, color);
        }
    }

    fn ghost(&mut self, s: Solid, color: [f32; 3]) {
        let c = s.pose.at.truncate();
        match s.shape {
            Shape::Box { half } => {
                let point = |i: usize| {
                    let mut p = half;
                    for j in 0..4 {
                        if i & (1 << j) == 0 {
                            p[j] *= -1.;
                        }
                    }
                    s.pose.point(p).truncate()
                };
                for i in 0..16 {
                    for j in 0..4 {
                        if i & (1 << j) == 0 {
                            self.rod(point(i), point(i | (1 << j)), color);
                        }
                    }
                }
            }
            Shape::Ball { radius } => {
                for (u, v) in [
                    (DVec3::X, DVec3::Y),
                    (DVec3::Y, DVec3::Z),
                    (DVec3::Z, DVec3::X),
                ] {
                    let point = |i| {
                        let (s, c0) = (TAU * i as f64 / 24.).sin_cos();
                        c + radius * (u * c0 + v * s)
                    };
                    for i in 0..24 {
                        self.rod(point(i), point(i + 1), color);
                    }
                }
            }
        }
    }

    pub fn draw(&mut self, solid: Solid, w: f64, color: [f32; 3], hints: bool) {
        match solid.cut(w) {
            Cut::Polyhedron(faces) => {
                for face in faces {
                    self.face(&face.points, face.normal, color);
                }
            }
            Cut::Sphere(center, r) => {
                let point = |i, j| {
                    let (s, c) = (TAU * i as f64 / 20.).sin_cos();
                    let (h, f) = (PI * (j as f64 / 10. - 0.5)).sin_cos();
                    DVec3::new(f * c, h, f * s)
                };
                for j in 0..10 {
                    for i in 0..20 {
                        let base = (self.positions.len() / 3) as u32;
                        for n in [
                            point(i, j),
                            point(i, j + 1),
                            point(i + 1, j + 1),
                            point(i + 1, j),
                        ] {
                            self.positions
                                .extend(((center + r * n) * 0.01).as_vec3().to_array());
                            self.normals.extend(n.as_vec3().to_array());
                            self.colors.extend(color);
                            self.colors.push(1.);
                        }
                        if j < 9 {
                            self.indices.extend([base, base + 1, base + 2]);
                        }
                        if j > 0 {
                            self.indices.extend([base, base + 2, base + 3]);
                        }
                    }
                }
            }
            _ if hints => self.ghost(solid, [0.42, 0.62, 1.]),
            _ => {}
        }
    }

    pub fn triangles(&self) -> usize {
        self.indices.len() / 3
    }

    pub fn effect(self, name: &str) -> Value {
        if self.positions.is_empty() {
            return json!({"effect":"remove_mesh","name":name});
        }
        json!({"effect":"mesh","name":name,"positions":self.positions,"normals":self.normals,
            "colors":self.colors,"indices":self.indices,"roughness":0.65,"collider":false})
    }
}
