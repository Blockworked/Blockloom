//! River network: branching tributaries routed over the coarse relief,
//! meandering reaches, lakes in real hollows and estuaries at the sea.
use super::{Keep, Landmarks, blend, field, hash, ramp, relief, unit};
use std::{cmp::Reverse, collections::BinaryHeap};

// Routing sites, one per jittered cell over the whole map.
const N: usize = 257;
const CELL: f32 = 64.;
// Query buckets, covering the map plus estuaries past its edge.
const SPAN: f32 = 32.;
const NB: usize = 524;
const ORIGIN: f32 = -(NB as f32) * SPAN / 2.;
const FAR: f32 = 72.;
const LAKE: u32 = 1 << 31;

fn slot(v: f32) -> usize {
    (((v - ORIGIN) / SPAN) as usize).min(NB - 1)
}

/// A tapered capsule along one stretch of channel.
#[derive(Clone, Copy)]
struct Reach {
    x: f32,
    z: f32,
    dx: f32,
    dz: f32,
    inv: f32,
    width: f32,
    delta: f32,
    rise: u8,
}
impl Reach {
    fn new((x, z): (f32, f32), (a, b): (f32, f32), w: f32, r: f32) -> Self {
        let (dx, dz) = (a - x, b - z);
        Self {
            x,
            z,
            dx,
            dz,
            inv: 1. / (dx * dx + dz * dz).max(0.01),
            width: w,
            delta: r - w,
            rise: 0,
        }
    }
    #[inline]
    fn bank(&self, x: f32, z: f32) -> f32 {
        let (x, z) = (x - self.x, z - self.z);
        let t = ((x * self.dx + z * self.dz) * self.inv).clamp(0., 1.);
        ((x - t * self.dx).powi(2) + (z - t * self.dz).powi(2)).sqrt()
            - (self.width + t * self.delta)
    }
}

/// Three overlapping round lobes with a ragged shore.
#[derive(Clone, Copy)]
struct Lake {
    lobes: [(f32, f32, f32); 3],
}
impl Lake {
    fn round(&self, x: f32, z: f32) -> f32 {
        let d = |(a, b, r): (f32, f32, f32)| (x - a).hypot(z - b) - r;
        d(self.lobes[0]).min(d(self.lobes[1])).min(d(self.lobes[2]))
    }
    #[inline]
    fn bank(&self, seed: u32, x: f32, z: f32) -> f32 {
        let d = self.round(x, z);
        if d > FAR {
            return d;
        }
        d + field(seed ^ 0x2e1, x, z, 23.) * self.lobes[0].2 * 0.2
    }
}

/// Channel shape where one site drains into the next.
#[derive(Clone, Copy, Default)]
struct Bend {
    width: f32,
    amp: f32,
    scale: f32,
}
impl Bend {
    fn shift(self, seed: u32, (x, z): (f32, f32)) -> f32 {
        let s = self.scale;
        self.amp * (field(seed ^ 0x3c7, x, z, s) + 0.35 * field(seed ^ 0x3c8, x, z, s * 0.41))
    }
}

