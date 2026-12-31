//! Made-up places whose truth is known to the last millimetre, and photos and
//! depth maps of them. Tests hold what comes out against the truth, and the
//! samples' captures are drawn from them. No real place is in here.

use crate::calibrate::calibrate;
use crate::camera::{Lens, LensKind, Pose, about};
use crate::spec::{Basis, Capture, Shot, SizeFrom, Source};
use crate::view::{Depth, Photo, View, each};
use crate::work::Ready;
use glam::{DVec2, DVec3};
use std::sync::{Arc, OnceLock};

type Look = fn(DVec3) -> [f64; 3];

pub enum Shape {
    Box {
        half: DVec3,
    },
    Post {
        radius: f64,
        half: f64,
    },
    /// How far a spot is from the surface, below nothing inside.
    Field {
        far: fn(DVec3) -> f64,
        reach: f64,
    },
}

pub struct Solid {
    pub name: &'static str,
    pub shape: Shape,
    pub at: DVec3,
    /// Degrees about up.
    pub turn: f64,
    pub look: Look,
}

pub struct Hit {
    pub far: f64,
    pub normal: DVec3,
    pub solid: usize,
}

pub struct Place {
    pub solids: Vec<Solid>,
    /// Towards the sun, and how much light comes from all round.
    pub sun: DVec3,
    pub sky: f64,
}

