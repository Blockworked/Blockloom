//! Suspended terrain uses sparse vertical runs. The valley and the air gap never
//! have to be sampled to visit a sky block.
use super::{
    hash,
    watershed::{field, ramp},
};
use crate::grid::Block;

pub(crate) const HEIGHT: i32 = 3072;
pub(crate) fn hub(seed: u32) -> [i32; 3] {
    let h = hash(seed, 94, 82, 45);
    [
        (h % 441) as i32 - 220,
        1480 + ((h >> 9) % 41) as i32,
        -160 - ((h >> 16) % 261) as i32,
    ]
}
const HOME: i32 = 8208;
const CELL: i32 = 768;
const MARBLE: Block = 21;
const BRASS: Block = 11;
const PATINA: Block = 13;
const LIGHT: Block = 7;
const SLATE: Block = 8;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Orrery,
    Grove,
    Tarn,
    Spire,
    Tor,
    Shrine,
    Frost,
    Garden,
    Shard,
}
use Kind::*;
#[derive(Clone, Copy)]
struct Isle {
    x: i32,
    y: i32,
    z: i32,
    rx: i32,
    rz: i32,
    kind: Kind,
}

impl Isle {
    const fn new(x: i32, y: i32, z: i32, rx: i32, rz: i32, kind: Kind) -> Self {
        Self {
            x,
            y,
            z,
            rx,
            rz,
            kind,
        }
    }
    fn covers(self, x: i32, z: i32, pad: i32) -> bool {
        (x - self.x).abs() <= self.rx * 5 / 4 + pad && (z - self.z).abs() <= self.rz * 5 / 4 + pad
    }
}

// Reserve the annulus from 145 to 194 for the three flight paths.
fn court(seed: u32, mut visit: impl FnMut(Isle)) {
    let h = hash(seed, 2, 444, 0);
    let y = hub(seed)[1];
    visit(Isle::new(
        0,
        y,
        0,
        97 + (h % 18) as i32,
        90 + ((h >> 6) % 23) as i32,
        Orrery,
    ));
    let count = 7 + ((h >> 12) % 4) as i32;
    for j in 0..count {
        let k = hash(seed, j, 53, 27);
        let phase = (h % 8192) as f32 / 8192.;
        let angle =
            std::f32::consts::TAU * (phase + (j as f32 + super::unit(k) * 0.32) / count as f32);
        let (s, c) = angle.sin_cos();
        let r = 35 + (k % 31) as i32;
        let dist = (205 + r * 5 / 4 + ((k >> 7) % 14) as i32) as f32;
        let rise = 28 + ((k >> 14) % 143) as i32;
        let kind =
            [Tarn, Spire, Grove, Shrine, Frost, Garden, Tor][(j as usize + (h % 7) as usize) % 7];
        let high = kind == Frost || kind != Tarn && k & 256 == 0;
        visit(Isle::new(
            (c * dist).round() as i32,
            y + if high { rise } else { -rise },
            (s * dist).round() as i32,
            r,
            r * 4 / 5,
            kind,
        ));
        if !k.is_multiple_of(4) {
            let (s, c) = (angle + 0.31).sin_cos();
            visit(Isle::new(
                (c * 222.) as i32,
                y + ((k >> 19) % 105) as i32 - 51,
                (s * 222.) as i32,
                10 + (k % 10) as i32,
                11,
                Shard,
            ));
        }
    }
}