/// Samples a quadratic curve pushed sideways into meanders. The push depends
/// on position only, so curves that share an end point and tangent join.
/// Returns the middle point and direction.
fn sweep(
    seed: u32,
    out: &mut Vec<Reach>,
    [a, c, b]: [(f32, f32); 3],
    [from, to]: [Bend; 2],
    [w0, w1]: [f32; 2],
    [e0, e1]: [f32; 2],
) -> ((f32, f32), (f32, f32)) {
    let long = (c.0 - a.0).hypot(c.1 - a.1) + (b.0 - c.0).hypot(b.1 - c.1);
    let step = (from.scale.min(to.scale) * 0.22).clamp(6., 20.);
    let k = ((long / step).ceil() as usize).max(1);
    let (mut last, mut middle) = (None, (a, (1., 0.)));
    for s in 0..=k {
        let t = s as f32 / k as f32;
        let (u, f) = (1. - t, ramp(0., 1., t));
        let p = (
            u * u * a.0 + 2. * t * u * c.0 + t * t * b.0,
            u * u * a.1 + 2. * t * u * c.1 + t * t * b.1,
        );
        let (tx, tz) = (
            u * (c.0 - a.0) + t * (b.0 - c.0),
            u * (c.1 - a.1) + t * (b.1 - c.1),
        );
        let len = tx.hypot(tz).max(1e-4);
        let d = blend(from.shift(seed, p), to.shift(seed, p), f) * blend(e0, e1, f);
        let q = (p.0 - tz / len * d, p.1 + tx / len * d);
        let w = blend(w0, w1, f);
        if let Some((r, v)) = last {
            out.push(Reach::new(r, q, v, w));
        }
        last = Some((q, w));
        if s == k / 2 {
            middle = (q, (tx / len, tz / len));
        }
    }
    middle
}

/// Drainage graph over the routing sites.
struct Net {
    site: Vec<(f32, f32)>,
    land: Vec<f32>,
    mass: Vec<f32>,
    down: Vec<Option<usize>>,
    area: Vec<f32>,
    river: Vec<bool>,
    hollow: Vec<f32>,
    /// Where each authored river joins.
    outlets: Vec<usize>,
}
impl Net {
    fn route(marks: &Landmarks, seed: u32, hills: Option<&super::massifs::Massifs>) -> Self {
        let home = |x, z, pad| marks.clears(Keep::Rivers, x, z, pad);
        let mut site = Vec::with_capacity(N * N);
        let (mut land, mut mass) = (Vec::with_capacity(N * N), Vec::with_capacity(N * N));
        let (mut ground, mut key) = (Vec::with_capacity(N * N), Vec::with_capacity(N * N));
        let mut pending = BinaryHeap::new();
        let mut seen = vec![false; N * N];
        for (i, visited) in seen.iter_mut().enumerate() {
            let (a, b) = ((i % N) as i32 - 128, (i / N) as i32 - 128);
            let jitter = |k| (unit(hash(seed, a, k, b)) - 0.5) * CELL * 0.8;
            let (x, z) = (a as f32 * CELL + jitter(71), b as f32 * CELL + jitter(72));
            let (l, m) = relief(marks, seed, x, z);
            // Broad swells make basins. Per-site grit lets routes branch
            // instead of running down a smooth slope side by side.
            let swell = field(seed ^ 0x5a1, x, z, 870.) * 7. + field(seed ^ 0x5a2, x, z, 290.) * 3.;
            let h = if home(x, z, 0.) {
                140.
            } else {
                l * 12. + hills.map_or(m * 58., |map| map.at(x, z) + m * 12.) + swell
            };
            let grit = (unit(hash(seed, a, 73, b)) - 0.5) * 9.;
            let k = ((h + grit) * 256.) as i32;
            if l <= 0. || a.abs() == 128 || b.abs() == 128 {
                pending.push(Reverse((k, i)));
                *visited = true;
            }
            site.push((x, z));
            land.push(l);
            mass.push(m);
            ground.push(h);
            key.push(k);
        }
        // Priority flood from the sea and the map edge finds spillways for
        // every hollow; the flood order then sums catchments.
        let mut down = vec![None; N * N];
        let mut fill = key.clone();
        let mut order = Vec::with_capacity(N * N);
        while let Some(Reverse((h, i))) = pending.pop() {
            order.push(i);
            for z in (i / N).saturating_sub(1)..=(i / N + 1).min(N - 1) {
                for x in (i % N).saturating_sub(1)..=(i % N + 1).min(N - 1) {
                    let j = z * N + x;
                    if std::mem::replace(&mut seen[j], true) {
                        continue;
                    }
                    down[j] = Some(i);
                    // Random steps keep filled flats from draining in rows.
                    fill[j] = key[j].max(h + 1 + (hash(seed, j as i32, 74, 0) & 255) as i32);
                    pending.push(Reverse((fill[j], j)));
                }
            }
        }
        let mut area: Vec<f32> = (0..N * N)
            .map(|i| f32::from(land[i] > 0. && !home(site[i].0, site[i].1, 40.)))
            .collect();
        let mut outlets = Vec::new();
        for river in &marks.rivers {
            let near = |i: usize| (site[i].0 - river.join.0).hypot(site[i].1 - river.join.1);
            let outlet = (0..N * N)
                .filter(|&i| {
                    land[i] > 0.05 && down[i].is_some() && !home(site[i].0, site[i].1, 60.)
                })
                .min_by(|&a, &b| near(a).total_cmp(&near(b)))
                .unwrap_or(N * N / 2);
            area[outlet] += 56.;
            outlets.push(outlet);
        }
        for &i in order.iter().rev() {
            if let Some(j) = down[i] {
                area[j] += area[i];
            }
        }
        // Heads start at uneven catchments; everything below a head is river.
        let mut river = vec![false; N * N];
        let mut hollow = vec![0.; N * N];
        for &i in order.iter().rev() {
            let (x, z) = site[i];
            let need = 8. + (hash(seed, i as i32, 75, 0) % 7) as f32;
            // Headwaters start below the snowfields. Keep every downstream connection.
            river[i] |= area[i] >= need
                && !home(x, z, 40.)
                && hills.is_none_or(|map| map.at(x, z) < 32. || outlets.contains(&i));
            if river[i]
                && let Some(j) = down[i]
            {
                river[j] = true;
            }
            if river[i] && land[i] > 0.05 && !home(x, z, 150.) {
                let depth = fill[i] as f32 / 256. - ground[i] - 5.;
                let calm = mass[i] < 0.25
                    && area[i] >= 12.
                    && hash(seed, i as i32, 76, 0).is_multiple_of(29);
                hollow[i] = if depth > 0. {
                    depth
                } else {
                    f32::from(calm) * 3.
                };
            }
        }
        // Keep one lake at the deepest point of each depression.
        let candidates = hollow.clone();
        for (i, depth) in hollow.iter_mut().enumerate() {
            if *depth <= 0. {
                continue;
            }
            let (x, z) = site[i];
            for row in (i / N).saturating_sub(5)..=(i / N + 5).min(N - 1) {
                for col in (i % N).saturating_sub(5)..=(i % N + 5).min(N - 1) {
                    let j = row * N + col;
                    if (candidates[j], j) > (candidates[i], i)
                        && (site[j].0 - x).powi(2) + (site[j].1 - z).powi(2) < 258. * 258.
                    {
                        *depth = 0.;
                    }
                }
            }
        }
        Self {
            site,
            land,
            mass,
            down,
            area,
            river,
            hollow,
            outlets,
        }
    }

