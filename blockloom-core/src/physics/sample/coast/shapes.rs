//! The Weathered coast's models, made from nothing but these numbers. All of it
//! is in metres with Y up, the sea at nought and the open water toward +Z.

use glam::{DVec2, DVec3};
use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};
use serde_json::{Value, json};
use std::f64::consts::{PI, TAU};

// --- Noise ------------------------------------------------------------------------

fn hash(x: i64, y: i64, z: i64, seed: u64) -> f64 {
    let mut h = seed ^ 0x9e37_79b9_7f4a_7c15;
    for v in [x, y, z] {
        h = (h ^ v as u64).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        h ^= h >> 29;
    }
    h = h.wrapping_mul(0x94d0_49bb_1331_11eb);
    (h >> 11) as f64 / (1u64 << 53) as f64
}

/// Smooth noise between -1 and 1.
fn noise(p: DVec3, seed: u64) -> f64 {
    let cell = p.floor();
    let f = p - cell;
    let s = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    let [x, y, z] = [cell.x as i64, cell.y as i64, cell.z as i64];
    let at = |i: i64, j: i64, k: i64| hash(x + i, y + j, z + k, seed);
    let mix = |a: f64, b: f64, t: f64| a + (b - a) * t;
    let plane = |k: i64| {
        mix(
            mix(at(0, 0, k), at(1, 0, k), s.x),
            mix(at(0, 1, k), at(1, 1, k), s.x),
            s.y,
        )
    };
    mix(plane(0), plane(1), s.z) * 2.0 - 1.0
}

fn layers(p: DVec3, count: u32, seed: u64) -> f64 {
    let (mut sum, mut size, mut at) = (0.0, 0.5, p);
    for n in 0..count {
        sum += noise(at, seed + u64::from(n)) * size;
        size *= 0.5;
        at *= 2.03;
    }
    sum
}

/// Sharp where noise crosses nought, for cracks.
fn crack(p: DVec3, seed: u64) -> f64 {
    let v = 1.0 - noise(p, seed).abs();
    v * v * v * v
}