// Each archipelago fits inside its cell, including noisy shorelines and outliers.
fn group(seed: u32, a: i32, b: i32, visit: impl FnMut(Isle)) {
    // Hundreds of adjacent columns visit the same archipelago.
    type GroupCache = (Option<(u32, i32, i32)>, Vec<Isle>);
    thread_local! {
        static GROUP: std::cell::RefCell<GroupCache> = Default::default();
    }
    GROUP.with_borrow_mut(|(key, isles)| {
        if *key != Some((seed, a, b)) {
            isles.clear();
            generate_group(seed, a, b, |i| isles.push(i));
            *key = Some((seed, a, b));
        }
        isles.iter().copied().for_each(visit);
    })
}
fn generate_group(seed: u32, a: i32, b: i32, mut visit: impl FnMut(Isle)) {
    if a == 0 && b == 0 {
        court(seed, visit);
        return;
    }
    let h = hash(seed ^ 0xbb31, a, 0, b);
    if h.is_multiple_of(7) {
        return;
    }
    let x = a * CELL + (h % 259) as i32 - 129;
    let z = b * CELL + ((h >> 9) % 259) as i32 - 129;
    let y = 1200 + ((h >> 18) % 601) as i32;
    let k = hash(seed, a, 42, b);
    let kind = match k % 9 {
        0 if y > 1480 => Frost,
        0 | 1 => Grove,
        2 | 3 => Tarn,
        4 => Spire,
        5 => Shrine,
        6 => Tor,
        7 => Garden,
        _ => {
            if y > 1630 {
                Frost
            } else {
                Grove
            }
        }
    };
    let r = 38 + ((k >> 8) % 60) as i32;
    visit(Isle::new(x, y, z, r, 30 + ((k >> 16) % 58) as i32, kind));
    for i in 0..(2 + k % 4) {
        let t = hash(k, a, i as i32, b);
        let (sin, cos) = (i as f32 * 2.4 + (h % 628) as f32 * 0.01).sin_cos();
        let d = 149. + (t % 42) as f32;
        let s = 9 + ((t >> 10) % 27) as i32;
        let kind = match (t >> 5) % 6 {
            0 if s > 22 => Shrine,
            1 if s > 20 => Garden,
            2 => Tor,
            _ => Shard,
        };
        let rise = 34 + ((t >> 17) % 93) as i32;
        visit(Isle::new(
            x + (cos * d) as i32,
            (y + if i % 2 == 0 { rise } else { -rise }).max(1110),
            z + (sin * d) as i32,
            s,
            s * 4 / 5,
            kind,
        ));
    }
}
fn group_at(x: i32, z: i32) -> (i32, i32) {
    (
        (x + CELL / 2).div_euclid(CELL),
        (z + CELL / 2).div_euclid(CELL),
    )
}

#[cfg_attr(not(feature = "engine"), allow(dead_code))]
pub(crate) fn intersects(seed: u32, x: i32, z: i32, width: i32) -> bool {
    overlaps(seed, x, z, width, 0, HEIGHT)
}
pub(crate) fn overlaps(seed: u32, x: i32, z: i32, width: i32, lo: i32, hi: i32) -> bool {
    let [cx, _, cz] = hub(seed);
    let x = x - HOME - cx;
    let z = z - HOME - cz;
    let (a, b) = group_at(x, z);
    let (c, d) = group_at(x + width, z + width);
    let mut hit = false;
    for u in a..=c {
        for v in b..=d {
            group(seed, u, v, |i| {
                hit |= lo <= i.y + 68
                    && hi >= i.y - i.rx - 50
                    && i.covers(x + width / 2, z + width / 2, width / 2 + 1)
            });
        }
    }
    hit
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Run {
    pub lo: i32,
    pub hi: i32,
    pub id: Block,
}
#[derive(Default, Debug)]
pub(crate) struct Column(pub Vec<Run>);
impl Column {
    fn add(&mut self, lo: i32, hi: i32, id: Block) {
        if hi < lo {
            return;
        }
        debug_assert!(self.0.last().is_none_or(|r| r.hi < lo));
        self.0.push(Run { lo, hi, id });
    }
    pub fn sample(&self, y: i32) -> Block {
        self.0
            .iter()
            .find(|r| r.lo <= y && y <= r.hi)
            .map_or(0, |r| r.id)
    }
    pub fn top(&self) -> Option<i32> {
        self.0.last().map(|r| r.hi)
    }
    #[cfg_attr(not(feature = "engine"), allow(dead_code))]
    pub fn edit(&mut self, y: i32, id: Block) {
        let i = self.0.partition_point(|r| r.hi < y);
        if let Some(&run) = self.0.get(i).filter(|r| r.lo <= y) {
            self.0.remove(i);
            if y < run.hi {
                self.0.insert(i, Run { lo: y + 1, ..run });
            }
            if y > run.lo {
                self.0.insert(i, Run { hi: y - 1, ..run });
            }
        }
        if id != 0 {
            let i = self.0.partition_point(|r| r.hi < y);
            self.0.insert(i, Run { lo: y, hi: y, id });
        }
    }
}

fn site(seed: u32, x: i32, z: i32) -> Option<(Isle, i32, i32, f32)> {
    let [cx, _, cz] = hub(seed);
    let x = x - HOME - cx;
    let z = z - HOME - cz;
    let (a, b) = group_at(x, z);
    let mut found = None;
    group(seed, a, b, |i| {
        if !i.covers(x, z, 0) {
            return;
        }
        let (u, v) = (x - i.x, z - i.z);
        let (p, q) = (u as f32 / i.rx as f32, v as f32 / i.rz as f32);
        if p * p + q * q > 1.56 {
            return;
        }
        let wave = |n, s| field(seed ^ n, x as f32, z as f32, s);
        let d = (p * p + q * q).sqrt()
            + 0.16 * wave(158, i.rx as f32 * 0.48)
            + 0.051 * wave(328, 13.)
            + 0.012 * wave(124, 5.);
        if d < 1. && found.is_none() {
            found = Some((i, u, v, d));
        }
    });
    found
}
#[cfg_attr(not(feature = "engine"), allow(dead_code))]
pub(crate) fn name(seed: u32, x: i32, z: i32) -> &'static str {
    match site(seed, x, z).map(|v| v.0.kind) {
        Some(Orrery) => "The Orrery",
        Some(Tarn) => "Mirror tarn",
        Some(Frost) => "Rime shelf",
        Some(Spire) => "Signal tower",
        Some(Tor) => "Basalt teeth",
        Some(Shrine) => "Broken gate",
        Some(Grove) => "Hanging forest",
        Some(Garden) => "Sun garden",
        Some(Shard) => "Driftstone",
        None => "Open sky",
    }
}