/// A steady number from 0 to 1 for a spot of a grid.
pub fn dice(x: i64, y: i64, z: i64) -> f64 {
    let mut h = (x as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (y as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F)
        ^ (z as u64).wrapping_mul(0x1656_67B1_9E37_79F9);
    h ^= h >> 31;
    h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h ^= h >> 29;
    (h >> 11) as f64 / (1u64 << 53) as f64
}

/// Smooth noise from 0 to 1.
pub fn noise(p: DVec3) -> f64 {
    let base = p.floor();
    let f = p - base;
    let f = f * f * (DVec3::splat(3.0) - 2.0 * f);
    let [x, y, z] = [base.x as i64, base.y as i64, base.z as i64];
    let mut out = 0.0;
    for k in 0..8i64 {
        let (i, j, l) = (k & 1, (k >> 1) & 1, k >> 2);
        let side = |on: i64, v: f64| if on == 1 { v } else { 1.0 - v };
        out += dice(x + i, y + j, z + l) * side(i, f.x) * side(j, f.y) * side(l, f.z);
    }
    out
}

/// Noise on noise, from 0 to 1.
pub fn rough(p: DVec3) -> f64 {
    (noise(p) * 4.0 + noise(p * 2.1 + 7.3) * 2.0 + noise(p * 4.3 + 1.7)) / 7.0
}

impl Solid {
    fn local(&self, p: DVec3) -> DVec3 {
        about(DVec3::Y, -self.turn.to_radians()) * (p - self.at)
    }

    pub fn holds(&self, p: DVec3) -> bool {
        let p = self.local(p);
        match &self.shape {
            Shape::Box { half } => p.abs().cmple(*half).all(),
            Shape::Post { radius, half } => libm::hypot(p.x, p.z) <= *radius && p.y.abs() <= *half,
            Shape::Field { far, .. } => far(p) <= 0.0,
        }
    }

    /// How far a spot is outside of it, below nothing inside.
    pub fn far(&self, p: DVec3) -> f64 {
        let p = self.local(p);
        let outside = |d: DVec3| d.max(DVec3::ZERO).length() + d.max_element().min(0.0);
        match &self.shape {
            Shape::Box { half } => outside(p.abs() - *half),
            Shape::Post { radius, half } => {
                let d = DVec3::new(libm::hypot(p.x, p.z) - radius, p.y.abs() - half, f64::MIN);
                outside(d)
            }
            Shape::Field { far, .. } => far(p),
        }
    }

    fn hit(&self, from: DVec3, way: DVec3, most: f64) -> Option<(f64, DVec3)> {
        let back = about(DVec3::Y, self.turn.to_radians());
        let (o, d) = (self.local(from), back.conjugate() * way);
        let (far, normal) = match &self.shape {
            Shape::Box { half } => {
                let (mut lo, mut hi) = (f64::NEG_INFINITY, f64::INFINITY);
                let mut normal = DVec3::ZERO;
                for a in 0..3 {
                    if d[a].abs() < 1e-12 {
                        if o[a].abs() > half[a] {
                            return None;
                        }
                        continue;
                    }
                    let (mut s, mut t) = ((-half[a] - o[a]) / d[a], (half[a] - o[a]) / d[a]);
                    if s > t {
                        std::mem::swap(&mut s, &mut t);
                    }
                    if s > lo {
                        lo = s;
                        normal = DVec3::ZERO;
                        normal[a] = -d[a].signum();
                    }
                    hi = hi.min(t);
                }
                if lo > hi || lo < 1e-6 {
                    return None;
                }
                (lo, normal)
            }
            Shape::Post { radius, half } => {
                let mut best: Option<(f64, DVec3)> = None;
                let mut offer = |t: f64, n: DVec3| {
                    if t > 1e-6 && best.is_none_or(|(b, _)| t < b) {
                        best = Some((t, n));
                    }
                };
                let a = d.x * d.x + d.z * d.z;
                let b = o.x * d.x + o.z * d.z;
                let c = o.x * o.x + o.z * o.z - radius * radius;
                let root = b * b - a * c;
                if a > 1e-12 && root >= 0.0 {
                    let t = (-b - root.sqrt()) / a;
                    let p = o + d * t;
                    if p.y.abs() <= *half {
                        offer(t, DVec3::new(p.x, 0.0, p.z) / *radius);
                    }
                }
                if d.y.abs() > 1e-12 {
                    let t = (-half * d.y.signum() - o.y) / d.y;
                    let p = o + d * t;
                    if libm::hypot(p.x, p.z) <= *radius {
                        offer(t, DVec3::new(0.0, -d.y.signum(), 0.0));
                    }
                }
                best?
            }
            Shape::Field { far, reach } => {
                // Skip to the ball everything of it is in.
                let b = o.dot(d);
                let root = b * b - o.length_squared() + reach * reach;
                if root < 0.0 {
                    return None;
                }
                let end = (-b + root.sqrt()).min(most);
                let mut t = (-b - root.sqrt()).max(0.0) + 1e-6;
                let mut gap = far(o + d * t);
                if gap < 0.0 {
                    return None;
                }
                while t < end {
                    let next = t + (gap * 0.85).max(0.003);
                    let then = far(o + d * next);
                    if then <= 0.0 {
                        let (mut lo, mut hi) = (t, next);
                        for _ in 0..20 {
                            let mid = (lo + hi) / 2.0;
                            if far(o + d * mid) > 0.0 {
                                lo = mid
                            } else {
                                hi = mid
                            }
                        }
                        t = hi;
                        gap = -1.0;
                        break;
                    }
                    (t, gap) = (next, then);
                }
                if gap >= 0.0 {
                    return None;
                }
                let p = o + d * t;
                let e = 1e-4;
                let slope = [DVec3::X, DVec3::Y, DVec3::Z].map(|a| far(p + a * e) - far(p - a * e));
                (t, DVec3::from(slope).normalize_or(DVec3::Y))
            }
        };
        (far < most).then(|| (far, back * normal))
    }
}

impl Place {
    pub fn hit(&self, from: DVec3, way: DVec3, most: f64) -> Option<Hit> {
        let mut best: Option<Hit> = None;
        for (solid, s) in self.solids.iter().enumerate() {
            let most = best.as_ref().map_or(most, |b| b.far);
            if let Some((far, normal)) = s.hit(from, way, most) {
                best = Some(Hit { far, normal, solid });
            }
        }
        best
    }

    pub fn solid(&self, name: &str) -> Option<&Solid> {
        self.solids.iter().find(|s| s.name == name)
    }

    /// How far a spot is from the nearest true surface.
    pub fn off(&self, p: DVec3) -> f64 {
        let far = self.solids.iter().map(|s| s.far(p));
        far.fold(f64::INFINITY, f64::min).abs()
    }

    pub fn inside(&self, p: DVec3) -> bool {
        self.solids.iter().any(|s| s.holds(p))
    }

    /// What comes back from a spot, as light.
    fn light(&self, p: DVec3, hit: &Hit) -> [f64; 3] {
        let solid = &self.solids[hit.solid];
        let look = (solid.look)(solid.local(p));
        let facing = hit.normal.dot(self.sun).max(0.0);
        let lit = facing > 0.0 && self.hit(p + hit.normal * 2e-3, self.sun, 60.0).is_none();
        let up = 0.5 + 0.5 * hit.normal.y;
        let light = self.sky * (0.6 + 0.4 * up) + if lit { 0.75 * facing } else { 0.0 };
        look.map(|v| v * light)
    }

    /// A photo, two rays a pixel. `gain` is how long the shutter was open.
    pub fn photo(&self, lens: &Lens, pose: &Pose, gain: f64, seed: i64) -> Photo {
        let [w, h] = lens.size;
        let rows = each((0..h).collect(), |y| {
            let mut row = Vec::with_capacity(w as usize);
            for x in 0..w {
                let mut sum = [0.0; 3];
                for (u, v) in [(0.25, 0.3), (0.75, 0.7)] {
                    let px = DVec2::new(f64::from(x) + u, f64::from(y) + v);
                    let way = lens.ray(px).map(|r| pose.turn * r.normalize());
                    let hit = way.and_then(|way| Some((way, self.hit(pose.at, way, 200.0)?)));
                    let light = match hit {
                        Some((way, hit)) => self.light(pose.at + way * hit.far, &hit),
                        None => [0.55, 0.68, 0.85],
                    };
                    for (s, l) in sum.iter_mut().zip(light) {
                        *s += l / 2.0;
                    }
                }
                let grain = dice(i64::from(x), i64::from(y), seed) - 0.5;
                row.push(sum.map(|v| {
                    let v = shown(v * gain) * 255.0 + grain * 5.0;
                    v.round().clamp(0.0, 255.0) as u8
                }));
            }
            row
        });
        Photo {
            size: lens.size,
            rgb: rows.concat(),
        }
    }

    /// A depth map as a sensor makes one: off by more with distance, blind
    /// at a glance along a surface and past `far`.
    pub fn depth(&self, lens: &Lens, pose: &Pose, off: f64, far: f64, seed: i64) -> Depth {
        let [w, h] = lens.size;
        let rows = each((0..h).collect(), |y| {
            let mut row = Vec::with_capacity(w as usize);
            for x in 0..w {
                let px = DVec2::new(f64::from(x) + 0.5, f64::from(y) + 0.5);
                let seen = lens.ray(px).and_then(|ray| {
                    let way = pose.turn * ray.normalize();
                    let hit = self.hit(pose.at, way, 200.0)?;
                    let deep = match lens.kind {
                        LensKind::Flat => hit.far / ray.length(),
                        LensKind::Round => hit.far,
                    };
                    if hit.normal.dot(-way) < 0.12 || deep > far {
                        return None;
                    }
                    // Two dice are near enough a bell.
                    let (i, j) = (i64::from(x), i64::from(y));
                    let bell = dice(i, j, seed) + dice(i, j, seed ^ 0x55) - 1.0;
                    let wide = match lens.kind {
                        LensKind::Flat => off * (deep * deep).max(0.25),
                        LensKind::Round => off,
                    };
                    let deep = deep + bell * 2.4 * wide;
                    Some(((deep * 1000.0).round() / 1000.0) as f32)
                });
                row.push(seen.unwrap_or(0.0));
            }
            row
        });
        Depth {
            size: lens.size,
            metres: rows.concat(),
        }
    }

    /// A shot of it with a photo and a coarser depth map.
    pub fn view(&self, id: &str, pose: Pose, lens: &Lens, coarse: u32, far: f64) -> View {
        let seed = id
            .bytes()
            .fold(7i64, |h, b| h.wrapping_mul(31) + i64::from(b));
        let gain = 0.9 + 0.2 * dice(seed, 1, 2);
        let mut deep = lens.sized(lens.size.map(|v| v / coarse));
        deep.id = "depth".into();
        let off = 0.003;
        View {
            id: id.into(),
            pass: 0,
            pose,
            lens: lens.clone(),
            photo: Some(Arc::new(self.photo(lens, &pose, gain, seed))),
            depth: Some(Arc::new(self.depth(&deep, &pose, off, far, seed))),
            deep,
            off,
            held: false,
        }
    }
}

fn shown(v: f64) -> f64 {
    let v = v.clamp(0.0, 1.0);
    if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * libm::pow(v, 1.0 / 2.4) - 0.055
    }
}