    fn trace(&self, marks: &Landmarks, seed: u32, reaches: &mut Vec<Reach>, lakes: &mut Vec<Lake>) {
        let n = self.site.len();
        let mut edge = vec![Bend::default(); n];
        let mut main: Vec<Option<usize>> = vec![None; n];
        for i in 0..n {
            let Some(j) = self.down[i].filter(|_| self.river[i]) else {
                continue;
            };
            let half = (1.1 + 0.75 * self.area[i].powf(0.47)).min(28.);
            let shore = self.land[i].min(self.land[j]);
            let mass = (self.mass[i] + self.mass[j]) * 0.5;
            edge[i] = Bend {
                width: half * (1. + 1.4 * (1. - ramp(0., 0.35, shore))),
                amp: (7. + 2.8 * half) * (1. - 0.64 * mass),
                scale: 32. + 7. * half,
            };
            if main[j].is_none_or(|k| self.area[k] < self.area[i]) {
                main[j] = Some(i);
            }
        }
        let mid = |i: usize, j: usize| {
            let (a, b) = (self.site[i], self.site[j]);
            ((a.0 + b.0) * 0.5, (a.1 + b.1) * 0.5)
        };
        for i in 0..n {
            let Some(j) = self.down[i].filter(|_| self.river[i]) else {
                continue;
            };
            let (a, e) = (mid(i, j), edge[i]);
            let joined = self.outlets.contains(&i);
            if main[i].is_none() || joined {
                let s = self.site[i];
                let w = if joined { e.width } else { 0.8 };
                let c = ((s.0 + a.0) * 0.5, (s.1 + a.1) * 0.5);
                let start = reaches.len();
                sweep(seed, reaches, [s, c, a], [e, e], [w, e.width], [0., 1.]);
                // Upland springs widen into hanging pools, then spill over a bedrock lip.
                let lift = (self.mass[i] * 54. + self.land[i] * 9.).min(63.) as u8;
                if !joined
                    && self.land[i] > 0.28
                    && lift >= 17
                    && !marks.clears(Keep::Rivers, s.0, s.1, 130.)
                    && reaches.len() - start >= 2
                {
                    let end = reaches.len() - 1;
                    for r in &mut reaches[start..end] {
                        r.rise = lift;
                    }
                    let back = (s.0 + (s.0 - a.0) * 0.46, s.1 + (s.1 - a.1) * 0.46);
                    let mut lake =
                        Reach::new(back, s, 6. + (hash(seed, i as i32, 83, 0) % 10) as f32, 4.);
                    lake.rise = lift;
                    reaches.push(lake);
                }
            }
            let s = self.site[j];
            let Some(k) = self.down[j] else {
                // Estuary: flare out past the last site into open water.
                let end = (2. * s.0 - a.0, 2. * s.1 - a.1);
                let w = e.width * 1.6 + 5.;
                sweep(seed, reaches, [a, s, end], [e, e], [e.width, w], [1., 0.]);
                continue;
            };
            let trunk = main[j] == Some(i);
            let to = edge[j];
            let w = if trunk { to.width } else { e.width };
            let (c, (dx, dz)) = sweep(
                seed,
                reaches,
                [a, s, mid(j, k)],
                [e, to],
                [e.width, w],
                [1., 1.],
            );
            if trunk && self.hollow[j] > 0. {
                let r = (1.8 * to.width + 8. + 2. * self.hollow[j].min(10.)).min(52.);
                let h = |salt| unit(hash(seed, j as i32, salt, 77)) - 0.5;
                let lobe = |along: f32, side: f32, size: f32| {
                    (
                        c.0 + dx * along - dz * side,
                        c.1 + dz * along + dx * side,
                        size,
                    )
                };
                lakes.push(Lake {
                    lobes: [
                        (c.0, c.1, r),
                        lobe(
                            r * (1.08 + 0.65 * h(1)),
                            r * 1.2 * h(2),
                            r * (0.65 + 0.3 * h(3)),
                        ),
                        lobe(
                            -r * (0.9 + 0.52 * h(4)),
                            r * 1.1 * h(5),
                            r * (0.6 + 0.3 * h(6)),
                        ),
                    ],
                });
            }
        }
        for (river, &outlet) in marks.rivers.iter().zip(&self.outlets) {
            if let Some(spring) = &river.spring {
                // Each seed shifts the pool and changes how far it falls.
                let drift = unit(hash(seed, 17, 61, 79)) * 37. - 19.;
                let (x, z, pool) = spring.pool;
                let source = (x + drift, z + drift);
                let (x, z, neck) = spring.bend;
                let bend = (x + drift * 0.6, z);
                let lip = river.points[0];
                for mut r in [
                    Reach::new(source, bend, pool, neck),
                    Reach::new(bend, (lip.0, lip.1), neck, lip.2 + 0.5),
                ] {
                    r.rise = spring.lift + (hash(seed, 45, 73, 99) % 17) as u8;
                    reaches.push(r);
                }
            }
            let o = self.site[outlet];
            let stream = river
                .points
                .iter()
                .copied()
                .chain([(o.0, o.1, edge[outlet].width)]);
            let mut last = None;
            for (x, z, w) in stream {
                if let Some((a, b, r)) = last {
                    reaches.push(Reach::new((a, b), (x, z), r, w));
                }
                last = Some((x, z, w));
            }
        }
    }
}

