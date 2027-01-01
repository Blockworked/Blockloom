//! A quick drawing of a made set on a ball or a flat piece, off screen: one
//! low sun, a plain sky, and the same surface model the player lights with
//! (GGX, Smith, Schlick and Burley). It is for picking maps and sizes by. The
//! Scene view shows what the player really draws.

use super::make::Made;
use super::{Mapping, Role, Set, Slot};
use glam::{Mat3, Quat, Vec2, Vec3};
use serde::{Deserialize, Serialize};
use std::f32::consts::PI;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    /// A ball one metre across.
    #[default]
    Sphere,
    /// An upright piece two metres on a side.
    Flat,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Look {
    pub shape: Shape,
    pub size: [u32; 2],
    /// Where it is seen from, in degrees about it.
    pub yaw: f32,
    pub pitch: f32,
    /// The sun: degrees about the surface, and above it. Low shows relief.
    pub sun: [f32; 2],
    /// Maps to leave out.
    pub mute: Vec<Role>,
    /// The object's own color, as sRGB.
    pub tint: [u8; 3],
}

impl Default for Look {
    fn default() -> Self {
        Self {
            shape: Shape::Sphere,
            size: [320, 320],
            yaw: 0.0,
            pitch: 0.0,
            sun: [150.0, 25.0],
            mute: Vec::new(),
            tint: [255; 3],
        }
    }
}

/// A texture and its smaller copies, in the numbers light is worked out in.
struct Level {
    size: [usize; 2],
    px: Vec<Vec3>,
}

struct Chain(Vec<Level>);

fn linear(v: u8) -> f32 {
    let v = f32::from(v) / 255.0;
    match v <= 0.04045 {
        true => v / 12.92,
        false => ((v + 0.055) / 1.055).powf(2.4),
    }
}

fn encode(v: f32) -> u8 {
    let v = v.clamp(0.0, 1.0);
    let v = match v <= 0.003_130_8 {
        true => v * 12.92,
        false => 1.055 * v.powf(1.0 / 2.4) - 0.055,
    };
    (v * 255.0).round() as u8
}

impl Chain {
    fn of(made: &Made) -> Self {
        let px = made
            .rgb
            .as_chunks::<3>()
            .0
            .iter()
            .map(|p| match made.slot {
                Slot::Color => Vec3::new(linear(p[0]), linear(p[1]), linear(p[2])),
                _ => Vec3::new(f32::from(p[0]), f32::from(p[1]), f32::from(p[2])) / 255.0,
            })
            .collect();
        let mut all = vec![Level {
            size: made.size.map(|v| v as usize),
            px,
        }];
        while let Some(top) = all.last().filter(|l| l.size != [1, 1]) {
            let [w, h] = top.size;
            let [nw, nh] = [(w / 2).max(1), (h / 2).max(1)];
            let mut px = Vec::with_capacity(nw * nh);
            for y in 0..nh {
                for x in 0..nw {
                    let (x2, y2) = ((x * 2 + 1).min(w - 1), (y * 2 + 1).min(h - 1));
                    let at = |x: usize, y: usize| top.px[y * w + x];
                    let (x1, y1) = ((x * 2).min(w - 1), (y * 2).min(h - 1));
                    px.push((at(x1, y1) + at(x2, y1) + at(x1, y2) + at(x2, y2)) / 4.0);
                }
            }
            all.push(Level { size: [nw, nh], px });
        }
        Self(all)
    }

    /// The texture at `uv`, where a pixel of the drawing covers `wide` of it.
    fn at(&self, uv: Vec2, wide: f32) -> Vec3 {
        let full = self.0[0].size[0] as f32;
        let level = (wide * full).max(1.0).log2().min((self.0.len() - 1) as f32);
        let near = self.level(level as usize, uv);
        let far = self.level((level as usize + 1).min(self.0.len() - 1), uv);
        near.lerp(far, level.fract())
    }