fn mix(a: [f64; 3], b: [f64; 3], by: f64) -> [f64; 3] {
    [0, 1, 2].map(|k| a[k] + (b[k] - a[k]) * by.clamp(0.0, 1.0))
}

fn concrete(p: DVec3) -> [f64; 3] {
    let wear = rough(p * 1.7);
    let speck = noise(p * 42.0);
    let base = mix(
        [0.30, 0.30, 0.29],
        [0.46, 0.45, 0.42],
        wear * 0.7 + speck * 0.5,
    );
    // A yellow line round the working space.
    let line = ((p.x.abs() - 1.9).abs() < 0.045 && p.z.abs() < 1.5)
        || ((p.z.abs() - 1.45).abs() < 0.045 && p.x.abs() < 1.95);
    if line && noise(p * 9.0) > 0.22 {
        return mix(base, [0.75, 0.55, 0.08], 0.85);
    }
    base
}

fn plaster(p: DVec3) -> [f64; 3] {
    let blot = rough(p * 2.3);
    let speck = noise(p * 33.0);
    let top = mix(
        [0.62, 0.60, 0.53],
        [0.74, 0.72, 0.66],
        blot * 0.7 + speck * 0.4,
    );
    if p.y < -0.35 {
        return mix(
            [0.16, 0.30, 0.31],
            [0.24, 0.40, 0.39],
            blot * 0.7 + speck * 0.4,
        );
    }
    top
}