/// Signed distance to the nearest riverbank, from bucketed reaches and lakes.
pub(super) struct Rivers {
    seed: u32,
    reaches: Vec<Reach>,
    lakes: Vec<Lake>,
    start: Vec<u32>,
    index: Vec<u32>,
}
impl Rivers {
    pub(super) fn new(
        marks: &Landmarks,
        seed: u32,
        hills: Option<&super::massifs::Massifs>,
    ) -> Self {
        let (mut reaches, mut lakes) = (Vec::new(), Vec::new());
        Net::route(marks, seed, hills).trace(marks, seed, &mut reaches, &mut lakes);
        let mut map = Self {
            seed,
            reaches,
            lakes,
            start: vec![0; NB * NB + 1],
            index: Vec::new(),
        };
        let total = map.reaches.len() + map.lakes.len();
        for k in 0..total {
            map.cover(k, |b, start| start[b + 1] += 1);
        }
        for b in 0..NB * NB {
            map.start[b + 1] += map.start[b];
        }
        let mut next = map.start.clone();
        map.index = vec![0; map.start[NB * NB] as usize];
        let mut index = std::mem::take(&mut map.index);
        for k in 0..total {
            let tag = if k < map.reaches.len() {
                k as u32
            } else {
                (k - map.reaches.len()) as u32 | LAKE
            };
            map.cover(k, |b, _| {
                index[next[b] as usize] = tag;
                next[b] += 1;
            });
        }
        map.index = index;
        map
    }

