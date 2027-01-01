//! A continuous brush in local coordinates. Marks have their own unstretched chart.
use super::{loft::*, *};

pub(super) fn inside(q: &[[f32; 2]], p: Vec2) -> bool {
    let mut inner = false;
    for (a, b) in q.iter().zip(q.iter().cycle().skip(1)) {
        let (a, b) = (v(*a), v(*b));
        if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
            inner = !inner;
        }
    }
    inner
}

pub(super) fn simple(q: &[[f32; 2]]) -> bool {
    let n = q.len();
    let mut area = 0.;
    for i in 0..n {
        let (a, b) = (v(q[i]), v(q[(i + 1) % n]));
        if a.distance_squared(b) < 0.0001 {
            return false;
        }
        area += a.perp_dot(b);
        for j in i + 2..n {
            if i == 0 && j == n - 1 {
                continue;
            }
            let (c, d) = (v(q[j]), v(q[(j + 1) % n]));
            let side = |p: Vec2, r: Vec2, t: Vec2| (r - p).perp_dot(t - p);
            if (a.min(b).cmple(c.max(d)).all() && c.min(d).cmple(a.max(b)).all())
                && side(a, b, c) * side(a, b, d) <= 0.
                && side(c, d, a) * side(c, d, b) <= 0.
            {
                return false;
            }
        }
    }
    area.abs() > 0.1
}

fn rgb(c: Color) -> Vec3 {
    Vec3::new(c[0] as f32, c[1] as f32, c[2] as f32)
}
pub(super) fn bytes(c: Vec3) -> Color {
    c.round()
        .clamp(Vec3::ZERO, Vec3::splat(255.))
        .to_array()
        .map(|n| n as u8)
}

fn hash(x: i32, y: i32, s: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x9e3779b9) ^ (y as u32).wrapping_mul(0x85ebca6b) ^ s;
    h = (h ^ (h >> 16)).wrapping_mul(0x7feb352d);
    h = (h ^ (h >> 15)).wrapping_mul(0x846ca68b);
    ((h ^ (h >> 16)) >> 8) as f32 / 16777216.
}
fn ease(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}
fn noise(x: f32, y: f32, s: u32) -> f32 {
    let (i, j) = (x.floor() as i32, y.floor() as i32);
    let (a, b) = (ease(x - i as f32), ease(y - j as f32));
    let row = |j| hash(i, j, s) * (1. - a) + hash(i + 1, j, s) * a;
    row(j) * (1. - b) + row(j + 1) * b
}
fn line(x: f32, w: f32) -> f32 {
    1. - ease((x.abs() - w * 0.25) / w)
}
fn tooth(x: f32) -> f32 {
    (x - x.floor() - 0.5) * 2.
}

impl Form<'_> {
    pub fn sample(&self, l: &Strip, p: Vec2, flat: bool) -> Vec3 {
        self.sample_with(l, p, flat, |q| if inside(q, p) { 1. } else { 0. })
    }

    pub(super) fn sample_with(
        &self,
        l: &Strip,
        p: Vec2,
        flat: bool,
        coverage: impl FnOnce(&[[f32; 2]]) -> f32,
    ) -> Vec3 {
        let m = &self.surface.materials[l.region];
        let r = l.ring(p.x);
        let h = ((p.y - r[1]) / r[3]).clamp(-1., 1.);
        let edge = h.abs();
        let u = ((p.x - l.min.x) / (l.max.x - l.min.x)).clamp(0., 1.);
        let pitch = self.surface.pitch as f32 * 0.1;
        let x = p.x / pitch;
        // Integrate the ellipse in the transverse direction so grain follows the curve.
        let y = if flat {
            (p.y - r[1]) / pitch
        } else {
            let a = h.asin();
            let speed = |angle: f32| {
                let (s, c) = angle.sin_cos();
                (r[3] * c).hypot(r[4] * s)
            };
            a * (r[3] + 4. * speed(a * 0.5) + speed(a)) / (6. * pitch)
        };
        let seed = l.seed;
        let phase = hash(1, 2, seed);
        let broad = noise(x * 0.33, y * 0.59, seed);
        let fleck = noise(x * 1.13, y * 3.1, seed);
        let (tone, mix) = match m.grain {
            Grain::Vane => {
                // Directional barbs gather around the spine in small groups.
                let k = x + (0.72 + 0.26 * phase) * y.abs() + 0.55 * broad + phase;
                let band = noise(k * 0.78, y * 0.12, seed);
                let fine = line(tooth(k), 0.39);
                let barb = line(tooth(k * 1.37 - 0.22 * band), 0.33) * (0.3 + 0.7 * band);
                let root = ease((u - 0.15) * 1.8);
                let spine = line(y, 0.28) * root;
                let fringe = ease((edge - 0.84) * 7.);
                (
                    0.84 + 0.13 * root + 0.20 * band - 0.072 * fine - 0.065 * barb - 0.19 * fringe
                        + 0.06 * h,
                    0.48 * spine + 0.05 * fine + 0.10 * barb + 0.62 * (1. - ease(u * 6.)) * broad,
                )
            }
            Grain::Keratin => {
                let grain = noise(0.18 * x, y * 2.6, seed);
                let worn = ease((edge - 0.71 + 0.21 * (fleck - 0.5)) * 6.);
                let scratch = line(tooth(x * 0.68 + 0.44 * y + 0.19 * broad), 0.18);
                let scuff = scratch * ease((edge - 0.31) * 3.) * ease((grain - 0.33) * 3.);
                let nick = ease((noise(x * 0.9, y * 0.3, seed.wrapping_add(1)) - 0.68) * 7.) * worn;
                (
                    0.93 + 0.1 * h + 0.13 * grain - 0.36 * nick - 0.18 * scuff,
                    0.86 * worn + 0.30 * scuff + 0.06 * grain,
                )
            }
            Grain::Scale => {
                let lane = x - 0.65 * h * h + 0.14 * broad + 0.5 * phase;
                let ridge = tooth(lane * 0.62);
                let raised = line(ridge - 0.23, 0.4);
                let crack = line(ridge + 0.31, 0.24);
                let lip = ease((edge - 0.78 + 0.09 * fleck) * 6.);
                let scuff = ease((fleck - 0.42) * 4.);
                (
                    0.92 + 0.08 * broad + 0.07 * raised - 0.135 * crack - 0.14 * lip + 0.06 * h,
                    0.18 * raised * scuff + 0.77 * lip * (0.64 + 0.36 * scuff),
                )
            }
            Grain::Fold => {
                let lane = tooth(x * 0.7 + 0.14 * y * y / (1. + y.abs()) + phase);
                (
                    0.96 - 0.14 * edge * edge + 0.055 * lane + 0.04 * broad,
                    0.12 * line(lane, 0.5),
                )
            }
            Grain::Speckle => (
                0.94 + 0.08 * broad + 0.09 * h,
                0.63 * ease((fleck - 0.71) * 5.),
            ),
            Grain::Satin => (
                0.98 + 0.075 * h + 0.03 * broad,
                0.12 * ease((edge - 0.8) * 5.),
            ),
        };
        let mut color = rgb(m.base).lerp(rgb(m.edge), mix.clamp(0., 1.)) * tone;
        if let Some(stencil) = &self.surface.stencil {
            let ink = rgb(stencil.ink) * (0.97 + 0.04 * broad + 0.025 * h);
            color = color.lerp(ink, coverage(&stencil.points));
        }
        if flat {
            color *= 0.92 + 0.17 * (1. - h * h).sqrt() + 0.095 * h;
            color *= 1. - 0.36 * ease((edge - 0.81) * 6.);
        }
        color
    }
}