fn surface(seed: u32, i: Isle, x: i32, z: i32) -> i32 {
    let (p, q) = ((x + i.x) as f32, (z + i.z) as f32);
    let n = |k, s| field(seed ^ k, p, q, s);
    let d = (x as f32).hypot(z as f32);
    let rolls = 5. * n(36, 22.) + 2.3 * n(38, 8.) + n(63, 4.);
    let hill = match i.kind {
        Orrery => {
            let garden = ramp(32., 53., d) * ramp(10., 18., x.abs().min(z.abs()) as f32);
            garden * (rolls + 6. + 13. * n(597, 39.))
        }
        Tarn => (d / i.rz.min(i.rx) as f32 - 0.38) * 12. + rolls * 0.62,
        Tor | Frost => {
            (1. - d / i.rx as f32).max(0.) * (18. + 22. * n(136, 14.).abs()) + rolls * 1.5
        }
        Shrine | Spire => ramp(12., 26., d) * rolls,
        Garden => rolls * 0.53,
        Grove => rolls + 6. * n(698, 32.),
        Shard => rolls * 0.4,
    };
    i.y + hill.round() as i32
}

pub(crate) fn column(seed: u32, x: i32, z: i32) -> Column {
    let mut c = Column::default();
    let Some((i, u, v, d)) = site(seed, x, z) else {
        return c;
    };
    let h = surface(seed, i, u, v);
    let n = |k, s| field(seed ^ k, x as f32, z as f32, s);
    let ribs = 1. - n(72, 23.).abs();
    let depth =
        (i.rx as f32 * (1. - d).min(1.).powf(0.78) * (0.56 + 0.30 * ribs + 0.16 * n(24, 27.))
            + 3.
            + 6. * n(17, 5.).abs()) as i32;
    let bottom = i.y.min(h) - depth;
    let floor = if i.kind == Tarn { h.max(i.y - 6) } else { h };
    let stone = if matches!(i.kind, Tor | Shard) { 22 } else { 1 };
    let rockline = (bottom + depth / 4 + (n(28, 6.) * 3.) as i32).min(floor - 4);
    // Crystalline veins hang underneath the keels, away from the turf.
    let vein = n(83, 8.);
    if vein > 0.54 && depth > 10 {
        let point = bottom - ((vein - 0.54) * 42.) as i32 - 1;
        c.add(point, point, if vein > 0.81 { LIGHT } else { 27 });
        c.add(point + 1, bottom - 1, if vein > 0.74 { 27 } else { PATINA });
    }
    c.add(bottom, rockline, if n(68, 13.) > 0.27 { 18 } else { 22 });
    c.add(rockline.max(bottom - 1) + 1, floor - 4, stone);
    let soil = match i.kind {
        Frost => 17,
        Tor => 22,
        Shard => {
            if n(302, 7.) > 0. {
                15
            } else {
                8
            }
        }
        Tarn if h <= i.y + 1 => 4,
        Grove => 15,
        Garden => 16,
        _ => 3,
    };
    c.add(
        (floor - 3).max(bottom),
        floor - 1,
        if matches!(soil, 17 | 22 | 8) {
            stone
        } else {
            2
        },
    );
    let path = i.kind == Orrery && (u.abs().min(v.abs()) <= 3 || (u * u + v * v - 625).abs() < 74);
    c.add(
        floor,
        floor,
        if path {
            if u.abs().min(v.abs()) == 3 {
                BRASS
            } else {
                MARBLE
            }
        } else {
            soil
        },
    );
    if i.kind == Tarn && h < i.y {
        c.add(floor + 1, i.y, 28);
    } else if let Some((base, style)) = building(seed, i, u, v) {
        style.stamp(&mut c, base);
    } else if matches!(i.kind, Orrery | Grove | Garden | Tarn | Frost) && !path {
        grove(&mut c, seed, i, u, v, h);
    } else if matches!(i.kind, Tor | Shard) && n(558, 6.) > 0.56 {
        let lens = ((n(558, 6.) - 0.56) * 32.) as i32;
        c.add(h + 1, h + lens, if i.kind == Tor { 18 } else { 27 });
        if lens >= 10 {
            c.add(h + lens + 1, h + lens + 1, LIGHT);
        }
    }
    c
}

