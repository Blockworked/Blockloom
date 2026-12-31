//! Independent opaque sections and translucent inspection geometry.
use super::{Cut, EPS};
use crate::space::{Shape, Solid, Surface};
use blockloom_plugin_api::packed::{f32s_to_string, u32s_to_string};
use glam::{DVec3, DVec4};
use serde_json::{Value, json};
use std::f64::consts::{PI, TAU};
use std::sync::OnceLock;

#[derive(Default)]
pub struct Mesh {
    positions: Vec<f32>,
    normals: Vec<f32>,
    colors: Vec<f32>,
    uvs: Vec<f32>,
    indices: Vec<u32>,
}

pub(super) struct UnitSphere {
    pub points: Vec<DVec3>,
    pub indices: Vec<u32>,
}

// Shared seam and one vertex at each pole. No UV seam is needed for
// affine source-space materials.
pub(super) fn sphere() -> &'static UnitSphere {
    static SPHERE: OnceLock<UnitSphere> = OnceLock::new();
    SPHERE.get_or_init(|| {
        const N: u32 = 48;
        const M: u32 = N / 2;
        let mut points = vec![-DVec3::Y];
        let mut indices = vec![];
        for j in 1..M {
            let (h, r) = (PI * (j as f64 / M as f64 - 0.5)).sin_cos();
            for i in 0..N {
                let (s, c) = (TAU * i as f64 / N as f64).sin_cos();
                points.push(DVec3::new(r * c, h, r * s));
            }
        }
        points.push(DVec3::Y);
        let index = |i: u32, j: u32| match j {
            0 => 0,
            M => points.len() as u32 - 1,
            _ => 1 + (j - 1) * N + i % N,
        };
        for j in 0..M {
            for i in 0..N {
                let (a, b, c, d) = (
                    index(i, j),
                    index(i, j + 1),
                    index(i + 1, j + 1),
                    index(i + 1, j),
                );
                if j + 1 < M {
                    indices.extend([a, b, c]);
                }
                if j != 0 {
                    indices.extend([a, c, d]);
                }
            }
        }
        UnitSphere { points, indices }
    })
}

impl Surface {
    /// An affine map on the source solid. U goes right, V goes down.
    /// A slice can intersect a stripe edge-on without changing UV axes.
    pub fn uv(&self, p: DVec4, side: Option<usize>) -> [f64; 2] {
        let (u, v) = match self.plane.as_str() {
            "XY" => (p.x, p.y),
            "XZ" => (p.x, p.z),
            "XW" => (p.x, p.w),
            "YZ" => (p.y, p.z),
            "YW" => (p.y, p.w),
            "ZW" => (p.z, p.w),
            _ => match side {
                Some(0) => (p.z, p.y),
                Some(1) => (-p.z, p.y),
                Some(2) => (p.x, p.z),
                Some(3) => (p.x, -p.z),
                Some(4) => (-p.x, p.y),
                Some(6) => (p.x, p.z),
                Some(7) => (-p.x, p.z),
                _ => (p.x, p.y),
            },
        };
        [0.5 + u / self.period, 0.5 - v / self.period]
    }
}