fn brick(p: DVec3) -> [f64; 3] {
    let (w, h) = (0.24, 0.08);
    let along = if p.x.abs() > p.z.abs() { p.z } else { p.x };
    let row = (p.y / h).floor();
    let shift = if row.rem_euclid(2.0) == 0.0 {
        0.0
    } else {
        w / 2.0
    };
    let u = (along + shift) / w;
    let (fu, fv) = (u - u.floor(), p.y / h - row);
    if fu * w < 0.012 || fv * h < 0.012 {
        return [0.55, 0.53, 0.48];
    }
    let tone = dice(u.floor() as i64, row as i64, 3);
    let speck = noise(p * 40.0);
    mix(
        [0.36, 0.13, 0.09],
        [0.56, 0.24, 0.16],
        tone * 0.8 + speck * 0.4,
    )
}

fn planks(p: DVec3) -> [f64; 3] {
    let board = (p.x / 0.14).floor();
    let grain = noise(DVec3::new(p.x * 38.0, p.y * 38.0, p.z * 3.2) + board * 3.1);
    let edge = (p.x / 0.14 - board) * 0.14 < 0.006;
    let tone = dice(board as i64, 5, 9);
    let wood = mix(
        [0.34, 0.20, 0.10],
        [0.56, 0.37, 0.20],
        grain * 0.7 + tone * 0.4,
    );
    if edge { [0.10, 0.06, 0.03] } else { wood }
}

fn crate_wood(p: DVec3) -> [f64; 3] {
    let edge = [p.x, p.y, p.z].iter().filter(|v| v.abs() > 0.19).count();
    let grain = noise(DVec3::new(p.x * 9.0, p.y * 46.0, p.z * 9.0));
    let slat = (p.y / 0.11 - (p.y / 0.11).floor()) * 0.11 < 0.008;
    let wood = mix([0.47, 0.33, 0.17], [0.68, 0.51, 0.30], grain);
    if edge >= 2 {
        return mix([0.30, 0.19, 0.09], [0.42, 0.28, 0.14], grain);
    }
    if slat { [0.14, 0.09, 0.05] } else { wood }
}

fn drum(p: DVec3) -> [f64; 3] {
    let ring = [-0.14, 0.14].iter().any(|y| (p.y - y).abs() < 0.018);
    let rust = rough(p * 6.0);
    let paint = mix([0.08, 0.20, 0.42], [0.14, 0.30, 0.55], noise(p * 30.0));
    if ring || p.y.abs() > 0.40 {
        return mix([0.30, 0.30, 0.31], [0.45, 0.44, 0.42], rust);
    }
    if rust > 0.62 {
        mix([0.34, 0.15, 0.06], [0.46, 0.24, 0.10], noise(p * 25.0))
    } else {
        paint
    }
}