// Columns of a landmark are compiled once, including the walkable openings.
type Plan = std::collections::HashMap<(i32, i32), Column>;
fn plan(r: i32, height: i32, block: impl Fn(i32, i32, i32) -> Block) -> Plan {
    let mut out = Plan::new();
    for x in -r..=r {
        for z in -r..=r {
            let mut c = Column::default();
            for y in 1..=height {
                let id = block(x, y, z);
                if id == 0 {
                    continue;
                }
                if let Some(last) = c.0.last_mut()
                    && last.id == id
                    && last.hi == y - 1
                {
                    last.hi = y;
                } else {
                    c.add(y, y, id);
                }
            }
            if !c.0.is_empty() {
                out.insert((x, z), c);
            }
        }
    }
    out
}
impl Column {
    fn stamp(&self, c: &mut Column, base: i32) {
        for r in &self.0 {
            c.add(base + r.lo, base + r.hi, r.id);
        }
    }
}

fn building(seed: u32, i: Isle, x: i32, z: i32) -> Option<(i32, &'static Column)> {
    use std::sync::LazyLock;
    static COURTYARDS: [std::sync::OnceLock<Plan>; 16] = [const { std::sync::OnceLock::new() }; 16];
    static TOWER: LazyLock<Plan> = LazyLock::new(|| plan(8, 32, tower));
    static GATE: LazyLock<Plan> = LazyLock::new(|| plan(10, 20, gate));
    let h = hash(seed, i.x, i.y, i.z);
    let x = if h & 1 == 0 { x } else { -x };
    let arm = 51 + ((h >> if x < 0 { 1 } else { 6 }) % 16) as i32;
    let arch = 56 + ((h >> if z < 0 { 10 } else { 15 }) % 10) as i32;
    let p = match i.kind {
        Orrery if x.abs() <= 32 && z.abs() <= 32 && x * x + z * z <= 32 * 32 => {
            let variant = (h >> 24 & 15) as i32;
            COURTYARDS[variant as usize]
                .get_or_init(|| plan(32, 58, |x, y, z| orrery(x, y, z, variant)))
                .get(&(x, z))
        }
        Orrery if z.abs() <= 8 && (x.abs() - arm).abs() <= 8 => TOWER.get(&(x.abs() - arm, z)),
        Orrery if x.abs() <= 10 && (z.abs() - arch).abs() <= 10 => GATE.get(&(x, z.abs() - arch)),
        Spire => TOWER.get(&(x, z)),
        Shrine => GATE.get(&(x, z)),
        _ => None,
    };
    p.map(|c| (i.y, c))
}
fn orrery(x: i32, y: i32, z: i32, variant: i32) -> Block {
    let inclination = 2 + variant % 4;
    let tilt = 2 + (variant >> 2);

    let (a, b) = (x.abs(), z.abs());
    let r2 = x * x + z * z;
    let shaft = a.max(b);
    let dy = (y - 31).abs();
    let band = |d: i32, r: i32| (r * r - r..=r * r + r).contains(&d);
    // Three inclined brass meridians around an eight-point sun.
    if (z.abs() <= 1 && band(x * x + dy * dy, 23))
        || ((inclination * x + 2 * z).abs() <= 4 && band(r2 + dy * dy, 18))
        || ((y - 31 - x / tilt).abs() <= 1 && band(r2, 20))
    {
        return if (dy + shaft) % 8 == 0 {
            LIGHT
        } else if (inclination * x + 2 * z).abs() <= 4 {
            PATINA
        } else {
            BRASS
        };
    }
    if a + b + dy <= 7 || (a + b + dy <= 12 && a + b + dy - shaft.max(dy) <= 1) {
        return if a + b + dy <= 5 || (a + b + dy) % 3 == 0 {
            LIGHT
        } else {
            14
        };
    }
    if y <= 5 && r2 <= (21 - y) * (21 - y) {
        return if band(r2, 21 - y) || y == 5 && band(r2, 12) {
            BRASS
        } else if y == 5 && (a == b || a.min(b) == 0 || r2 <= 25) {
            PATINA
        } else {
            MARBLE
        };
    }
    if y <= 10 && shaft <= 15 - y {
        return if y == 10 {
            LIGHT
        } else if y % 3 == 0 {
            BRASS
        } else {
            SLATE
        };
    }
    // An open arcade around the instrument, with clear approaches along both axes.
    let p = (a - 21)
        .abs()
        .max((b - 12).abs())
        .min((a - 12).abs().max((b - 21).abs()));
    if p <= 2 && y <= 20 {
        return match y {
            1 | 2 | 16 | 18 => SLATE,
            3 | 15 | 19 => BRASS,
            17 | 20 => LIGHT,
            _ if p == 2 => 0,
            _ => MARBLE,
        };
    }
    if (22 * 22..=26 * 26).contains(&r2) && a.min(b) > 6 && (15..=17).contains(&y) {
        return if y == 16 { BRASS } else { PATINA };
    }
    if a.min(b) == 7 && (21..=26).contains(&shaft) && y <= if shaft == 23 { 13 } else { 3 } {
        return if y == 13 { LIGHT } else { MARBLE };
    }
    0
}