impl Mesh {
    pub fn triangles(&self) -> usize {
        self.indices.len() / 3
    }
    pub fn vertices(&self) -> usize {
        self.positions.len() / 3
    }
    fn vertex(&mut self, p: DVec3, n: DVec3, uv: [f64; 2], color: [f32; 4]) {
        self.positions.extend((p * 0.01).as_vec3().to_array());
        self.normals.extend(n.as_vec3().to_array());
        self.uvs.extend(uv.map(|x| x as f32));
        self.colors.extend(color);
    }
    pub fn section(
        &mut self,
        solid: Solid,
        offset: f64,
        cut: Cut,
        surface: &Surface,
        color: [f32; 3],
    ) {
        let [r, g, b] = color;
        let inverse = solid.pose.inverse();
        let uv = |p: DVec3, side| surface.uv(inverse.point(p.extend(offset)), side);
        match cut {
            Cut::Polyhedron(faces) => {
                for face in faces {
                    let base = self.vertices() as u32;
                    for &p in &face.points {
                        self.vertex(p, face.normal, uv(p, Some(face.side)), [r, g, b, 1.]);
                    }
                    for j in 2..face.points.len() as u32 {
                        self.indices.extend([base, base + j - 1, base + j]);
                    }
                }
            }
            Cut::Sphere(c, radius) => {
                self.sphere_geometry(c, radius, color, |n| uv(c + radius * n, None));
            }
            Cut::Empty | Cut::Tip => {}
        }
    }
    pub(super) fn sphere_geometry(
        &mut self,
        c: DVec3,
        radius: f64,
        [r, g, b]: [f32; 3],
        uv: impl Fn(DVec3) -> [f64; 2],
    ) {
        let base = self.vertices() as u32;
        let unit = sphere();
        for &n in &unit.points {
            self.vertex(c + radius * n, n, uv(n), [r, g, b, 1.]);
        }
        self.indices.extend(unit.indices.iter().map(|i| base + i));
    }
    fn line(&mut self, a: DVec3, b: DVec3, color: [f32; 4]) {
        if a.distance(b) < EPS {
            return;
        }
        let d = (b - a).normalize();
        let u = d.any_orthonormal_vector();
        let v = d.cross(u);
        for n in [u, v, -u, -v] {
            let s = d.cross(n);
            let (p, q) = ((n - s) * 0.65, (n + s) * 0.65);
            let base = self.vertices() as u32;
            for point in [a + p, a + q, b + q, b + p] {
                self.vertex(point, n, [0., 0.], color);
            }
            self.indices
                .extend([base, base + 1, base + 2, base, base + 2, base + 3]);
        }
    }
    fn rod(&mut self, a: DVec3, b: DVec3) {
        self.line(a, b, [0.27, 0.64, 1., 0.43]);
    }
    // Studio brackets use the bounds of the cut. Never recolor the material.
    pub(super) fn brackets(&mut self, cut: &Cut) {
        let (min, max) = match cut {
            Cut::Polyhedron(faces) => faces
                .iter()
                .flat_map(|f| &f.points)
                .fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |(a, b), &p| {
                    (a.min(p), b.max(p))
                }),
            Cut::Sphere(c, r) => (*c - *r, *c + *r),
            _ => return,
        };
        for mask in 0..8 {
            let sign = DVec3::from_array(std::array::from_fn(|i| {
                if mask & (1 << i) == 0 { -1. } else { 1. }
            }));
            let corner = (min + max) * 0.5 + sign * ((max - min) * 0.5 + DVec3::splat(2.));
            for axis in DVec3::AXES {
                let delta = sign * axis * ((max - min).dot(axis) * 0.15).clamp(2., 8.);
                self.line(corner, corner - delta, [1., 0.68, 0.15, 0.9]);
            }
        }
    }
    pub fn ghost(&mut self, s: Solid) {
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
                let mut edges: Vec<(DVec3, DVec3)> = vec![];
                for i in 0..16 {
                    for j in 0..4 {
                        if i & (1 << j) != 0 {
                            continue;
                        }
                        let (a, b) = (point(i), point(i | (1 << j)));
                        if edges
                            .iter()
                            .any(|&(p, q)| a.abs_diff_eq(p, EPS) && b.abs_diff_eq(q, EPS))
                        {
                            continue;
                        }
                        self.rod(a, b);
                        edges.push((a, b));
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
                        self.rod(point(i), point(i + 1));
                    }
                }
            }
        }
    }
    pub fn effect(self, name: &str, texture: Option<&str>, roughness: f64, hint: bool) -> Value {
        if self.positions.is_empty() {
            return json!({"effect":"remove_mesh","name":name});
        }
        let mut out = json!({"effect":"mesh","name":name,"positions":f32s_to_string(&self.positions),
            "normals":f32s_to_string(&self.normals),"colors":f32s_to_string(&self.colors),
            "uvs":f32s_to_string(&self.uvs),"indices":u32s_to_string(&self.indices),
            "roughness":roughness,"collider":false});
        if let Some(path) = texture {
            out["texture"] = json!(path);
            out["tile_texture"] = json!(true);
        }
        if hint {
            out["blend"] = json!("guide");
        }
        out
    }
}
