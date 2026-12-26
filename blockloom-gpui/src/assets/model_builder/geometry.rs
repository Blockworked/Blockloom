//! The same indexed triangles drive the preview and the saved model.
use glam::{EulerRot, Quat, Vec3};
use serde::{Deserialize, Serialize};
use std::f32::consts::{FRAC_PI_2, PI, TAU};

pub(super) const LIMIT: usize = 32;
pub(super) const COLORS: [&str; 8] = [
    "#4c97ff", "#49b69b", "#ffc052", "#ef7662", "#ad83ea", "#fafaff", "#384252", "#a97252",
];

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Shape {
    Box,
    Sphere,
    Cylinder,
    Cone,
}

impl Shape {
    pub const ALL: [Self; 4] = [Self::Box, Self::Sphere, Self::Cylinder, Self::Cone];
    pub fn label(self) -> &'static str {
        match self {
            Self::Box => "Box",
            Self::Sphere => "Sphere",
            Self::Cylinder => "Cylinder",
            Self::Cone => "Cone",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Part {
    pub kind: Shape,
    pub position: Vec3,
    pub size: Vec3,
    pub rotation: Vec3,
    pub color: String,
}

impl Part {
    pub fn new(kind: Shape, color: &str) -> Self {
        Self {
            kind,
            position: Vec3::ZERO,
            size: Vec3::ONE,
            rotation: Vec3::ZERO,
            color: color.into(),
        }
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        if !self.position.abs().cmple(Vec3::splat(100.)).all() {
            return Err("Invalid position: enter a value from -100 to 100.");
        }
        if !(self.size.cmpge(Vec3::splat(0.01)) & self.size.cmple(Vec3::splat(100.))).all() {
            return Err("Invalid size: enter a value from 0.01 to 100.");
        }
        if !self.rotation.abs().cmple(Vec3::splat(360.)).all() {
            return Err("Invalid rotation: enter an angle from -360 to 360 degrees.");
        }
        if self.color.len() != 7
            || !self.color.starts_with('#')
            || !self.color[1..].bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err("Invalid color: enter six hex digits, like #4c97ff.");
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Model {
    version: u8,
    pub parts: Vec<Part>,
}

impl Default for Model {
    fn default() -> Self {
        Self {
            version: 1,
            parts: vec![Part::new(Shape::Box, COLORS[0])],
        }
    }
}

impl Model {
    pub fn read(source: serde_json::Value) -> Option<Self> {
        let model: Self = serde_json::from_value(source).ok()?;
        (model.version == 1
            && (1..=LIMIT).contains(&model.parts.len())
            && model.parts.iter().all(|p| p.validate().is_ok()))
        .then_some(model)
    }

    pub fn mesh(&self) -> Mesh {
        let mut mesh = Mesh::default();
        for (i, part) in self.parts.iter().enumerate() {
            let begin = mesh.vertices.len();
            match part.kind {
                Shape::Box => mesh.cube(),
                Shape::Sphere => mesh.sphere(),
                Shape::Cylinder | Shape::Cone => mesh.column(part.kind == Shape::Cone),
            }
            let [x, y, z] = part.rotation.to_array().map(f32::to_radians);
            let q = Quat::from_euler(EulerRot::ZYX, z, y, x);
            for v in &mut mesh.vertices[begin..] {
                v.part = i;
                v.point = part.position + q * (v.point * part.size);
                v.normal = q * (v.normal / part.size).normalize();
            }
        }
        mesh
    }
}

#[derive(Clone, Copy)]
pub(super) struct Vertex {
    pub point: Vec3,
    pub normal: Vec3,
    pub part: usize,
}

#[derive(Default)]
pub(super) struct Mesh {
    pub vertices: Vec<Vertex>,
    pub triangles: Vec<[u16; 3]>,
}

const SIDES: u16 = 12;

fn radial(i: u16) -> Vec3 {
    let (sin, cos) = (TAU * f32::from(i) / f32::from(SIDES)).sin_cos();
    Vec3::new(cos, 0., -sin)
}

impl Mesh {
    pub fn bounds(&self) -> (Vec3, Vec3) {
        self.vertices
            .iter()
            .fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(low, high), v| {
                (low.min(v.point), high.max(v.point))
            })
    }

    fn vertex(&mut self, point: Vec3, normal: Vec3) -> u16 {
        let index = self.vertices.len() as u16;
        self.vertices.push(Vertex {
            point,
            normal,
            part: 0,
        });
        index
    }

    fn cube(&mut self) {
        for (normal, u, v) in [
            (Vec3::X, Vec3::Y, Vec3::Z),
            (Vec3::Y, Vec3::Z, Vec3::X),
            (Vec3::Z, Vec3::X, Vec3::Y),
        ] {
            for sign in [-1., 1.] {
                let n = normal * sign;
                let v = v * sign;
                let a = self.vertex((n - u - v) * 0.5, n);
                let b = self.vertex((n + u - v) * 0.5, n);
                let c = self.vertex((n + u + v) * 0.5, n);
                let d = self.vertex((n - u + v) * 0.5, n);
                self.triangles.extend([[a, b, c], [a, c, d]]);
            }
        }
    }

    fn ring(&mut self, mut sample: impl FnMut(Vec3) -> (Vec3, Vec3)) -> u16 {
        let start = self.vertices.len() as u16;
        for i in 0..SIDES {
            let (point, normal) = sample(radial(i));
            self.vertex(point, normal);
        }
        start
    }

    fn bridge(&mut self, lower: u16, upper: u16) {
        for i in 0..SIDES {
            let j = (i + 1) % SIDES;
            self.triangles.extend([
                [lower + i, lower + j, upper + i],
                [upper + i, lower + j, upper + j],
            ]);
        }
    }

    fn cap(&mut self, ring: u16, top: bool) {
        let normal = if top { Vec3::Y } else { Vec3::NEG_Y };
        let center = self.vertex(normal * 0.5, normal);
        for i in 0..SIDES {
            let a = ring + i;
            let b = ring + (i + 1) % SIDES;
            self.triangles
                .push(if top { [center, a, b] } else { [center, b, a] });
        }
    }

    fn sphere(&mut self) {
        let mut previous = 0;
        for band in 1..8 {
            let (y, r) = (PI * band as f32 / 8. - FRAC_PI_2).sin_cos();
            let ring = self.ring(|d| {
                let n = r * d + Vec3::Y * y;
                (n * 0.5, n)
            });
            if band == 1 {
                self.cap(ring, false);
            } else {
                self.bridge(previous, ring);
            }
            previous = ring;
        }
        self.cap(previous, true);
    }

    fn column(&mut self, cone: bool) {
        let base = self.ring(|d| ((d - Vec3::Y) * 0.5, Vec3::NEG_Y));
        self.cap(base, false);
        let lower = self.ring(|d| {
            (
                (d - Vec3::Y) * 0.5,
                if cone { d + Vec3::Y * 0.5 } else { d },
            )
        });
        if cone {
            for i in 0..SIDES {
                let j = (i + 1) % SIDES;
                let apex = self.vertex(Vec3::Y * 0.5, radial(i) + radial(j) + Vec3::Y);
                self.triangles.push([lower + i, lower + j, apex]);
            }
        } else {
            let upper = self.ring(|d| ((d + Vec3::Y) * 0.5, d));
            self.bridge(lower, upper);
            let top = self.ring(|d| ((d + Vec3::Y) * 0.5, Vec3::Y));
            self.cap(top, true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_primitives_have_consistent_outward_faces_and_unit_normals() {
        for kind in Shape::ALL {
            let mut model = Model::default();
            let part = &mut model.parts[0];
            part.kind = kind;
            part.position = Vec3::new(5., -4., 2.);
            part.rotation = Vec3::new(150., -20., 58.);
            part.size = Vec3::new(4., 2., 3.);
            let origin = part.position;
            let mesh = model.mesh();
            for face in mesh.triangles {
                let [a, b, c] = face.map(|i| mesh.vertices[usize::from(i)]);
                let normal = (b.point - a.point).cross(c.point - a.point);
                assert!(normal.dot(a.point - origin) > 0., "{kind:?}");
                for v in [a, b, c] {
                    assert!(v.normal.is_normalized());
                    assert!(normal.dot(v.normal) > 0.);
                }
            }
        }
    }

    #[test]
    fn largest_design_fits_loom_mesh_limits() {
        let model = Model {
            version: 1,
            parts: vec![Part::new(Shape::Sphere, COLORS[0]); LIMIT],
        };
        let mesh = model.mesh();
        assert!(mesh.vertices.len() <= 16_000);
        assert!(mesh.triangles.len() <= 24_000);
    }
}