    fn level(&self, n: usize, uv: Vec2) -> Vec3 {
        let level = &self.0[n];
        let [w, h] = level.size;
        let (x, y) = (uv.x * w as f32 - 0.5, uv.y * h as f32 - 0.5);
        let (fx, fy) = (x - x.floor(), y - y.floor());
        let wrap = |v: f32, side: usize| (v as i64).rem_euclid(side as i64) as usize;
        let (x0, x1) = (wrap(x.floor(), w), wrap(x.floor() + 1.0, w));
        let (y0, y1) = (wrap(y.floor(), h), wrap(y.floor() + 1.0, h));
        let at = |x: usize, y: usize| level.px[y * w + x];
        at(x0, y0)
            .lerp(at(x1, y0), fx)
            .lerp(at(x0, y1).lerp(at(x1, y1), fx), fy)
    }
}

/// A set's textures, ready to be drawn from any side.
pub struct Scene {
    color: Option<Chain>,
    normal: Option<Chain>,
    surface: Option<Chain>,
    has: [bool; 3],
    mapping: Mapping,
    coverage: Vec2,
    /// Where the picture starts. On an object its middle is the object's.
    shift: Vec2,
}

/// A spot on the shape: where it is, which way it faces, and one picture
/// laid over it with the directions its sides run in.
struct Spot {
    at: Vec3,
    normal: Vec3,
    lay: [(Vec2, Vec3, Vec3, f32); 3],
}

/// A picture from each side in metres, upright on walls, as the player lays
/// them.
fn planes(at: Vec3, n: Vec3) -> [(Vec2, Vec3, Vec3, f32); 3] {
    let w = n.abs().powf(4.0);
    let w = w / (w.x + w.y + w.z);
    let s = n.signum();
    let down = Vec3::NEG_Y;
    let side = |u: Vec3, v: Vec3, w: f32| (Vec2::new(at.dot(u), at.dot(v)), u, v, w);
    [
        side(Vec3::NEG_Z * s.x, down, w.x),
        side(Vec3::X * s.y, Vec3::Z, w.y),
        side(Vec3::X * s.z, down, w.z),
    ]
}

fn sphere(from: Vec3, way: Vec3, mapping: Mapping, turn: Quat) -> Option<Spot> {
    const R: f32 = 0.5;
    let b = from.dot(way);
    let c = from.length_squared() - R * R;
    let under = b * b - c;
    if under < 0.0 {
        return None;
    }
    let at = from + way * (-b - under.sqrt());
    let n = at / R;
    let none = (Vec2::ZERO, Vec3::X, Vec3::Y, 0.0);
    let lay = match mapping {
        Mapping::World => planes(at, n),
        Mapping::Object => planes(turn.inverse() * at, turn.inverse() * n)
            .map(|(uv, u, v, w)| (uv, turn * u, turn * v, w)),
        Mapping::Unwrapped => {
            // Its own UVs: round it once, and from top to bottom.
            let own = turn.inverse() * n;
            let (long, lat) = (own.x.atan2(own.z), own.y.clamp(-1.0, 1.0).acos());
            let uv = Vec2::new(long / (2.0 * PI) + 0.5, lat / PI);
            let u = turn * Vec3::new(own.z, 0.0, -own.x).normalize_or(Vec3::X);
            [(uv, u, u.cross(n), 1.0), none, none]
        }
    };
    Some(Spot { at, normal: n, lay })
}

fn flat(from: Vec3, way: Vec3, mapping: Mapping, turn: Quat) -> Option<Spot> {
    let (from, way) = (turn.inverse() * from, turn.inverse() * way);
    if way.z > -1e-4 {
        return None;
    }
    let own = from + way * (-from.z / way.z);
    if own.x.abs() > 1.0 || own.y.abs() > 1.0 {
        return None;
    }
    let uv = match mapping {
        Mapping::Unwrapped => Vec2::new(own.x + 1.0, 1.0 - own.y) / 2.0,
        _ => Vec2::new(own.x, -own.y),
    };
    let none = (Vec2::ZERO, Vec3::X, Vec3::Y, 0.0);
    Some(Spot {
        at: turn * own,
        normal: turn * Vec3::Z,
        lay: [(uv, turn * Vec3::X, turn * Vec3::NEG_Y, 1.0), none, none],
    })
}