fn red_tin(p: DVec3) -> [f64; 3] {
    if (p.y - 0.03).abs() < 0.008 {
        return [0.05, 0.05, 0.05];
    }
    mix([0.55, 0.06, 0.05], [0.70, 0.12, 0.08], noise(p * 45.0))
}

fn grey_steel(p: DVec3) -> [f64; 3] {
    mix(
        [0.26, 0.28, 0.31],
        [0.42, 0.44, 0.47],
        noise(p * 28.0) * 0.6 + rough(p * 5.0) * 0.5,
    )
}

fn cardboard(p: DVec3) -> [f64; 3] {
    let tape = p.x.abs() < 0.03 && p.y > 0.0;
    let paper = mix([0.46, 0.33, 0.20], [0.58, 0.43, 0.27], noise(p * 24.0));
    if tape { [0.66, 0.58, 0.42] } else { paper }
}

/// The inside of the workshop, wall to wall and floor to ceiling.
pub const ROOM: DVec3 = DVec3::new(6.0, 2.7, 4.4);
/// Where the doorway is: along the east wall, how wide and how tall.
pub const DOOR: [f64; 3] = [0.7, 1.1, 2.1];

/// A workshop: a bench, things on it and beside it, a doorway to a passage,
/// and a box behind the shelves that no shot can see.
pub fn workshop() -> Place {
    let (x, h, z) = (ROOM.x / 2.0, ROOM.y, ROOM.z / 2.0);
    let t = 0.1;
    let mut solids = Vec::new();
    let mut add = |name, at: [f64; 3], size: [f64; 3], turn, look: Look| {
        let half = DVec3::from(size) / 2.0;
        solids.push(Solid {
            name,
            shape: Shape::Box { half },
            at: DVec3::from(at),
            turn,
            look,
        });
    };
    let passage = 1.6;
    add(
        "floor",
        [passage / 2.0, -t, 0.0],
        [ROOM.x + passage + 0.4, 2.0 * t, ROOM.z + 0.4],
        0.0,
        concrete,
    );
    add(
        "ceiling",
        [passage / 2.0, h + t, 0.0],
        [ROOM.x + passage + 0.4, 2.0 * t, ROOM.z + 0.4],
        0.0,
        plaster,
    );
    add(
        "north wall",
        [passage / 2.0, h / 2.0, -z - t],
        [ROOM.x + passage + 0.4, h, 2.0 * t],
        0.0,
        plaster,
    );
    add(
        "south wall",
        [passage / 2.0, h / 2.0, z + t],
        [ROOM.x + passage + 0.4, h, 2.0 * t],
        0.0,
        plaster,
    );
    add(
        "west wall",
        [-x - t, h / 2.0, 0.0],
        [2.0 * t, h, ROOM.z],
        0.0,
        brick,
    );
    add(
        "far wall",
        [x + passage + 2.0 * t + t, h / 2.0, 0.0],
        [2.0 * t, h, ROOM.z],
        0.0,
        brick,
    );
    // The east wall in three parts, round the doorway.
    let [door, wide, tall] = DOOR;
    let (a, b) = (door - wide / 2.0, door + wide / 2.0);
    add(
        "east wall",
        [x + t, h / 2.0, (-z + a) / 2.0],
        [2.0 * t, h, a + z],
        0.0,
        plaster,
    );
    add(
        "east wall",
        [x + t, h / 2.0, (b + z) / 2.0],
        [2.0 * t, h, z - b],
        0.0,
        plaster,
    );
    add(
        "lintel",
        [x + t, (tall + h) / 2.0, door],
        [2.0 * t, h - tall, wide],
        0.0,
        plaster,
    );
    // The bench along the north wall.
    add(
        "bench",
        [-0.6, 0.88, -z + 0.42],
        [2.2, 0.08, 0.72],
        0.0,
        planks,
    );
    add(
        "bench",
        [-1.62, 0.42, -z + 0.42],
        [0.09, 0.84, 0.66],
        0.0,
        planks,
    );
    add(
        "bench",
        [0.42, 0.42, -z + 0.42],
        [0.09, 0.84, 0.66],
        0.0,
        planks,
    );
    add(
        "toolbox",
        [-1.1, 1.04, -z + 0.45],
        [0.46, 0.24, 0.24],
        12.0,
        red_tin,
    );
    add(
        "tin",
        [0.0, 1.01, -z + 0.4],
        [0.16, 0.18, 0.16],
        30.0,
        grey_steel,
    );
    // Loose things on the floor.
    add(
        "crate",
        [1.35, 0.25, -0.9],
        [0.5, 0.5, 0.5],
        24.0,
        crate_wood,
    );
    add(
        "carton",
        [-2.2, 0.2, 0.9],
        [0.6, 0.4, 0.44],
        -18.0,
        cardboard,
    );
    // A cabinet by the west wall, and what is behind it.
    add(
        "cabinet",
        [-x + 0.55, 0.8, -0.75],
        [0.5, 1.6, 0.9],
        0.0,
        grey_steel,
    );
    add(
        "hidden",
        [-x + 0.12, 0.35, -0.75],
        [0.16, 0.7, 0.5],
        0.0,
        red_tin,
    );
    solids.push(Solid {
        name: "drum",
        shape: Shape::Post {
            radius: 0.29,
            half: 0.44,
        },
        at: DVec3::new(-0.5, 0.44, 1.45),
        turn: 0.0,
        look: drum,
    });
    Place {
        solids,
        sun: DVec3::new(0.35, 0.86, 0.37).normalize(),
        sky: 0.95,
    }
}

