//! Monotone cubic interpolation keeps local extrema inside the authored sections.
use super::*;

fn tangent(d: f32, e: f32) -> f32 {
    if d * e <= 0. {
        0.
    } else {
        2. * d * e / (d + e)
    }
}

fn interpolate(rings: &[Ring], i: usize, t: f32) -> Ring {
    let a = rings[i];
    let b = rings[i + 1];
    let d = b[0] - a[0];
    let mut result = [0.; 5];
    result[0] = a[0] + d * t;
    for j in 1..5 {
        let slope = |k: usize| (rings[k + 1][j] - rings[k][j]) / (rings[k + 1][0] - rings[k][0]);
        let v = slope(i);
        let left = if i == 0 { v } else { tangent(slope(i - 1), v) };
        let right = if i + 2 == rings.len() {
            v
        } else {
            tangent(v, slope(i + 1))
        };
        result[j] =
            a[j] + d * t * (left + t * (3. * v - 2. * left - right + t * (left + right - 2. * v)));
    }
    result
}

pub(super) struct Strip {
    pub knots: Vec<Ring>,
    pub min: Vec3,
    pub max: Vec3,
    pub region: usize,
    pub seed: u32,
}

impl Strip {
    pub fn new(s: &Surface, layer: &Layer, reflected: bool) -> Self {
        let mut min = Vec3::splat(f32::INFINITY);
        let mut max = -min;
        let mut knots = vec![];
        let source = &layer.rings;
        let seed = draw(u64::from(s.seed), &layer.name, "grain");
        let divisions = 4;
        for i in 0..source.len() - 1 {
            for j in 0..=divisions {
                if j == divisions && i + 2 < source.len() {
                    continue;
                }
                let mut r = interpolate(source, i, j as f32 / divisions as f32);
                r[0] *= s.span as f32 / 100.;
                r[1] *= s.height as f32 / 100.;
                r[3] *= s.height as f32 / 100.;
                if reflected {
                    r[2] = -r[2]
                }
                let extent = Vec3::new(0., r[3], r[4]);
                min = min.min(centre(r) - extent);
                max = max.max(centre(r) + extent);
                knots.push(r);
            }
        }
        Self {
            knots,
            min,
            max,
            region: layer.region,
            seed,
        }
    }
    pub fn ring(&self, x: f32) -> Ring {
        let i = self
            .knots
            .partition_point(|r| r[0] < x)
            .clamp(1, self.knots.len() - 1);
        let (a, b) = (self.knots[i - 1], self.knots[i]);
        let t = ((x - a[0]) / (b[0] - a[0])).clamp(0., 1.);
        std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t)
    }
    pub fn cap(&self, xy: Vec2) -> Option<(f32, f32)> {
        if xy.x < self.min.x || xy.x > self.max.x {
            return None;
        }
        let r = self.ring(xy.x);
        let t = (xy.y - r[1]) / r[3];
        if t.abs() > 1. {
            return None;
        }
        let dz = r[4] * (1. - t * t).sqrt();
        Some((r[2] - dz, r[2] + dz))
    }
}

pub(super) struct Form<'a> {
    pub surface: &'a Surface,
    pub strips: Vec<Strip>,
    pub min: Vec3,
    pub max: Vec3,
}
impl<'a> Form<'a> {
    pub fn new(s: &'a Surface, reflected: bool) -> Result<Self, String> {
        s.validate()?;
        let strips: Vec<_> = s
            .layers
            .iter()
            .map(|layer| Strip::new(s, layer, reflected))
            .collect();
        let min = strips
            .iter()
            .fold(Vec3::splat(f32::INFINITY), |a, strip| a.min(strip.min));
        let max = strips
            .iter()
            .fold(Vec3::splat(f32::NEG_INFINITY), |a, strip| a.max(strip.max));
        let form = Self {
            surface: s,
            strips,
            min,
            max,
        };
        if let Some(stamp) = &s.stencil {
            // Check edge samples as well as the vertices of a protected physical outline.
            let points = &stamp.points;
            for (a, b) in points.iter().zip(points.iter().cycle().skip(1)) {
                let a = v(*a);
                let b = v(*b);
                for j in 0..=32 {
                    let p = a.lerp(b, j as f32 / 32.);
                    if !form.strips.iter().any(|l| l.cap(p).is_some()) {
                        return Err(format!(
                            "Marking leaves its host at {:.1}, {:.1}: grow the part or move the stencil",
                            p.x, p.y
                        ));
                    }
                }
            }
        }
        Ok(form)
    }
}