    // Visits every bucket whose centre lies within reach of item k.
    fn cover(&mut self, k: usize, mut f: impl FnMut(usize, &mut Vec<u32>)) {
        let pad = FAR + SPAN * 0.71;
        type Test = Box<dyn Fn(f32, f32) -> bool>;
        let (lo, hi, near): (_, _, Test) = if let Some(r) = self.reaches.get(k).copied() {
            let m = r.width.max(r.width + r.delta) + pad;
            let (x1, z1) = (r.x + r.dx, r.z + r.dz);
            (
                (r.x.min(x1) - m, r.z.min(z1) - m),
                (r.x.max(x1) + m, r.z.max(z1) + m),
                Box::new(move |x: f32, z: f32| r.bank(x, z) <= pad),
            )
        } else {
            let l = self.lakes[k - self.reaches.len()];
            let m = pad + 12. + l.lobes.iter().map(|o| o.2).fold(0., f32::max);
            let (x, z) = (l.lobes[0].0, l.lobes[0].1);
            (
                (x - 2. * m, z - 2. * m),
                (x + 2. * m, z + 2. * m),
                Box::new(move |x: f32, z: f32| l.round(x, z) <= pad + 12.),
            )
        };
        for bz in slot(lo.1)..=slot(hi.1) {
            for bx in slot(lo.0)..=slot(hi.0) {
                let (x, z) = (
                    ORIGIN + (bx as f32 + 0.5) * SPAN,
                    ORIGIN + (bz as f32 + 0.5) * SPAN,
                );
                if near(x, z) {
                    f(bz * NB + bx, &mut self.start);
                }
            }
        }
    }