impl Scene {
    pub fn of(set: &Set, made: &[Made]) -> Self {
        let chain = |slot: Slot| made.iter().find(|m| m.slot == slot).map(Chain::of);
        let has = set.surface().map(|p| p.is_some());
        Self {
            color: chain(Slot::Color),
            normal: chain(Slot::Normal),
            surface: chain(Slot::Surface),
            has,
            mapping: set.mapping,
            shift: match set.mapping {
                Mapping::Object => Vec2::splat(0.5),
                _ => Vec2::ZERO,
            },
            coverage: match set.mapping {
                Mapping::Unwrapped => Vec2::ONE,
                _ => Vec2::from(set.coverage).max(Vec2::splat(0.001)),
            },
        }
    }

    /// What one map has at a spot.
    fn sample(&self, chain: &Chain, spot: &Spot, wide: f32) -> Vec3 {
        let mut out = Vec3::ZERO;
        for (uv, .., w) in spot.lay.iter().filter(|l| l.3 > 0.0) {
            out += chain.at(*uv / self.coverage + self.shift, wide / self.coverage.x) * *w;
        }
        out
    }

    fn facing(&self, chain: &Chain, spot: &Spot, wide: f32) -> Vec3 {
        let mut out = Vec3::ZERO;
        for (uv, u, v, w) in spot.lay.iter().filter(|l| l.3 > 0.0) {
            let n = chain.at(*uv / self.coverage + self.shift, wide / self.coverage.x) * 2.0 - 1.0;
            // Green points up the image, and the image runs down.
            out += (*u * n.x - *v * n.y + spot.normal * n.z) * *w;
        }
        out.normalize_or(spot.normal)
    }

    /// Draws it, as sRGB with see-through where nothing is.
    pub fn draw(&self, look: &Look) -> Vec<[u8; 4]> {
        let [w, h] = look.size.map(|v| v.clamp(16, 1024));
        let mut out = vec![[0u8; 4]; (w * h) as usize];
        let threads = std::thread::available_parallelism()
            .map_or(1, usize::from)
            .min(8);
        let band = (h as usize).div_ceil(threads) * w as usize;
        let paint = |part: &mut [[u8; 4]], from: usize| {
            for (n, px) in part.iter_mut().enumerate() {
                let n = (from + n) as u32;
                *px = self.pixel(look, [w, h], [n % w, n / w]);
            }
        };
        if cfg!(target_arch = "wasm32") {
            paint(&mut out, 0);
            return out;
        }
        std::thread::scope(|scope| {
            for (k, part) in out.chunks_mut(band).enumerate() {
                let paint = &paint;
                scope.spawn(move || paint(part, k * band));
            }
        });
        out
    }

    fn pixel(&self, look: &Look, [w, h]: [u32; 2], [x, y]: [u32; 2]) -> [u8; 4] {
        // A long lens, so the shape fills the picture whatever its size.
        let far = 6.0;
        let fit = match look.shape {
            Shape::Sphere => 1.08,
            Shape::Flat => 2.3,
        };
        let side = w.min(h) as f32;
        let turn = Quat::from_rotation_y(look.yaw.to_radians())
            * Quat::from_rotation_x(look.pitch.to_radians());
        let mut light = Vec3::ZERO;
        let mut hits = 0.0;
        for (ox, oy) in [(0.25, 0.25), (0.75, 0.75)] {
            let px = (x as f32 + ox - w as f32 / 2.0) / side * fit;
            let py = (h as f32 / 2.0 - y as f32 - oy) / side * fit;
            let from = Vec3::new(0.0, 0.0, far);
            let way = (Vec3::new(px, py, 0.0) - from).normalize();
            let wide = fit / side;
            let spot = match look.shape {
                Shape::Sphere => sphere(from, way, self.mapping, turn),
                Shape::Flat => flat(from, way, self.mapping, turn),
            };
            if let Some(spot) = spot {
                let lean = spot.normal.dot(-way).max(0.15);
                light += self.light(look, &spot, -way, wide / lean);
                hits += 1.0;
            }
        }
        if hits == 0.0 {
            return [0; 4];
        }
        let c = (light / hits)
            .to_array()
            .map(|v| encode(v / (1.0 + v * 0.25)));
        [c[0], c[1], c[2], (hits * 127.5) as u8]
    }