fn tower(x: i32, y: i32, z: i32) -> Block {
    let (a, b) = (x.abs(), z.abs());
    let r = a.max(b);
    if y >= 30 && r == 0 {
        return if y == 32 { LIGHT } else { BRASS };
    }
    if (22..=29).contains(&y) && r <= (29 - y).max(1) {
        return if a == b || y == 22 { BRASS } else { PATINA };
    }
    if y < 3 && r <= 7 - y {
        return SLATE;
    }
    if y == 16 && r <= 7 || y == 17 && r <= 6 {
        return BRASS;
    }
    if (18..=21).contains(&y) && r <= 2 {
        return LIGHT;
    }
    if y <= 21 && a == b && r == 4 {
        return if y % 7 == 0 { BRASS } else { MARBLE };
    }
    if y <= 15 && r == 4 && (a.min(b) >= 2 || (8..11).contains(&y)) {
        return if y % 5 == 0 { PATINA } else { MARBLE };
    }
    if y <= 15 && r <= 3 {
        return if y % 4 == 0 { BRASS } else { SLATE };
    }
    0
}
fn gate(x: i32, y: i32, z: i32) -> Block {
    let (a, b) = (x.abs(), z.abs());
    if b > 2 {
        return 0;
    }
    if y <= 2 && (4..=9).contains(&a) {
        return SLATE;
    }
    if (a - 6).abs() <= 1 && b <= 1 && y <= 14 {
        return if y % 6 == 0 { BRASS } else { MARBLE };
    }
    if y > 9 && y <= 16 && a <= if y == 15 { 10 } else { 8 } && a >= 14 - y {
        return if y == 16 {
            PATINA
        } else if y == 15 {
            BRASS
        } else {
            MARBLE
        };
    }
    if y == 17 && a < 3 || y == 18 && a == 0 {
        return LIGHT;
    }
    0
}
fn grove(c: &mut Column, seed: u32, i: Isle, u: i32, v: i32, h: i32) {
    let (a, b) = (u.div_euclid(11), v.div_euclid(11));
    let t = hash(seed ^ i.x as u32, a, i.z, b);
    let x = a * 11 + 4 + (t % 3) as i32;
    let z = b * 11 + 4 + ((t >> 3) % 3) as i32;
    let (dx, dz) = ((u - x).abs(), (v - z).abs());
    if i.kind == Orrery && (x.abs().min(z.abs()) < 15 || x * x + z * z < 37 * 37)
        || (x as f32 / i.rx as f32).hypot(z as f32 / i.rz as f32) > 0.8
        || (t >> 9) % 10
            >= match i.kind {
                Grove => 9,
                Garden => 3,
                Frost => 4,
                _ => 6,
            }
    {
        return;
    }
    let root = surface(seed, i, x, z);
    if i.kind == Tarn && root <= i.y {
        return;
    }
    let crown = root + 6 + ((t >> 16) % 6) as i32;
    let a = dx.max(dz) + (dx + dz) / 5;
    let (spread, height) = match i.kind {
        Frost => (3, 6 - a * 2),
        Garden => (3, 2 - a / 2),
        Grove => (4, 4 - a / 2),
        _ => (4, 3 - a / 2),
    };
    if a > spread {
        return;
    }
    let trunk = if a == 0 { crown } else { h };
    if a == 0 {
        c.add(h + 1, crown, if i.kind == Garden { 19 } else { 5 });
    }
    let bottom = if i.kind == Grove && a >= 3 {
        crown - 3 - ((t >> 20) % 4) as i32
    } else {
        crown - 2 + a / 2
    };
    c.add((trunk + 1).max(bottom), crown + height, 6);
    if i.kind == Frost && crown + height > h {
        c.add(crown + height + 1, crown + height + 1, 17);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Grid, worldgen::Worldgen};
    #[test]
    fn different_skies_keep_the_landing_and_ship_lanes_clear() {
        let mut hubs = std::collections::BTreeSet::new();
        for seed in 0..40 {
            let [x, y, z] = hub(seed);
            hubs.insert([x, y, z]);
            let (x, z) = (x + HOME, z + HOME);
            assert_eq!(column(seed, x, z + 44).top(), Some(y));
            let mut kinds = vec![];
            group(seed, 0, 0, |i| kinds.push(i.kind));
            for k in [Orrery, Tarn, Frost, Shrine, Grove, Spire] {
                assert!(kinds.contains(&k));
            }
            for j in 0..180 {
                let (s, c) = (j as f32 * std::f32::consts::PI / 90.).sin_cos();
                for r in [142., 158., 176., 193.] {
                    assert!(
                        site(seed, x + (r * c).round() as i32, z + (r * s).round() as i32)
                            .is_none()
                    );
                }
            }
        }
        assert!(hubs.len() > 36);
    }
    #[test]
    fn signed_pages_and_edited_sky_survive_reload() {
        let seed = 15679;
        let wg = Worldgen::parse(
            &["noise foothills scale 112 octaves 3 amplitude 44 seed 11".into()],
            &[],
            &[],
        )
        .unwrap();
        let mut g = Grid::new([16384, HEIGHT, 16384]);
        g.stream("infinite", seed as i64);
        g.set_worldgen(wg.clone());
        let mut remote = None;
        for a in -1306..-1290 {
            group(seed, a, 291, |i| {
                if remote.is_none() {
                    remote = Some(i)
                }
            });
        }
        let island = remote.unwrap();
        let [cx, _, cz] = hub(seed);
        let (x, z) = (HOME + cx + island.x, HOME + cz + island.z);
        let col = column(seed, x, z);
        assert!(!col.0.is_empty());
        let h = col.top().unwrap();
        let p = [x, h, z];
        assert_eq!(g.height_at(x, z), Some(h));
        for c in [p, [x, 30, z], [x, 530, z]] {
            let before = g.get(c);
            g.load_page(c.map(|n| n.div_euclid(32)));
            assert_eq!(g.get(c), before);
            assert_eq!(g.gather(c, [1; 3]), [before]);
        }
        assert_ne!(g.get([x, 5, z]), 0);
        assert!(g.set(p, 0));
        let placed = [x, h + 4, z];
        assert!(g.set(placed, 7));
        let mut restored = Grid::restore(g.snapshot(), 64).unwrap();
        restored.set_worldgen(wg);
        assert_eq!(restored.get(p), 0);
        assert_eq!(restored.height_at(x, z), Some(h + 4));
        let hit = crate::ray::cast_shifted(
            [x, 0, z],
            &restored,
            [0.5, (h + 8) as f32, 0.5],
            [0., -1., 0.],
            9.,
        )
        .unwrap();
        assert_eq!(hit.cell, placed);
        assert_eq!(hit.normal, [0, 1, 0]);
    }
    #[test]
    fn runs_are_disjoint_across_archipelagos() {
        for seed in [0, 1, 15679, u32::MAX] {
            let [cx, _, cz] = hub(seed);
            for x in (-1312..1300).step_by(7) {
                for z in (-1000..1100).step_by(9) {
                    let c = column(seed, x + HOME + cx, z + HOME + cz);
                    assert!(
                        c.0.iter()
                            .all(|r| r.lo >= 1024 && r.hi < 2048 && r.lo <= r.hi)
                    );
                    assert!(c.0.windows(2).all(|r| r[0].hi < r[1].lo));
                }
            }
        }
    }
}