    /// Signed distance in blocks to the nearest bank: negative in water,
    /// `FAR` or more away from every river.
    #[cfg(test)]
    pub(super) fn bank(&self, x: f32, z: f32) -> f32 {
        let (low, high, _) = self.channel(x, z);
        low.min(high)
    }
    #[inline]
    pub(super) fn channel(&self, x: f32, z: f32) -> (f32, f32, u8) {
        let b = slot(z) * NB + slot(x);
        let (mut bank, mut high, mut lift) = (FAR, FAR, 0);
        for &k in &self.index[self.start[b] as usize..self.start[b + 1] as usize] {
            if k & LAKE == 0 {
                let r = &self.reaches[k as usize];
                let d = r.bank(x, z);
                if r.rise > 0 && d < high {
                    high = d;
                    lift = r.rise;
                }
                if r.rise == 0 {
                    bank = bank.min(d);
                }
            } else {
                bank = bank.min(self.lakes[(k & !LAKE) as usize].bank(self.seed, x, z));
            }
        }
        (bank, high, lift)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const SEEDS: [u32; 3] = [15679, 772951, 4242];

    #[test]
    fn an_authored_river_drains_to_the_sea() {
        let marks = Landmarks::parse(&[
            "river -40 -300 4 30 -120 8 -10 90 9 join -10 180".into(),
            "clear rivers -160 -300 160 100".into(),
        ])
        .unwrap();
        let points = &marks.rivers[0].points;
        for seed in SEEDS {
            let rivers = Rivers::new(&marks, seed, None);
            assert!(rivers.bank(30., -120.) < -3.);
            assert!(rivers.bank(-140., -120.) > 20., "the box stays dry");
            for p in points.windows(2) {
                for s in 0..=8 {
                    let t = s as f32 / 8.;
                    let (x, z) = (blend(p[0].0, p[1].0, t), blend(p[0].1, p[1].1, t));
                    assert!(rivers.bank(x, z) < 0., "dry at {x},{z}");
                }
            }
            let net = Net::route(&marks, seed, None);
            let (mut i, mut steps) = (net.outlets[0], 0);
            while let Some(j) = net.down[i] {
                assert!(net.river[j] && steps < N * N);
                (i, steps) = (j, steps + 1);
            }
            let edge = [i % N, i / N].iter().any(|&a| a == 0 || a == N - 1);
            assert!(net.land[i] <= 0. || edge);
        }
    }

    #[test]
    fn rivers_branch_and_leave_most_land_dry() {
        let marks = Landmarks::default();
        for seed in SEEDS {
            let net = Net::route(&marks, seed, None);
            let mut joins = vec![0u8; N * N];
            let mut length = 0;
            for i in 0..N * N {
                if net.river[i]
                    && let Some(j) = net.down[i]
                {
                    assert!(net.river[j]);
                    joins[j] += 1;
                    length += 1;
                }
            }
            let confluences = joins.iter().filter(|&&c| c >= 2).count();
            assert!(
                confluences * 12 > length,
                "{confluences} joins over {length} reaches"
            );
            let rivers = Rivers::new(&marks, seed, None);
            let (mut land, mut wet, mut dry) = (0, 0, 0);
            for z in (-8150..8150).step_by(61) {
                for x in (-8150..8150).step_by(67) {
                    let (x, z) = (x as f32, z as f32);
                    if relief(&marks, seed, x, z).0 <= 0. {
                        continue;
                    }
                    let b = rivers.bank(x, z);
                    land += 1;
                    wet += usize::from(b < 0.);
                    dry += usize::from(b >= FAR);
                }
            }
            assert!(wet * 300 > land && wet * 9 < land, "{wet} wet of {land}");
            assert!(dry * 2 > land, "{dry} dry of {land}");
        }
    }

    #[test]
    fn same_seed_same_rivers() {
        let marks = Landmarks::default();
        let (a, b) = (Rivers::new(&marks, 91, None), Rivers::new(&marks, 91, None));
        for k in 0..2000 {
            let (x, z) = (
                (k * 7919 % 16000) as f32 - 8000.,
                (k * 104_729 % 16000) as f32 - 8000.,
            );
            assert_eq!(a.bank(x, z).to_bits(), b.bank(x, z).to_bits());
        }
    }
}