    fn light(&self, look: &Look, spot: &Spot, v: Vec3, wide: f32) -> Vec3 {
        let on = |role: Role| !look.mute.contains(&role);
        let tint = Vec3::from(look.tint.map(linear));
        let color = self.color.as_ref().filter(|_| on(Role::BaseColor));
        let base = tint * color.map_or(Vec3::splat(1.0), |c| self.sample(c, spot, wide));
        let orm = self
            .surface
            .as_ref()
            .map_or(Vec3::ONE, |c| self.sample(c, spot, wide));
        let pick = |n: usize, role: Role, bare: f32| match self.has[n] && on(role) {
            true => orm[n],
            false => bare,
        };
        let occlusion = pick(0, Role::AmbientOcclusion, 1.0);
        let rough = pick(1, Role::Roughness, 0.6).clamp(0.089, 1.0);
        let metal = pick(2, Role::Metallic, 0.0);
        let normal = self.normal.as_ref().filter(|_| on(Role::Normal));
        let n = normal.map_or(spot.normal, |c| self.facing(c, spot, wide));

        let (about, above) = (look.sun[0].to_radians(), look.sun[1].to_radians());
        let sun = Vec3::new(
            about.cos() * above.cos(),
            about.sin() * above.cos(),
            above.sin(),
        );
        let sunlit = lit(base, metal, rough, n, v, sun) * 4.2;
        // A bright sky over a dim floor.
        let sky = |d: Vec3| Vec3::new(0.30, 0.34, 0.40).lerp(Vec3::splat(0.10), 0.5 - d.y * 0.5);
        let f0 = Vec3::splat(0.04 * (1.0 - metal)) + base * metal;
        let nv = n.dot(v).max(1e-3);
        let around = base * (1.0 - metal) * sky(n) * occlusion
            + ambient(f0, rough, nv) * sky(reflect(v, n)) * occlusion;
        let _ = spot.at;
        sunlit + around
    }
}

fn reflect(v: Vec3, n: Vec3) -> Vec3 {
    2.0 * n.dot(v) * n - v
}

/// Karis' fit of how much of the sky a rough surface gives back.
fn ambient(f0: Vec3, rough: f32, nv: f32) -> Vec3 {
    let r = glam::Vec4::new(-1.0, -0.0275, -0.572, 0.022) * rough
        + glam::Vec4::new(1.0, 0.0425, 1.04, -0.04);
    let a = (r.x * r.x).min((-9.28 * nv).exp2()) * r.x + r.y;
    f0 * (-1.04 * a + r.z) + Vec3::splat(1.04 * a + r.w)
}

/// One light on a surface, with the lobes the player uses.
fn lit(base: Vec3, metal: f32, perceived: f32, n: Vec3, v: Vec3, l: Vec3) -> Vec3 {
    let nl = n.dot(l);
    if nl <= 0.0 {
        return Vec3::ZERO;
    }
    let half = (v + l).normalize();
    let (nv, nh, lh) = (
        n.dot(v).max(1e-4),
        n.dot(half).clamp(0.0, 1.0),
        l.dot(half).clamp(0.0, 1.0),
    );
    let a = perceived * perceived;
    let f0 = Vec3::splat(0.04 * (1.0 - metal)) + base * metal;
    let k = a / ((1.0 - nh * nh) + (nh * a) * (nh * a));
    let d = k * k / PI;
    let a2 = a * a;
    let smith = nl * ((nv - a2 * nv) * nv + a2).sqrt() + nv * ((nl - a2 * nl) * nl + a2).sqrt();
    let shade = 0.5 / smith.max(1e-5);
    let f = f0
        + (Vec3::splat((f0.dot(Vec3::splat(50.0 * 0.33))).clamp(0.0, 1.0)) - f0)
            * (1.0 - lh).powi(5);
    let f90 = 0.5 + 2.0 * perceived * lh * lh;
    let burley =
        (1.0 + (f90 - 1.0) * (1.0 - nl).powi(5)) * (1.0 + (f90 - 1.0) * (1.0 - nv).powi(5)) / PI;
    (base * (1.0 - metal) * burley + f * d * shade) * nl
}