fn step(from: f64, to: f64, v: f64) -> f64 {
    let t = ((v - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

// --- Building ---------------------------------------------------------------------

/// Triangles of one material.
#[derive(Default)]
pub struct Skin {
    pub places: Vec<DVec3>,
    pub normals: Vec<DVec3>,
    pub uvs: Vec<DVec2>,
    pub faces: Vec<[u32; 3]>,
}

impl Skin {
    /// A grid of `nu` by `nv` cells through `at`, which also answers between
    /// and a little beyond them.
    fn sheet(
        &mut self,
        (nu, nv): (usize, usize),
        at: impl Fn(f64, f64) -> DVec3 + Sync,
        uv: impl Fn(f64, f64) -> DVec2,
        keep: impl Fn(f64, f64) -> bool,
    ) {
        let first = self.places.len() as u32;
        let wide = nu + 3;
        // One more on every side, for the slopes at the rim.
        let mut grid = vec![DVec3::ZERO; wide * (nv + 3)];
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        // A small one is done before a thread would have started.
        let cores = if grid.len() < 20_000 { 1 } else { cores };
        let rows = (nv + 3).div_ceil(cores);
        let fill = |part: usize, places: &mut [DVec3]| {
            for (n, place) in places.iter_mut().enumerate() {
                let (i, j) = (n % wide, part * rows + n / wide);
                *place = at((i as f64 - 1.0) / nu as f64, (j as f64 - 1.0) / nv as f64);
            }
        };
        if cores == 1 {
            fill(0, &mut grid);
        } else {
            std::thread::scope(|threads| {
                for (part, places) in grid.chunks_mut(wide * rows).enumerate() {
                    let fill = &fill;
                    threads.spawn(move || fill(part, places));
                }
            });
        }
        for j in 1..=nv + 1 {
            for i in 1..=nu + 1 {
                let here = j * wide + i;
                let along = grid[here + 1] - grid[here - 1];
                let up = grid[here + wide] - grid[here - wide];
                self.places.push(grid[here]);
                self.normals.push(along.cross(up).normalize_or(DVec3::Y));
                self.uvs
                    .push(uv((i - 1) as f64 / nu as f64, (j - 1) as f64 / nv as f64));
            }
        }
        let side = nu as u32 + 1;
        for j in 0..nv as u32 {
            for i in 0..nu as u32 {
                let middle = (
                    (f64::from(i) + 0.5) / nu as f64,
                    (f64::from(j) + 0.5) / nv as f64,
                );
                if !keep(middle.0, middle.1) {
                    continue;
                }
                let a = first + j * side + i;
                let (b, c, d) = (a + 1, a + side, a + side + 1);
                self.faces.extend([[a, b, d], [a, d, c]]);
            }
        }
    }

    /// A box with worn edges, bent by `bend` from a box of half size `half`.
    fn block(
        &mut self,
        half: DVec3,
        cells: [usize; 3],
        worn: f64,
        bend: impl Fn(DVec3) -> DVec3 + Sync,
        tile: f64,
    ) {
        for axis in 0..3 {
            for side in [-1.0, 1.0] {
                let (a, b) = ((axis + 1) % 3, (axis + 2) % 3);
                let on = |u: f64, v: f64| {
                    let mut p = DVec3::ZERO;
                    p[axis] = side * half[axis];
                    // Turned over on the far side, so that it faces out.
                    p[a] = (u * 2.0 - 1.0) * half[a] * side;
                    p[b] = (v * 2.0 - 1.0) * half[b];
                    p
                };
                let round = |p: DVec3| {
                    let inner = (half - worn).max(half * 0.2);
                    let core = p.clamp(-inner, inner);
                    core + (p - core).normalize_or_zero() * (half - inner).min_element()
                };
                self.sheet(
                    (cells[a], cells[b]),
                    |u, v| bend(round(on(u, v))),
                    |u, v| DVec2::new(u * half[a], v * half[b]) * 2.0 / tile,
                    |_, _| true,
                );
            }
        }
    }

    /// A round bar along `path`, closed at its ends.
    fn bar(
        &mut self,
        (along, around): (usize, usize),
        path: impl Fn(f64) -> DVec3 + Sync,
        radius: impl Fn(f64, f64) -> f64 + Sync,
        tile: f64,
    ) {
        let length = (0..along)
            .map(|i| (path((i + 1) as f64 / along as f64) - path(i as f64 / along as f64)).length())
            .sum::<f64>();
        let spot = |u: f64, v: f64| {
            // The ends are the ring drawn in to a point.
            let t = ((v * (along + 4) as f64 - 2.0) / along as f64).clamp(0.0, 1.0);
            let shut =
                ((v * (along + 4) as f64).min((1.0 - v) * (along + 4) as f64)).clamp(0.0, 1.0);
            let d = 1e-3;
            let way = (path((t + d).min(1.0)) - path((t - d).max(0.0))).normalize_or(DVec3::X);
            let side = way
                .cross(if way.y.abs() < 0.9 {
                    DVec3::Y
                } else {
                    DVec3::X
                })
                .normalize();
            let up = way.cross(side);
            let (sin, cos) = (u * TAU).sin_cos();
            path(t) + (side * cos + up * sin) * radius(t, u) * shut
        };
        self.sheet(
            (around, along + 4),
            spot,
            |u, v| DVec2::new(u, v * length / tile),
            |_, _| true,
        );
    }

    pub fn triangles(&self) -> usize {
        self.faces.len()
    }
}

// --- The cliff --------------------------------------------------------------------

pub const WIDE: f64 = 92.0;
const TOP: f64 = 18.0;

/// How far out the cliff's edge is at `x`.
pub fn edge(x: f64) -> f64 {
    noise(DVec3::new(x * 0.045, 3.0, 0.0), 11) * 5.0
        + noise(DVec3::new(x * 0.15, 9.0, 0.0), 12) * 1.4
}

/// How high the grass is.
pub fn grass(x: f64, z: f64) -> f64 {
    TOP + layers(DVec3::new(x * 0.06, 0.0, z * 0.06), 3, 21) * 1.1 * step(2.0, 9.0, edge(x) - z)
}

/// How far the rock stands out where it broke along its beds and joints.
fn beds(p: DVec3) -> f64 {
    // Tilted a little, and no two as thick.
    let high = p.y + p.x * 0.07 + noise(p * 0.12, 31) * 1.8;
    let bed = high * 0.62 + noise(DVec3::new(0.5, high * 0.45, 0.5), 32) * 0.4;
    let (id, f) = (bed.floor(), bed.fract());
    let mix = |a: f64, b: f64, t: f64| a + (b - a) * t;
    let stone = |id: f64| {
        let along = p.x * 0.42 + hash(id as i64, 1, 0, 5) * 9.0 + noise(p * 0.5, 33) * 0.35;
        let (n, g) = (along.floor(), along.fract());
        let out = |n: f64| hash(id as i64, n as i64, 2, 5) * 0.45;
        let joint = 1.0 - step(0.0, 0.07, g.min(1.0 - g));
        hash(id as i64, 0, 0, 5) * 0.9 + mix(out(n), out(n + 1.0), step(0.93, 1.0, g))
            - joint * 0.16
    };
    let between = 1.0 - step(0.0, 0.1, f.min(1.0 - f));
    mix(stone(id), stone(id + 1.0), step(0.86, 1.0, f)) - 0.6 - between * 0.3
}

/// The cliff from the sea bed (`v` nought) up and over the grass (`v` one).
pub fn cliff(u: f64, v: f64, fine: bool) -> DVec3 {
    let x = (u - 0.5) * WIDE;
    let out = edge(x);
    // Most of the rows go to the face, where there is most to see.
    let (base, way) = if v < 0.16 {
        let t = v / 0.16;
        let z = out + 24.0 - 21.5 * t;
        (
            DVec3::new(x, -2.4 + 3.2 * t * t, z),
            DVec3::new(0.0, 1.0, 0.15),
        )
    } else if v < 0.8 {
        let t = (v - 0.16) / 0.64;
        let lean = 2.5 * (1.0 - t).powf(1.5);
        let y = 0.8 + (TOP - 0.8) * t;
        // Under the grass it turns over in a short curve.
        let over = step(0.95, 1.0, t) * 0.5;
        (
            DVec3::new(x, y - over * 0.3, out + lean - over),
            DVec3::new(0.0, 0.15 + 0.85 * step(0.93, 1.0, t), 1.0).normalize(),
        )
    } else {
        let t = (v - 0.8) / 0.2;
        let z = out - 0.5 - 31.0 * t.powf(1.6);
        (
            DVec3::new(x, grass(x, z) - 0.3 * (1.0 - step(0.0, 0.05, t)), z),
            DVec3::Y,
        )
    };
    let face = step(0.13, 0.2, v) * (1.0 - step(0.79, 0.83, v));
    let p = base;
    let mut push = layers(DVec3::new(p.x * 0.2, p.y * 0.09, p.z * 0.2), 3, 41) * 3.0;
    push += beds(p);
    push -= crack(DVec3::new(p.x * 0.3, p.y * 0.05, 1.0), 51) * 1.1;
    let mut spot = base + way * push * face;
    if fine {
        // Stones under the cliff, clods on top, and grain all over.
        let beach = (1.0 - step(0.1, 0.17, v)) * 0.35;
        let p = spot;
        let small = layers(p * 1.7, 5, 61) * (0.32 * face + beach + 0.05);
        let broken = -crack(p * DVec3::new(2.6, 0.9, 2.6), 71) * 0.1 * face;
        let grain = layers(p * 13.0, 2, 81) * 0.02;
        spot += way * (small + broken + grain);
    }
    spot
}

pub fn cliff_skins(cells: (usize, usize), fine: bool) -> Vec<(Stuff, Skin)> {
    let at = |u: f64, v: f64| cliff(u, v, fine);
    // As far as it is over the ground, so that nothing stretches.
    let far = |v: f64| match v {
        v if v < 0.16 => v / 0.16 * 22.0,
        v if v < 0.8 => 22.0 + (v - 0.16) / 0.64 * 22.0,
        v => 44.0 + ((v - 0.8) / 0.2).powf(1.6) * 31.0,
    };
    let uv = |u: f64, v: f64| DVec2::new(u * WIDE, far(v)) / 3.5;
    // The grass begins in a ragged line, cell by cell.
    let green =
        |u: f64, v: f64| v > 0.805 + noise(DVec3::new(u * WIDE * 1.3, 0.0, 5.0), 91) * 0.006;
    let (mut rock, mut turf) = (Skin::default(), Skin::default());
    rock.sheet(cells, at, uv, |u, v| !green(u, v));
    turf.sheet(cells, at, uv, green);
    let mut all = vec![(Stuff::Rock, rock), (Stuff::Turf, turf)];
    for (_, skin) in &mut all {
        skin.tidy();
    }
    all
}

impl Skin {
    /// Drops corners no face uses.
    fn tidy(&mut self) {
        let mut to = vec![u32::MAX; self.places.len()];
        let mut next = 0;
        for face in &mut self.faces {
            for corner in face {
                let slot = &mut to[*corner as usize];
                if *slot == u32::MAX {
                    *slot = next;
                    next += 1;
                }
                *corner = *slot;
            }
        }
        fn sort<T: Copy + Default>(list: &mut Vec<T>, to: &[u32], count: u32) {
            let mut out = vec![T::default(); count as usize];
            for (value, &at) in list.iter().zip(to) {
                if at != u32::MAX {
                    out[at as usize] = *value;
                }
            }
            *list = out;
        }
        sort(&mut self.places, &to, next);
        sort(&mut self.normals, &to, next);
        sort(&mut self.uvs, &to, next);
    }
}

// --- Masonry ----------------------------------------------------------------------

/// Where the arches stand, and how the bays go.
pub const ARCHES: DVec3 = DVec3::new(4.0, 0.0, -11.0);
const SPAN: f64 = 4.4;
const PIER: f64 = 1.5;
const RISE: f64 = 3.0;
const DEEP: f64 = 1.3;

pub fn arches(cells: usize) -> Vec<(Stuff, Skin)> {
    let mut skin = Skin::default();
    let mut seed = 0u64;
    let mut stone = |half: DVec3, bend: &(dyn Fn(DVec3) -> DVec3 + Sync)| {
        seed += 1;
        let from = DVec3::new(seed as f64 * 7.3, 0.0, seed as f64 * 3.1);
        let size = 0.8 + hash(seed as i64, 1, 0, 7) * 0.2;
        skin.block(
            half * DVec3::new(size.max(0.94), 1.0, size.max(0.94)) - 0.008,
            [cells; 3],
            0.05,
            |p| {
                let rough = layers((p + from) * 6.0, 4, 101) * 0.045
                    + layers((p + from) * 31.0, 2, 102) * 0.008
                    - crack((p + from) * 2.4, 103) * 0.02;
                bend(p + p.normalize_or_zero() * rough)
            },
            1.2,
        );
    };
    let ground = |x: f64| grass(x, ARCHES.z) - 0.25;
    for pier in 0..4 {
        let x = ARCHES.x + f64::from(pier) * (SPAN + PIER);
        let foot = ground(x);
        let courses = 9;
        let high = RISE / f64::from(courses);
        for course in 0..courses {
            let y = foot + (f64::from(course) + 0.5) * high;
            // Every other course the other way about.
            let long = course % 2 == 0;
            for n in [-0.5, 0.5] {
                let (at, half) = if long {
                    (
                        DVec3::new(x + n * PIER * 0.5, y, ARCHES.z),
                        DVec3::new(PIER * 0.25, high * 0.5, DEEP * 0.5),
                    )
                } else {
                    (
                        DVec3::new(x, y, ARCHES.z + n * DEEP * 0.5),
                        DVec3::new(PIER * 0.5, high * 0.5, DEEP * 0.25),
                    )
                };
                stone(half, &move |p| at + p);
            }
        }
    }
    let spring = ground(ARCHES.x) + RISE;
    let ring = 0.55;
    for bay in 0..3 {
        let middle = ARCHES.x + (f64::from(bay) + 0.5) * (SPAN + PIER);
        let wedges = 17;
        let inner = SPAN * 0.5;
        for n in 0..wedges {
            for side in [-0.5, 0.5] {
                let from = (f64::from(n) + 0.5) / f64::from(wedges) * PI;
                let half = DVec3::new(
                    PI / f64::from(wedges) * 0.5 * inner,
                    ring * 0.5,
                    DEEP * 0.25,
                );
                stone(half, &move |p| {
                    let turn = from + p.x / inner;
                    let reach = inner + ring * 0.5 + p.y;
                    let (sin, cos) = turn.sin_cos();
                    DVec3::new(
                        middle - cos * reach,
                        spring + sin * reach,
                        ARCHES.z + side * DEEP * 0.5 + p.z,
                    )
                });
            }
        }
    }
    // The walk along the top, and what is left of its wall.
    let length = 3.0 * (SPAN + PIER) + PIER;
    let slabs = 26;
    for n in 0..slabs {
        let wide = length / f64::from(slabs);
        let x = ARCHES.x - PIER * 0.5 + (f64::from(n) + 0.5) * wide;
        let y = spring + SPAN * 0.5 + ring + 0.17;
        stone(DVec3::new(wide * 0.5, 0.17, DEEP * 0.58), &move |p| {
            DVec3::new(x, y, ARCHES.z) + p
        });
        for row in 0..3 {
            if hash(i64::from(n), row, 0, 9) > 0.72 - row as f64 * 0.24 {
                continue;
            }
            let y = y + 0.34 + row as f64 * 0.3;
            let at = DVec3::new(x, y, ARCHES.z + DEEP * 0.4);
            stone(DVec3::new(wide * 0.48, 0.14, 0.17), &move |p| at + p);
        }
        // And between the arches, up to the slabs.
        let across = (x - ARCHES.x).rem_euclid(SPAN + PIER) - (SPAN + PIER) * 0.5;
        let reach = SPAN * 0.5 + ring;
        let low = (reach * reach - across * across).max(0.0).sqrt();
        let mut from = spring + low + 0.05;
        let to = spring + reach;
        while to - from > 0.18 {
            let high = (to - from).min(0.42);
            for side in [-0.5, 0.5] {
                let at = DVec3::new(x, from + high * 0.5, ARCHES.z + side * DEEP * 0.5);
                stone(DVec3::new(wide * 0.5, high * 0.5, DEEP * 0.25), &move |p| {
                    at + p
                });
            }
            from += high;
        }
    }
    vec![(Stuff::Stone, skin)]
}

// --- Railings ---------------------------------------------------------------------

pub fn railing(cells: (usize, usize)) -> Vec<(Stuff, Skin)> {
    let mut skin = Skin::default();
    let (from, to) = (-30.0, 30.0);
    let line = |t: f64, up: f64| {
        let x = from + (to - from) * t;
        // It doesn't follow every dent in the edge.
        let z = (0..5)
            .map(|n| edge(x + f64::from(n - 2) * 1.2))
            .sum::<f64>()
            / 5.0
            - 1.9;
        DVec3::new(x, grass(x, z) + up, z)
    };
    let worn = |t: f64, u: f64, seed: u64| {
        let (sin, cos) = (u * TAU).sin_cos();
        layers(DVec3::new(t * 900.0, sin * 1.5, cos * 1.5), 3, seed) * 0.0022
    };
    let (along, around) = cells;
    for (n, (up, radius)) in [(1.06, 0.024), (0.72, 0.014), (0.4, 0.014)]
        .into_iter()
        .enumerate()
    {
        skin.bar(
            (along, around),
            |t| line(t, up),
            |t, u| radius + worn(t, u, 200 + n as u64),
            0.4,
        );
    }
    let posts = 44;
    for post in 0..=posts {
        let t = f64::from(post) / f64::from(posts);
        let (low, high) = (line(t, -0.25), line(t, 1.1));
        let lean = (hash(i64::from(post), 0, 0, 3) - 0.5) * 0.05;
        skin.bar(
            (along / 45, around),
            |s| low.lerp(high, s) + DVec3::new(lean * s, 0.0, 0.0),
            |s, u| {
                // A foot, and a knob on top.
                let knob = (1.0 - ((s - 0.985) * 45.0).powi(2)).max(0.0).sqrt() * 0.018;
                0.019 + step(0.24, 0.18, s).max(0.0) * 0.012 + knob + worn(s, u, 300 + post as u64)
            },
            0.4,
        );
    }
    vec![(Stuff::Iron, skin)]
}

// --- Timber -----------------------------------------------------------------------

/// The boardwalk, from its near end to its far one.
pub const WALK: (f64, f64, f64) = (-27.0, -8.0, -9.5);

pub fn timber(cells: [usize; 3]) -> Vec<(Stuff, Skin)> {
    let mut skin = Skin::default();
    let mut beam = |at: DVec3, half: DVec3, seed: i64, turn: f64| {
        let from = DVec3::splat(seed as f64 * 5.7);
        let long = if half.x > half.z {
            DVec3::new(1.0, 14.0, 22.0)
        } else {
            DVec3::new(22.0, 14.0, 1.0)
        };
        let (sin, cos) = turn.sin_cos();
        skin.block(
            half,
            if half.x > half.z {
                [cells[2], cells[1], cells[0]]
            } else {
                cells
            },
            0.006,
            |p| {
                let q = p * long + from;
                let grain = layers(q * 1.6, 3, 401) * 0.006 - crack(q * 0.8, 402) * 0.009;
                let p = p
                    + DVec3::Y * grain * (p.y / half.y)
                    + DVec3::Y * (p.x * p.x + p.z * p.z) * 0.006;
                at + DVec3::new(p.x * cos - p.z * sin, p.y, p.x * sin + p.z * cos)
            },
            0.9,
        );
    };
    let (from, to, z) = WALK;
    let high = |x: f64| grass(x, z) + 0.34;
    let planks = 122;
    for n in 0..planks {
        // Two are missing.
        if n == 47 || n == 90 {
            continue;
        }
        let x = from + (to - from) * (f64::from(n) + 0.5) / f64::from(planks);
        let lift = hash(i64::from(n), 0, 0, 13) * 0.012;
        let turn = (hash(i64::from(n), 1, 0, 13) - 0.5) * 0.03;
        beam(
            DVec3::new(x, high(x) + lift, z),
            DVec3::new(0.07, 0.02, 0.95),
            i64::from(n),
            turn,
        );
    }
    for side in [-0.7, 0.7] {
        for n in 0..6 {
            let long = (to - from) / 6.0;
            let x = from + (f64::from(n) + 0.5) * long;
            let y = high(x) - 0.1;
            beam(
                DVec3::new(x, y, z + side),
                DVec3::new(long * 0.5, 0.07, 0.05),
                200 + i64::from(n),
                0.0,
            );
        }
    }
    vec![(Stuff::Timber, skin)]
}

// --- The boat ---------------------------------------------------------------------

/// Half the boat's length, its bow toward +X.
const HULL: f64 = 5.5;

fn hull(t: f64, s: f64) -> DVec3 {
    // `t` from stern to bow, `s` from one gunwale round the keel to the other.
    let x = (t * 2.0 - 1.0) * HULL;
    let full = (1.0 - (t * 2.0 - 0.75).powi(2) * 0.62).max(0.0);
    let beam = 1.55 * full.powf(0.6) * (1.0 - step(0.86, 1.0, t) * 0.985);
    let sheer = 0.95 + 0.5 * (t - 0.4).powi(2) * 2.2;
    let keel = -0.62 + 0.9 * step(0.8, 1.0, t).powi(2);
    let side = s * 2.0 - 1.0;
    let round = side.abs().powf(0.75);
    let y = keel + (sheer - keel) * round.powf(1.9);
    DVec3::new(x, y, side.signum() * beam * round.powf(0.55))
}

pub fn boat(cells: (usize, usize)) -> Vec<(Stuff, Skin)> {
    let (along, round) = cells;
    let mut paint = Skin::default();
    let mut wood = Skin::default();
    let mut iron = Skin::default();
    let shell = |u: f64, v: f64| {
        let (t, s) = (u.clamp(0.0, 1.0), v.clamp(0.0, 1.0));
        let p = hull(t, s);
        let out = DVec3::new(0.0, p.y * 0.3, p.z).normalize_or(DVec3::NEG_Y);
        // Overlapping strakes, and worn paint.
        let strake = ((s * 2.0 - 1.0).abs() * 9.0).fract();
        p + out * (strake * 0.022 + layers(p * 9.0, 3, 501) * 0.006) * (1.0 - step(0.9, 1.0, t))
    };
    paint.sheet(
        (along, round),
        shell,
        |u, v| DVec2::new(u * 11.0, v * 4.5) / 1.5,
        |_, _| true,
    );
    // Flat across the stern.
    paint.sheet(
        (round / 2, round / 6),
        |u, v| {
            let edge = shell(0.0, u);
            DVec3::new(
                edge.x - 0.01,
                edge.y + (hull(0.0, 0.0).y - edge.y) * (1.0 - v),
                edge.z,
            )
        },
        |u, v| DVec2::new(u * 3.0, v) / 1.5,
        |_, _| true,
    );
    wood.sheet(
        (along, round / 2),
        |u, v| {
            let t = u.clamp(0.0, 1.0);
            let rim = hull(t, 1.0);
            let z = (1.0 - v.clamp(0.0, 1.0) * 2.0) * (rim.z - 0.02).max(0.0);
            let seam = crack(DVec3::new(0.0, z * 5.0, 0.5), 511) * 0.004;
            let grain = layers(DVec3::new(rim.x * 1.5, z * 30.0, 0.0), 3, 512) * 0.004;
            DVec3::new(
                rim.x,
                rim.y - 0.22 + 0.05 * (1.0 - (v * 2.0 - 1.0).powi(2)) + grain - seam,
                z,
            )
        },
        |u, v| DVec2::new(u * 11.0, v * 3.0) / 0.9,
        |_, _| true,
    );
    for side in [0.0, 1.0] {
        wood.bar(
            (along, (along / 20).clamp(5, 20)),
            |t| shell(t * 0.985, side) + DVec3::Y * 0.02,
            |_, _| 0.045,
            0.9,
        );
    }
    let bar = |skin: &mut Skin, a: DVec3, b: DVec3, sag: f64, wide: f64, cells: usize| {
        skin.bar(
            ((cells * along / 420).max(4), (18 * along / 420).max(5)),
            |t| a.lerp(b, t) - DVec3::Y * sag * 4.0 * t * (1.0 - t),
            |t, u| {
                let (sin, cos) = (u * TAU).sin_cos();
                let twist =
                    layers(DVec3::new(t * 240.0, sin * 2.0, cos * 2.0), 2, 521) * wide * 0.16;
                wide * (1.0 - 0.3 * t) + twist
            },
            0.6,
        );
    };
    let foot = DVec3::new(0.9, 0.6, 0.0);
    let top = DVec3::new(0.7, 7.4, 0.0);
    bar(&mut wood, foot, top, 0.0, 0.085, 420);
    bar(
        &mut wood,
        DVec3::new(0.75, 1.75, 0.0),
        DVec3::new(-4.3, 2.15, 0.25),
        0.0,
        0.055,
        300,
    );
    for (end, high) in [
        (hull(1.0, 0.5) + DVec3::new(-0.1, 0.9, 0.0), 0.97),
        (hull(0.02, 0.5) + DVec3::new(0.1, 1.3, 0.0), 0.97),
        (hull(0.5, 0.0) + DVec3::new(0.0, 0.05, 0.0), 0.88),
        (hull(0.5, 1.0) + DVec3::new(0.0, 0.05, 0.0), 0.88),
    ] {
        bar(&mut iron, foot.lerp(top, high), end, 0.03, 0.011, 380);
    }
    // A wheelhouse.
    let house = DVec3::new(-2.5, 1.55, 0.0);
    paint.block(
        DVec3::new(0.85, 0.8, 0.72),
        [round / 3; 3],
        0.05,
        |p| {
            house
                + p * DVec3::new(1.0 - p.y * 0.06, 1.0, 1.0 - p.y * 0.08)
                + p.normalize_or_zero() * layers(p * 9.0, 3, 531) * 0.006
        },
        1.5,
    );
    wood.block(
        DVec3::new(0.98, 0.04, 0.84),
        [round / 3, 10, round / 3],
        0.02,
        |p| {
            house
                + DVec3::Y * (0.84 - p.x * p.x * 0.05)
                + p
                + DVec3::Y * layers(p * DVec3::new(2.0, 1.0, 20.0), 3, 541) * 0.005
        },
        0.9,
    );
    vec![
        (Stuff::Paint, paint),
        (Stuff::Timber, wood),
        (Stuff::Iron, iron),
    ]
}

// --- Materials --------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stuff {
    Rock,
    Turf,
    Stone,
    Iron,
    Timber,
    Paint,
}

const SIDE: usize = 512;

impl Stuff {
    fn name(self) -> &'static str {
        match self {
            Self::Rock => "Cliff rock",
            Self::Turf => "Turf",
            Self::Stone => "Masonry",
            Self::Iron => "Rusty iron",
            Self::Timber => "Weathered timber",
            Self::Paint => "Hull paint",
        }
    }

    /// Height, colour and roughness at a place on the tile. All of it repeats
    /// after one.
    fn look(self, u: f64, v: f64) -> (f64, [f64; 3], f64) {
        // On a torus, so that the noise meets itself.
        let ((su, cu), (sv, cv)) = ((u * TAU).sin_cos(), (v * TAU).sin_cos());
        let round = |size: f64, wide: f64, seed: u64, count: u32| {
            let p = DVec3::new(cu * size * wide, su * size * wide, cv * size);
            let q = DVec3::new(sv * size, cv * size * 0.7, su * size * wide);
            layers(p, count, seed) + layers(q, count, seed + 40)
        };
        let mix = |a: [f64; 3], b: [f64; 3], t: f64| {
            let t = t.clamp(0.0, 1.0);
            std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
        };
        let big = round(1.2, 1.0, 601, 4);
        let small = round(6.0, 1.0, 602, 5);
        match self {
            Self::Rock => {
                let tone = mix(
                    [0.27, 0.25, 0.22],
                    [0.47, 0.43, 0.36],
                    0.5 + big * 0.5 + small * 0.35,
                );
                (
                    small + big,
                    mix(tone, [0.45, 0.42, 0.25], (big - 0.25) * 1.5),
                    0.86,
                )
            }
            Self::Turf => {
                let blades = round(14.0, 1.0, 603, 3);
                let tone = mix(
                    [0.13, 0.20, 0.06],
                    [0.36, 0.40, 0.15],
                    0.5 + blades * 0.6 + big * 0.4,
                );
                (
                    blades * 1.4 + small * 0.5,
                    mix(tone, [0.42, 0.36, 0.2], big * 0.9 - 0.2),
                    0.95,
                )
            }
            Self::Stone => {
                let pits = round(11.0, 1.0, 604, 3);
                let tone = mix(
                    [0.38, 0.35, 0.30],
                    [0.55, 0.51, 0.43],
                    0.5 + big * 0.5 + pits * 0.4,
                );
                (
                    pits + small * 0.5,
                    mix(tone, [0.34, 0.37, 0.24], big * 1.1 - 0.15),
                    0.9,
                )
            }
            Self::Iron => {
                let rust = (0.5 + small * 0.9 + big * 0.5).clamp(0.0, 1.0);
                (
                    small,
                    mix([0.13, 0.13, 0.14], [0.42, 0.20, 0.09], rust),
                    0.45 + rust * 0.45,
                )
            }
            Self::Timber => {
                let lines = round(7.0, 0.12, 605, 4);
                let tone = mix(
                    [0.26, 0.23, 0.19],
                    [0.55, 0.50, 0.43],
                    0.5 + lines * 0.9 + small * 0.25,
                );
                (lines * 1.5 + small * 0.25, tone, 0.82)
            }
            Self::Paint => {
                let chips = step(0.5, 0.56, small * 0.8 + big * 0.6);
                let tone = mix([0.10, 0.26, 0.33], [0.16, 0.35, 0.42], 0.5 + small);
                (
                    small * 0.2 - chips * 0.5,
                    mix(tone, [0.5, 0.46, 0.4], chips),
                    0.42 + chips * 0.4,
                )
            }
        }
    }

    /// Colour, bumps and roughness, as PNG.
    fn pictures(self) -> [Vec<u8>; 3] {
        let at = |x: usize, y: usize| {
            self.look(
                (x % SIDE) as f64 / SIDE as f64,
                (y % SIDE) as f64 / SIDE as f64,
            )
        };
        let mut all = vec![(0.0, [0.0; 3], 0.0); SIDE * SIDE];
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        let rows = SIDE.div_ceil(cores);
        std::thread::scope(|threads| {
            for (part, rows_of) in all.chunks_mut(SIDE * rows).enumerate() {
                threads.spawn(move || {
                    for (n, slot) in rows_of.iter_mut().enumerate() {
                        *slot = at(n % SIDE, part * rows + n / SIDE);
                    }
                });
            }
        });
        let high = |x: usize, y: usize| all[(y % SIDE) * SIDE + x % SIDE].0;
        let byte = |v: f64| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        // From light as it is to light as a screen has it, near enough.
        let shown = |v: f64| byte(v.max(0.0).powf(1.0 / 2.2));
        let (mut colour, mut bumps, mut rough) = (Vec::new(), Vec::new(), Vec::new());
        let metal = if self == Self::Iron { 0.75 } else { 0.0 };
        for y in 0..SIDE {
            for x in 0..SIDE {
                let (_, tone, r) = all[y * SIDE + x];
                colour.extend(tone.map(shown));
                let slope = DVec3::new(
                    high(x + SIDE - 1, y) - high(x + 1, y),
                    high(x, y + 1) - high(x, y + SIDE - 1),
                    2.2,
                )
                .normalize();
                bumps.extend(slope.to_array().map(|v| byte(v * 0.5 + 0.5)));
                rough.extend([0, byte(r), byte(metal * (1.1 - r))]);
            }
        }
        [colour, bumps, rough].map(|pixels| {
            let mut out = Vec::new();
            PngEncoder::new(&mut out)
                .write_image(&pixels, SIDE as u32, SIDE as u32, ExtendedColorType::Rgb8)
                .expect("writing to memory");
            out
        })
    }
}

// --- glTF -------------------------------------------------------------------------

/// A `.glb` of `skins`. It is turned half about, because a model's front is
/// +Z and an actor's is -Z, so that in the scene it stands as it was made.
pub fn glb(name: &str, skins: &[(Stuff, Skin)], looks: bool) -> Vec<u8> {
    let mut bin: Vec<u8> = Vec::new();
    let (mut views, mut accessors) = (Vec::new(), Vec::new());
    let (mut primitives, mut materials) = (Vec::new(), Vec::new());
    let (mut images, mut textures) = (Vec::new(), Vec::new());
    let mut view = |bytes: &[u8]| {
        bin.resize(bin.len().next_multiple_of(4), 0);
        views.push(json!({"buffer": 0, "byteOffset": bin.len(), "byteLength": bytes.len()}));
        bin.extend_from_slice(bytes);
        views.len() - 1
    };
    let floats = |values: &mut dyn Iterator<Item = f64>| -> Vec<u8> {
        values.flat_map(|v| (v as f32).to_le_bytes()).collect()
    };
    let turned = |v: &DVec3| [-v.x, v.y, -v.z];
    for (n, (stuff, skin)) in skins.iter().enumerate() {
        let count = skin.places.len();
        let places: Vec<[f64; 3]> = skin.places.iter().map(turned).collect();
        let bound = |pick: fn(f32, f32) -> f32, from: f32| -> Vec<f32> {
            (0..3)
                .map(|i| places.iter().fold(from, |m, p| pick(m, p[i] as f32)))
                .collect()
        };
        let mut add = |bytes: Vec<u8>, more: Value| {
            let mut row = more;
            row["bufferView"] = json!(view(&bytes));
            accessors.push(row);
            accessors.len() - 1
        };
        let position = add(
            floats(&mut places.iter().flatten().copied()),
            json!({"componentType": 5126, "type": "VEC3", "count": count,
                "min": bound(f32::min, f32::MAX), "max": bound(f32::max, f32::MIN)}),
        );
        let normal = add(
            floats(&mut skin.normals.iter().flat_map(turned)),
            json!({"componentType": 5126, "type": "VEC3", "count": count}),
        );
        let uv = add(
            floats(&mut skin.uvs.iter().flat_map(|v| v.to_array())),
            json!({"componentType": 5126, "type": "VEC2", "count": count}),
        );
        let faces = add(
            skin.faces
                .iter()
                .flatten()
                .flat_map(|i| i.to_le_bytes())
                .collect(),
            json!({"componentType": 5125, "type": "SCALAR", "count": skin.faces.len() * 3}),
        );
        primitives.push(json!({
            "attributes": {"POSITION": position, "NORMAL": normal, "TEXCOORD_0": uv},
            "indices": faces, "material": n,
        }));
        let mut material = json!({"name": stuff.name(), "pbrMetallicRoughness": {"roughnessFactor": 0.9, "metallicFactor": 0.0}});
        if looks {
            let first = images.len();
            for picture in stuff.pictures() {
                images.push(json!({"bufferView": view(&picture), "mimeType": "image/png"}));
                textures.push(json!({"source": images.len() - 1, "sampler": 0}));
            }
            material = json!({
                "name": stuff.name(),
                "pbrMetallicRoughness": {
                    "baseColorTexture": {"index": first},
                    "metallicRoughnessTexture": {"index": first + 2},
                },
                "normalTexture": {"index": first + 1},
            });
        }
        materials.push(material);
    }
    let mut doc = json!({
        "asset": {"version": "2.0", "generator": "Blockloom"},
        "scene": 0, "scenes": [{"nodes": [0]}],
        "nodes": [{"name": name, "mesh": 0}],
        "meshes": [{"name": name, "primitives": primitives}],
        "materials": materials,
        "accessors": accessors, "bufferViews": views,
        "buffers": [{"byteLength": bin.len()}],
    });
    if looks {
        doc["images"] = json!(images);
        doc["textures"] = json!(textures);
        doc["samplers"] =
            json!([{"wrapS": 10497, "wrapT": 10497, "magFilter": 9729, "minFilter": 9987}]);
    }
    let mut text = doc.to_string().into_bytes();
    text.resize(text.len().next_multiple_of(4), b' ');
    bin.resize(bin.len().next_multiple_of(4), 0);
    let mut out = Vec::with_capacity(28 + text.len() + bin.len());
    out.extend(b"glTF");
    out.extend(2u32.to_le_bytes());
    out.extend((28 + text.len() as u32 + bin.len() as u32).to_le_bytes());
    for (kind, part) in [(b"JSON", &text), (b"BIN\0", &bin)] {
        out.extend((part.len() as u32).to_le_bytes());
        out.extend(kind);
        out.extend(part);
    }
    out
}