/// Where somebody with a phone walks round the workshop: `count` shots in
/// it, and six more through the doorway and in the passage.
pub fn workshop_poses(count: usize) -> Vec<Pose> {
    let beyond = [
        ([2.2, 1.6, 0.6], [4.6, 0.7, 1.4]),
        ([2.4, 1.5, 0.9], [4.6, 1.0, -0.4]),
        ([3.9, 1.6, 0.7], [4.4, 0.8, -1.8]),
        ([3.9, 1.6, 0.7], [4.4, 0.8, 2.0]),
        ([4.1, 1.5, -1.6], [3.7, 0.9, 1.0]),
        ([4.1, 1.5, 1.7], [3.7, 0.9, -1.0]),
    ];
    let beyond = beyond.map(|(at, to)| Pose::looking(DVec3::from(at), DVec3::from(to)));
    (0..count)
        .map(|n| {
            let a = std::f64::consts::TAU * n as f64 / count as f64;
            let (s, c) = (libm::sin(a), libm::cos(a));
            let high = [1.65, 1.25, 1.9, 1.4][n % 4];
            // Round the walls, looking across and a little down, and now and
            // then along the wall.
            let at = DVec3::new(1.75 * c + 0.25, high, 1.15 * s + 0.05);
            let aim = [-0.75, -0.35, -0.95, 0.1][n % 4];
            let lean = [0.0, 0.5, -0.45, 0.9][n % 4];
            let (s, c) = (libm::sin(a + lean), libm::cos(a + lean));
            let to = at + DVec3::new(-c * 2.0, aim, -s * 2.0);
            Pose::looking(at, to)
        })
        .chain(beyond)
        .collect()
}

fn hill(x: f64, z: f64) -> f64 {
    2.6 * libm::exp(-((x + 5.0) * (x + 5.0) + (z + 5.5) * (z + 5.5)) / 26.0)
}

/// Something slow to work out, kept on a grid and read between its corners.
struct Kept {
    lo: DVec3,
    step: f64,
    size: [usize; 3],
    all: Vec<f32>,
}

impl Kept {
    fn new(lo: [f64; 3], hi: [f64; 3], step: f64, of: impl Fn(DVec3) -> f64 + Sync) -> Self {
        let size = [0, 1, 2].map(|a| ((hi[a] - lo[a]) / step).ceil() as usize + 1);
        let lo = DVec3::from(lo);
        let rows = each((0..size[1] * size[2]).collect(), |n| {
            let (y, z) = (n % size[1], n / size[1]);
            let at = |x: usize| lo + DVec3::new(x as f64, y as f64, z as f64) * step;
            (0..size[0]).map(|x| of(at(x)) as f32).collect::<Vec<_>>()
        });
        let all = rows.concat();
        Self {
            lo,
            step,
            size,
            all,
        }
    }