/// One map by itself, as it is drawn from: a channel of the surface texture
/// comes out gray.
pub fn swatch(
    picture: &super::look::Picture,
    channel: Option<super::Channel>,
    side: u32,
) -> ([u32; 2], Vec<[u8; 4]>) {
    let size = super::make::fitted(picture.size, side.clamp(8, 512));
    let mut out = Vec::with_capacity((size[0] * size[1]) as usize);
    for y in 0..size[1] {
        for x in 0..size[0] {
            let at = |n: u32, side: u32, full: u32| {
                ((u64::from(n) * 2 + 1) * u64::from(full) / (u64::from(side) * 2)) as u32
            };
            let p = picture.at(
                at(x, size[0], picture.size[0]),
                at(y, size[1], picture.size[1]),
            );
            let v = |v: f32| match picture.linear() && channel.is_none() {
                true => encode(v),
                false => (v.clamp(0.0, 1.0) * 255.0).round() as u8,
            };
            out.push(match channel {
                Some(c) => {
                    let g = v(p[c.index()]);
                    [g, g, g, 255]
                }
                None => [v(p[0]), v(p[1]), v(p[2]), 255],
            });
        }
    }
    (size, out)
}

/// The frame a picture is laid in, for tests to hold the player to.
pub fn frame(n: Vec3) -> Mat3 {
    let planes = planes(Vec3::ZERO, n);
    let (_, u, v, _) = planes
        .into_iter()
        .max_by(|a, b| a.3.total_cmp(&b.3))
        .unwrap_or((Vec2::ZERO, Vec3::X, Vec3::Y, 1.0));
    Mat3::from_cols(u, v, n)
}

#[cfg(test)]
mod tests {
    use super::super::{NormalPick, Pick};
    use super::*;

    fn made(slot: Slot, rgb: [u8; 3]) -> Made {
        Made {
            slot,
            size: [8, 8],
            rgb: rgb.repeat(64),
        }
    }

    fn pick() -> Option<Pick> {
        Some(Pick {
            source: "x".into(),
            channel: Default::default(),
            invert: false,
        })
    }

    fn middle(set: &Set, all: &[Made], look: &Look) -> [u8; 4] {
        let px = Scene::of(set, all).draw(look);
        px[(look.size[1] / 2 * look.size[0] + look.size[0] / 2) as usize]
    }

    #[test]
    fn each_map_changes_what_it_should() {
        let set = Set {
            base_color: pick(),
            normal: Some(NormalPick {
                source: "n".into(),
                green: None,
            }),
            roughness: pick(),
            metallic: pick(),
            occlusion: pick(),
            ..Set::default()
        };
        let all = [
            made(Slot::Color, [200, 120, 60]),
            // Leans up the image.
            made(Slot::Normal, [128, 218, 218]),
            made(Slot::Surface, [60, 128, 255]),
        ];
        let look = Look {
            shape: Shape::Flat,
            size: [64, 64],
            sun: [90.0, 20.0],
            ..Look::default()
        };
        let full = middle(&set, &all, &look);
        assert_eq!(full[3], 255);
        for role in [
            Role::BaseColor,
            Role::Normal,
            Role::Roughness,
            Role::Metallic,
            Role::AmbientOcclusion,
        ] {
            let muted = Look {
                mute: vec![role],
                ..look.clone()
            };
            assert_ne!(middle(&set, &all, &muted), full, "{role:?}");
        }
        // Relief that leans up faces a sun from above and not one from below.
        let plain = Look {
            mute: vec![Role::Metallic, Role::AmbientOcclusion],
            ..look.clone()
        };
        let below = Look {
            sun: [270.0, 20.0],
            ..plain.clone()
        };
        let (up, down) = (middle(&set, &all, &plain), middle(&set, &all, &below));
        assert!(up[0] > down[0] + 40, "{up:?} {down:?}");
    }

    #[test]
    fn pictures_stand_upright_on_every_wall() {
        for (n, right) in [
            (Vec3::Z, Vec3::X),
            (Vec3::NEG_Z, Vec3::NEG_X),
            (Vec3::X, Vec3::NEG_Z),
            (Vec3::NEG_X, Vec3::Z),
        ] {
            let m = frame(n);
            assert_eq!((m.x_axis, m.y_axis), (right, Vec3::NEG_Y), "{n}");
            // Seen from outside, right and down go with facing the viewer.
            assert!((m.x_axis.cross(-m.y_axis) - n).length() < 1e-6);
        }
        assert_eq!(frame(Vec3::Y).y_axis, Vec3::Z);
    }
}
