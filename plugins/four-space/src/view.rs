//! Sections in the observation frame, in cm. Only the draw submission narrows to f32.
mod balls;
mod batches;
pub(crate) use balls::Balls;
pub(crate) use batches::Batch;
mod mesh;
mod pick;
pub use mesh::Mesh;
pub(crate) use pick::Front;
pub use pick::Pick;

use crate::space::{Shape, Solid};
use glam::{DVec3, DVec4};

const EPS: f64 = 1e-8;

#[derive(Debug)]
pub struct Face {
    pub side: usize,
    pub sides: u8,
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
        if offset.abs() > self.support(DVec4::W) + EPS {
            return Cut::Empty;
        }
        let half = match self.shape {
            Shape::Ball { radius } => {
                let gap = radius - offset.abs();
                return if gap <= EPS {
                    Cut::Tip
                } else {
                    Cut::Sphere(center, (gap * (radius + offset.abs())).sqrt())
                };
            }
            Shape::Box { half } => half,
        };
        // Compute each crossing once. Every incident source side shares the
        // same point, including at a vertex or a coplanar edge.
        let corners: [(DVec4, u8); 16] = std::array::from_fn(|index| {
            let mut local = half;
            let mut sides = 0;
            for axis in 0..4 {
                let bit = (index >> axis) & 1;
                if bit == 0 {
                    local[axis] *= -1.;
                }
                sides |= 1 << (2 * axis + bit);
            }
            let mut point = self.pose.basis * local;
            point.w -= offset;
            if point.w.abs() <= EPS {
                point.w = 0.;
            }
            (point, sides)
        });
        let mut vertices = Vec::with_capacity(12);
        for (i, &(a, sides)) in corners.iter().enumerate() {
            if a.w == 0. {
                vertices.push((a.truncate(), sides));
            }
            for j in 0..4 {
                if i & (1 << j) != 0 {
                    continue;
                }
                let (b, tags) = corners[i | (1 << j)];
                if a.w * b.w < 0. {
                    let p = a.lerp(b, a.w / (a.w - b.w));
                    vertices.push((p.truncate(), sides & tags));
                }
            }
        }
        if vertices.len() < 4 {
            return Cut::Tip;
        }
        let mut faces: Vec<(u32, Face)> = vec![];
        for side in 0..8 {
            let source = self.pose.basis.col(side / 2) * if side % 2 == 0 { -1. } else { 1. };
            if source.truncate().length() < 1e-12 {
                continue;
            }
            let Some(n) = source.truncate().try_normalize() else {
                continue;
            };
            let mut mask = 0u32;
            let mut points = vec![];
            for (i, &(p, sides)) in vertices.iter().enumerate() {
                if sides & (1 << side) != 0 {
                    mask |= 1 << i;
                    points.push(p);
                }
            }
            if points.len() < 3 {
                continue;
            }
            if points.len() == vertices.len() {
                // A whole side can round into the plane at a closed cap.
                if source.truncate().length() <= EPS {
                    continue;
                }
                return Cut::Tip;
            }
            if let Some((_, f)) = faces.iter_mut().find(|(other, _)| *other == mask) {
                f.sides |= 1 << side;
                continue;
            }
            let midpoint = points.iter().copied().sum::<DVec3>() / points.len() as f64;
            let u = n.any_orthonormal_vector();
            let v = n.cross(u);
            let angle = |p: DVec3| (p - midpoint).dot(v).atan2((p - midpoint).dot(u));
            points.sort_by(|a, b| angle(*a).total_cmp(&angle(*b)));
            for p in &mut points {
                *p += center;
            }
            faces.push((
                mask,
                Face {
                    side,
                    sides: 1 << side,
                    normal: n,
                    points,
                },
            ));
        }
        if faces.len() < 4 {
            Cut::Tip
        } else {
            Cut::Polyhedron(faces.into_iter().map(|(_, f)| f).collect())
        }
    }
}