    fn at(&self, p: DVec3) -> Option<f64> {
        let q = (p - self.lo) / self.step;
        let (mut near, mut part) = ([0; 3], [0.0; 3]);
        for a in 0..3 {
            if !(q[a] >= 0.0 && q[a] <= (self.size[a] - 1) as f64) {
                return None;
            }
            near[a] = (q[a] as usize).min(self.size[a].max(2) - 2);
            part[a] = (q[a] - near[a] as f64) as f32;
        }
        let [x, y, z] = near;
        let [w, h, d] = self.size;
        let get =
            |x: usize, y: usize, z: usize| self.all[(z.min(d - 1) * h + y.min(h - 1)) * w + x];
        let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
        let row = |y, z| mix(get(x, y, z), get(x + 1, y, z), part[0]);
        let flat = |z| match h {
            1 => row(0, z),
            _ => mix(row(y, z), row(y + 1, z), part[1]),
        };
        Some(f64::from(mix(flat(z), flat(z + 1), part[2])))
    }
}

/// How high the outcrop's open ground lies, before its rocks.
pub fn meadow(x: f64, z: f64) -> f64 {
    static LAND: OnceLock<Kept> = OnceLock::new();
    let land = LAND.get_or_init(|| {
        let edge = 17.0;
        Kept::new([-edge, 0.0, -edge], [edge, 0.0, edge], 0.06, |p| {
            rolling(p.x, p.z)
        })
    });
    land.at(DVec3::new(x, 0.0, z))
        .unwrap_or_else(|| rolling(x, z))
}

fn rolling(x: f64, z: f64) -> f64 {
    let roll = 0.9 * noise(DVec3::new(x * 0.16 + 3.0, 0.0, z * 0.16 + 9.0));
    let bump = 0.12 * rough(DVec3::new(x * 0.9, 4.0, z * 0.9));
    hill(x, z) + roll + bump - 0.6
}

fn meadow_far(p: DVec3) -> f64 {
    // Well over the highest it can be here, how high is near enough.
    let over = p.y - hill(p.x, p.z) - 0.9 - 0.12 + 0.6;
    if over > 0.25 {
        return over * 0.72;
    }
    (p.y - meadow(p.x, p.z)) * 0.72
}

/// `tilt` is the sine and the cosine of how far it leans.
fn slab_far(p: DVec3, at: DVec3, half: DVec3, [s, c]: [f64; 2], round: f64) -> f64 {
    let q = p - at;
    let q = DVec3::new(q.x * c + q.y * s, q.y * c - q.x * s, q.z);
    let d = q.abs() - half + DVec3::splat(round);
    d.max(DVec3::ZERO).length() + d.max_element().min(0.0) - round
}

/// A ledge of rock that hangs over the ground beside it.
fn ledge_far(p: DVec3) -> f64 {
    let foot = slab_far(
        p,
        DVec3::new(-0.5, 0.5, 0.0),
        DVec3::new(1.5, 1.5, 1.6),
        [0.079_914_7, 0.996_801_7],
        0.35,
    );
    let cap = slab_far(
        p,
        DVec3::new(0.35, 2.05, 0.1),
        DVec3::new(2.25, 0.55, 1.8),
        [-0.049_979_2, 0.998_750_3],
        0.3,
    );
    let rock = foot.min(cap);
    if rock > 0.6 {
        return rock - 0.25;
    }
    static WORN: OnceLock<Kept> = OnceLock::new();
    let worn = |p: DVec3| 0.22 * (rough(p * 1.4) - 0.5) + 0.05 * (noise(p * 6.0) - 0.5);
    let kept = WORN.get_or_init(|| Kept::new([-3.2, -2.2, -3.2], [3.2, 3.6, 3.2], 0.08, worn));
    rock + kept.at(p).unwrap_or_else(|| worn(p))
}

fn boulder_far(p: DVec3) -> f64 {
    let q = p / DVec3::new(0.62, 0.45, 0.52);
    let far = (q.length() - 1.0) * 0.45;
    if far > 0.3 {
        return far - 0.05;
    }
    far + 0.09 * (rough(p * 2.6) - 0.5)
}

fn grass(p: DVec3) -> [f64; 3] {
    let worn = {
        let along = 0.55 * libm::sin(p.x * 0.35) + 3.1;
        let off = (p.z - along).abs() - 0.65;
        (1.0 - off / 0.35).clamp(0.0, 1.0)
    };
    let blade = noise(p * 11.0) * 0.6 + noise(p * 31.0) * 0.6;
    let green = mix(
        [0.10, 0.17, 0.05],
        [0.28, 0.38, 0.13],
        blade * 0.7 + rough(p * 0.8) * 0.3,
    );
    let dirt = mix([0.26, 0.18, 0.11], [0.46, 0.35, 0.23], blade);
    mix(green, dirt, worn)
}

fn granite(p: DVec3) -> [f64; 3] {
    let bed = noise(DVec3::new(p.x * 0.8, p.y * 7.0 + rough(p), p.z * 0.8));
    let speck = noise(p * 23.0);
    let moss = p.y > 2.2 && rough(p * 2.2) > 0.55;
    if moss {
        return mix([0.20, 0.25, 0.10], [0.33, 0.37, 0.18], speck);
    }
    mix(
        [0.27, 0.25, 0.24],
        [0.62, 0.58, 0.54],
        bed * 0.55 + speck * 0.45,
    )
}

/// Open land with a path, a ledge that hangs over it and two boulders.
pub fn outcrop() -> Place {
    let field = |name, far, reach, at: [f64; 3], turn, look| Solid {
        name,
        shape: Shape::Field { far, reach },
        at: DVec3::from(at),
        turn,
        look,
    };
    let on = |x: f64, z: f64, up: f64| [x, meadow(x, z) + up, z];
    Place {
        solids: vec![
            field("land", meadow_far, 16.0, [0.0; 3], 0.0, grass),
            field("ledge", ledge_far, 4.2, on(-0.8, -1.6, 0.0), 14.0, granite),
            field(
                "boulder",
                boulder_far,
                0.9,
                on(4.3, 0.9, 0.22),
                40.0,
                granite,
            ),
            field(
                "boulder",
                boulder_far,
                0.9,
                on(-4.6, 1.2, 0.2),
                -65.0,
                granite,
            ),
        ],
        sun: DVec3::new(0.42, 0.78, 0.46).normalize(),
        sky: 0.8,
    }
}

/// Where somebody walks round the outcrop, near and then farther off.
pub fn outcrop_poses(count: usize) -> Vec<Pose> {
    (0..count)
        .map(|n| {
            let a = std::f64::consts::TAU * (n as f64 + 0.5) / count as f64 * 2.0;
            let far = if n < count / 2 { 5.6 } else { 7.4 };
            let (x, z) = (far * libm::cos(a), far * libm::sin(a));
            // Every other one near by is held up on a pole, to see on top.
            let high = match (n < count / 2, n % 2) {
                (true, 0) => 1.7,
                (true, _) => 4.2,
                _ => 3.1,
            };
            let at = DVec3::new(x, meadow(x, z).max(0.0) + high, z);
            let to = [[-0.4, 0.9, -1.0], [0.8, 0.2, 0.8], [-1.2, 0.4, 0.4]][n % 3];
            Pose::looking(at, DVec3::from(to))
        })
        .collect()
}

/// A capture of a place as if somebody had walked round it, all in memory.
/// Every `hold`th shot is kept to check with.
pub fn ready(
    place: &Place,
    poses: Vec<Pose>,
    lens: &Lens,
    far: f64,
    hold: usize,
) -> (Capture, Ready) {
    let shots: Vec<(usize, Pose)> = poses.into_iter().enumerate().collect();
    let views = each(shots, |(n, pose)| {
        let mut view = place.view(&format!("s{n}"), pose, lens, 3, far);
        view.held = hold > 0 && n % hold == hold - 1;
        view
    });
    let mut capture = Capture {
        id: "made-up".into(),
        cell: 0.04,
        lenses: vec![lens.clone()],
        ..Capture::default()
    };
    capture.leave.basis = Basis::Synthetic;
    capture.size_from = SizeFrom::Author;
    capture.shots = views
        .iter()
        .map(|v| Shot {
            id: v.id.clone(),
            lens: lens.id.clone(),
            photo: Some(Source {
                file: format!("{}.png", v.id),
                sha256: String::new(),
            }),
            pose: Some(v.pose),
            held: v.held,
            ..Shot::default()
        })
        .collect();
    let calibration = calibrate(&capture);
    let ready = Ready {
        calibration,
        views,
        loose: vec![],
        off: 0.01,
    };
    (capture, ready)
}
