//! What makes two stretches of land look alike, as numbers: how high it
//! lies, how rough it is at every width, how steep, how its ridges and
//! hollows bend, what covers it and where, and how close things stand. An
//! example and a graph under test go through the same reads at the same
//! columns, and a column the example can't see is left out of both.
//!
//! These say what kind of land it is, never which hill stands where: no
//! measure rewards copying the example's own cells.

use super::land::{Land, Spot, WATER};
use std::collections::BTreeMap;

/// Reads along each side of an example, before the neighbours of each.
const LATTICE: usize = 26;
/// A denser lattice for the last word on a finished fit.
pub const FINE: usize = 52;
/// The quantiles a height is told by.
const QUANTILES: [f64; 5] = [0.05, 0.25, 0.5, 0.75, 0.95];
/// A cover seen on less of the example than this says nothing certain.
const RARE: f64 = 0.004;

/// What a measure speaks about, each weighed as a whole so nine numbers on
/// roughness never drown the one on water.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Part {
    Height,
    Roughness,
    Slope,
    Bend,
    Cover,
    Things,
}

impl Part {
    pub const ALL: [Part; 6] = [
        Part::Height,
        Part::Roughness,
        Part::Slope,
        Part::Bend,
        Part::Cover,
        Part::Things,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Part::Height => "height",
            Part::Roughness => "roughness",
            Part::Slope => "steepness",
            Part::Bend => "ridges and hollows",
            Part::Cover => "ground cover",
            Part::Things => "what stands on it",
        }
    }

    fn weight(self) -> f64 {
        match self {
            Part::Height => 1.0,
            Part::Roughness => 1.2,
            Part::Slope => 0.8,
            Part::Bend => 0.7,
            Part::Cover => 1.2,
            Part::Things => 0.8,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Quantile(usize),
    WaterLevel,
    /// Log of the root mean square rise over lag `usize`, along an axis.
    Rise(usize, usize),
    /// The share of one-sample rises in a band.
    Steep(usize),
    Skew,
    /// How the land bends over lag `usize`: hollows against ridges.
    Curve(usize),
    /// How much of the land lies flat against its own bends.
    Flat(usize),
    Share(u16),
    /// How far a cover lies above or below the middle of the land.
    CoverHeight(u16),
    /// How often a cover changes over the nearest lag past one.
    Border(u16),
    Crowd(usize),
    Spread(usize),
}

/// One number both sides are read for.
#[derive(Clone, Debug, PartialEq)]
pub struct Measure {
    pub name: String,
    pub part: Part,
    /// A difference this small is never worth chasing.
    floor: f64,
    /// Its share of the whole.
    weight: f64,
}

impl Measure {
    pub fn new(name: &str, part: Part, floor: f64) -> Measure {
        Measure {
            name: name.to_string(),
            part,
            floor,
            weight: 0.0,
        }
    }
}

/// What an example measures, and how a candidate's own numbers are held
/// against it.
#[derive(Clone, Debug, Default)]
pub struct Sheet {
    pub measures: Vec<Measure>,
    /// What the example measures. What it can't answer is asked of nobody.
    pub target: Vec<Option<f64>>,
}

/// Where and how an example is read, fixed once and reused for every graph
/// tried against it.
#[derive(Clone, Debug)]
pub struct Probe {
    /// Sample coordinates, each read once.
    sites: Vec<[i32; 2]>,
    /// The first of these are the lattice itself.
    lattice: usize,
    lags: Vec<i32>,
    /// Lag, axis and the two sites.
    pairs: Vec<(usize, usize, u32, u32)>,
    /// Lag and the two outer sites and the middle.
    bends: Vec<(usize, u32, u32, u32)>,
    /// Which sites the example shows the height, cover and water of.
    seen: Vec<[bool; 3]>,
    origin: [i32; 2],
    scale: i32,
    size: [usize; 2],
    level: bool,
    covers: Vec<String>,
    water: Option<u16>,
    marks: Vec<String>,
    kinds: Vec<Kind>,
    pub sheet: Sheet,
}

/// Everything one candidate shows at a probe's sites.
#[derive(Clone, Debug, Default)]
pub struct Reading {
    pub spots: Vec<Spot>,
    /// Where each of the probe's marks stands, x and z.
    pub marks: Vec<Vec<[i32; 2]>>,
}

fn quantile(sorted: &[f64], q: f64) -> f64 {
    let at = q * (sorted.len() - 1) as f64;
    let (a, b) = (sorted[at.floor() as usize], sorted[at.ceil() as usize]);
    a + (b - a) * at.fract()
}

const BANDS: [&str; 4] = ["flat", "a step", "two or three steps", "a cliff"];

fn band(rise: f64) -> usize {
    match rise.abs() {
        r if r < 0.5 => 0,
        r if r < 1.5 => 1,
        r if r < 3.5 => 2,
        _ => 3,
    }
}

impl Probe {
    /// Reads `land` at up to `LATTICE` places a side and works out what can
    /// be measured there.
    pub fn new(land: &Land) -> Result<Probe, String> {
        Probe::with(land, LATTICE)
    }

    pub fn with(land: &Land, side: usize) -> Result<Probe, String> {
        let [w, d] = land.size;
        if w < 16 || d < 16 {
            return Err(format!(
                "an example of {w} by {d} samples is too small to tell its hills apart: give it 16 or more on each side"
            ));
        }
        let step = [w, d].map(|n| (n.div_ceil(side)).max(1));
        let stride = step[0].max(step[1]) as i32;
        let short = w.min(d) as i32;
        let mut lags = vec![1];
        let mut lag = stride.max(2);
        while lag * 3 <= short {
            lags.push(lag);
            lag *= 2;
        }
        let mut sites = Vec::new();
        let mut index = BTreeMap::new();
        let mut site = |x: i32, z: i32, sites: &mut Vec<[i32; 2]>| -> u32 {
            *index.entry([x, z]).or_insert_with(|| {
                sites.push([x, z]);
                sites.len() as u32 - 1
            })
        };
        let columns: Vec<[i32; 2]> = (0..d as i32)
            .step_by(stride as usize)
            .flat_map(|z| (0..w as i32).step_by(stride as usize).map(move |x| [x, z]))
            .collect();
        for [x, z] in &columns {
            site(*x, *z, &mut sites);
        }
        let lattice = sites.len();
        let inside = |x: i32, z: i32| (0..w as i32).contains(&x) && (0..d as i32).contains(&z);
        let (mut pairs, mut bends) = (Vec::new(), Vec::new());
        for [x, z] in &columns {
            for (n, lag) in lags.iter().enumerate() {
                for (axis, [dx, dz]) in [[*lag, 0], [0, *lag]].into_iter().enumerate() {
                    if !inside(x + dx, z + dz) {
                        continue;
                    }
                    let a = site(*x, *z, &mut sites);
                    let b = site(x + dx, z + dz, &mut sites);
                    pairs.push((n, axis, a, b));
                    if n > 0 && inside(x + 2 * dx, z + 2 * dz) {
                        let c = site(x + 2 * dx, z + 2 * dz, &mut sites);
                        bends.push((n, a, c, b));
                    }
                }
            }
        }
        let seen: Vec<[bool; 3]> = sites
            .iter()
            .map(|[x, z]| {
                let s = land.at(*x as usize, *z as usize);
                // A dry column's cover says it is dry.
                [s.height.is_some(), s.cover.is_some(), s.cover.is_some()]
            })
            .collect();
        let known = seen.iter().filter(|s| s[0] || s[1]).count();
        if known < 64 {
            return Err(
                "this example shows almost nothing: too much of it is marked unknown".into(),
            );
        }
        let mut probe = Probe {
            sites,
            lattice,
            lags,
            pairs,
            bends,
            seen,
            origin: land.origin,
            scale: land.scale,
            size: land.size,
            level: land.level,
            covers: land.names.clone(),
            water: land.cover(WATER),
            marks: land.marks.iter().flat_map(|m| m.keys().cloned()).collect(),
            kinds: Vec::new(),
            sheet: Sheet::default(),
        };
        let own = Reading {
            spots: probe
                .sites
                .iter()
                .map(|[x, z]| land.at(*x as usize, *z as usize))
                .collect(),
            marks: land
                .marks
                .iter()
                .flat_map(|m| m.values())
                .map(|m| m.at.iter().map(|p| [p[0], p[2]]).collect())
                .collect(),
        };
        let (kinds, measures) = probe.list(land).into_iter().unzip();
        probe.kinds = kinds;
        probe.sheet = Sheet::new(measures, probe.read(&own));
        Ok(probe)
    }

    fn list(&self, land: &Land) -> Vec<(Kind, Measure)> {
        let mut out = Vec::new();
        let mut add = |name: String, part: Part, kind: Kind, floor: f64| {
            out.push((kind, Measure::new(&name, part, floor)));
        };
        if self.seen.iter().filter(|s| s[0]).count() >= 64 {
            for (n, q) in QUANTILES.iter().enumerate() {
                if *q != 0.5 || self.level {
                    let name = match n {
                        0 => "the lowest land",
                        1 => "low land",
                        2 => "middle height",
                        3 => "high land",
                        _ => "the highest land",
                    };
                    add(name.into(), Part::Height, Kind::Quantile(n), 0.6);
                }
            }
            if self.water.is_some() {
                add("water level".into(), Part::Height, Kind::WaterLevel, 0.4);
            }
            for (n, lag) in self.lags.iter().enumerate() {
                for (axis, way) in ["x", "z"].into_iter().enumerate() {
                    add(
                        format!("rise over {} blocks along {way}", lag * self.scale),
                        Part::Roughness,
                        Kind::Rise(n, axis),
                        0.06,
                    );
                }
            }
            for (n, name) in BANDS.iter().enumerate() {
                add(
                    format!("{name} from one column to the next"),
                    Part::Slope,
                    Kind::Steep(n),
                    0.03,
                );
            }
            add("peaks against pits".into(), Part::Bend, Kind::Skew, 0.12);
            for n in 1..self.lags.len().min(4) {
                let wide = self.lags[n] * self.scale;
                add(
                    format!("ridges against hollows over {wide} blocks"),
                    Part::Bend,
                    Kind::Curve(n),
                    0.15,
                );
                add(
                    format!("level ground over {wide} blocks"),
                    Part::Bend,
                    Kind::Flat(n),
                    0.04,
                );
            }
        }
        let mut shares = vec![0usize; self.covers.len()];
        let mut known = 0usize;
        for s in land.spots.iter().filter_map(|s| s.cover) {
            shares[s as usize] += 1;
            known += 1;
        }
        for (n, name) in self.covers.iter().enumerate() {
            let share = shares[n] as f64 / known.max(1) as f64;
            if share < RARE {
                continue;
            }
            let n = n as u16;
            add(
                format!("share of {name}"),
                Part::Cover,
                Kind::Share(n),
                0.03,
            );
            if share < 1.0 - RARE {
                if Some(n) != self.water {
                    add(
                        format!("height of {name}"),
                        Part::Cover,
                        Kind::CoverHeight(n),
                        0.8,
                    );
                }
                add(
                    format!("edges of {name}"),
                    Part::Cover,
                    Kind::Border(n),
                    0.03,
                );
            }
        }
        for (n, name) in self.marks.iter().enumerate() {
            add(
                format!("how many {name}"),
                Part::Things,
                Kind::Crowd(n),
                0.08,
            );
            add(
                format!("room between {name}"),
                Part::Things,
                Kind::Spread(n),
                0.08,
            );
        }
        out
    }

    /// World columns to read a graph at.
    pub fn columns(&self) -> impl Iterator<Item = [i32; 2]> + '_ {
        self.sites
            .iter()
            .map(|s| [0, 1].map(|a| self.origin[a] + s[a] * self.scale))
    }

    /// The columns this example covers, first and last.
    pub fn bounds(&self) -> ([i32; 2], [i32; 2]) {
        (
            self.origin,
            [0, 1].map(|a| self.origin[a] + self.size[a] as i32 * self.scale - 1),
        )
    }

    /// The cover a candidate's block counts as: one of the example's, or
    /// one it never shows.
    pub fn cover(&self, name: &str) -> u16 {
        let n = self.covers.iter().position(|c| c == name);
        n.unwrap_or(self.covers.len()) as u16
    }

    pub fn marks(&self) -> &[String] {
        &self.marks
    }

    #[allow(clippy::len_without_is_empty)] // never empty: `new` refuses that
    pub fn len(&self) -> usize {
        self.sites.len()
    }

    /// Every measure of what `got` shows, only through what the example saw.
    pub fn read(&self, got: &Reading) -> Vec<Option<f64>> {
        let spots: Vec<Spot> = got
            .spots
            .iter()
            .zip(&self.seen)
            .map(|(s, seen)| Spot {
                height: s.height.filter(|_| seen[0]),
                cover: s.cover.filter(|_| seen[1]),
                water: s.water.filter(|_| seen[2]),
            })
            .collect();
        let mut heights: Vec<f64> = spots[..self.lattice]
            .iter()
            .filter_map(|s| s.height)
            .collect();
        heights.sort_by(f64::total_cmp);
        let middle = (heights.len() >= 16).then(|| quantile(&heights, 0.5));

        let lags = self.lags.len();
        let mut rise = vec![[(0.0, 0usize); 2]; lags];
        let mut steep = ([0usize; 4], 0usize);
        // One past the example's own covers stands for any other.
        let mut border = vec![0usize; self.covers.len() + 1];
        let mut borders = 0usize;
        for &(lag, axis, a, b) in &self.pairs {
            let (a, b) = (&spots[a as usize], &spots[b as usize]);
            if let (Some(x), Some(y)) = (a.height, b.height) {
                let d = y - x;
                rise[lag][axis].0 += d * d;
                rise[lag][axis].1 += 1;
                if lag == 0 {
                    steep.0[band(d)] += 1;
                    steep.1 += 1;
                }
            }
            if lag == 1.min(lags - 1)
                && let (Some(x), Some(y)) = (a.cover, b.cover)
            {
                borders += 1;
                if x != y {
                    border[x as usize] += 1;
                    border[y as usize] += 1;
                }
            }
        }
        let mut bends: Vec<Vec<f64>> = vec![Vec::new(); lags];
        for &(lag, a, c, mid) in &self.bends {
            let h = |i: u32| spots[i as usize].height;
            if let (Some(a), Some(c), Some(m)) = (h(a), h(c), h(mid)) {
                bends[lag].push(a + c - 2.0 * m);
            }
        }
        let mut cover = vec![(0usize, 0.0, 0usize); self.covers.len() + 1];
        let (mut covered, mut water) = (0usize, (0.0, 0usize));
        for s in &spots[..self.lattice] {
            if let Some(c) = s.cover {
                covered += 1;
                let seen = &mut cover[c as usize];
                seen.0 += 1;
                if let Some(h) = s.height {
                    seen.1 += h;
                    seen.2 += 1;
                }
            }
            if let Some(w) = s.water {
                water.0 += w;
                water.1 += 1;
            }
        }
        let mean = |v: &[f64], p: i32| v.iter().map(|x| x.powi(p)).sum::<f64>() / v.len() as f64;
        self.kinds
            .iter()
            .map(|kind| match *kind {
                Kind::Quantile(n) => middle.map(|mid| {
                    let h = quantile(&heights, QUANTILES[n]);
                    if self.level { h } else { h - mid }
                }),
                Kind::WaterLevel => (water.1 > 0)
                    .then(|| water.0 / water.1 as f64)
                    .zip(middle)
                    .map(|(w, mid)| if self.level { w } else { w - mid }),
                Kind::Rise(n, axis) => {
                    let (sum, count) = rise[n][axis];
                    (count >= 16).then(|| ((sum / count as f64).sqrt() + 0.1).ln())
                }
                Kind::Steep(n) => {
                    (steep.1 >= 16).then(|| (steep.0[n] as f64 / steep.1 as f64).sqrt())
                }
                Kind::Skew => (heights.len() >= 32).then(|| {
                    let mid = mean(&heights, 1);
                    let off: Vec<f64> = heights.iter().map(|h| h - mid).collect();
                    mean(&off, 3) / (mean(&off, 2).powf(1.5) + 0.5)
                }),
                Kind::Curve(n) => (bends[n].len() >= 32)
                    .then(|| mean(&bends[n], 3) / (mean(&bends[n], 2).powf(1.5) + 0.5)),
                Kind::Flat(n) => (bends[n].len() >= 32).then(|| {
                    let rms = mean(&bends[n], 2).sqrt();
                    let level = bends[n]
                        .iter()
                        .filter(|b| b.abs() <= (rms * 0.25).max(0.5))
                        .count();
                    (level as f64 / bends[n].len() as f64).sqrt()
                }),
                Kind::Share(c) => {
                    (covered >= 32).then(|| (cover[c as usize].0 as f64 / covered as f64).sqrt())
                }
                Kind::CoverHeight(c) => {
                    let (_, sum, n) = cover[c as usize];
                    (n >= 3)
                        .then(|| sum / n as f64)
                        .zip(middle)
                        .map(|(h, mid)| h - mid)
                }
                Kind::Border(c) => {
                    (borders >= 32).then(|| (border[c as usize] as f64 / borders as f64).sqrt())
                }
                Kind::Crowd(n) => got.marks.get(n).map(|at| {
                    let area = self.size[0] as f64 * self.size[1] as f64;
                    let area = area * f64::from(self.scale).powi(2);
                    (at.len() as f64 / area * 4096.0 + 0.25).ln()
                }),
                Kind::Spread(n) => got
                    .marks
                    .get(n)
                    .filter(|at| at.len() >= 4)
                    .map(|at| (nearest(at) + 0.5).ln()),
            })
            .collect()
    }
}

impl Sheet {
    pub fn new(mut measures: Vec<Measure>, target: Vec<Option<f64>>) -> Sheet {
        let mut parts: BTreeMap<Part, f64> = BTreeMap::new();
        for (m, _) in measures.iter().zip(&target).filter(|(_, t)| t.is_some()) {
            *parts.entry(m.part).or_default() += 1.0;
        }
        let whole: f64 = parts.keys().map(|p| p.weight()).sum();
        for (m, t) in measures.iter_mut().zip(&target) {
            if t.is_some() {
                m.weight = m.part.weight() / parts[&m.part] / whole;
            }
        }
        Sheet { measures, target }
    }

    /// How far the average of `got` is from the example for each measure,
    /// in units of what another seed would differ by, weighed so their
    /// squares add up to one whole. `spread` is that seed-to-seed spread.
    pub fn misses(&self, got: &[Vec<Option<f64>>], spread: &[f64]) -> Vec<f64> {
        self.measures
            .iter()
            .enumerate()
            .map(|(n, m)| {
                let seen: Vec<f64> = got.iter().filter_map(|g| g[n]).collect();
                let Some(target) = self.target[n] else {
                    return 0.0;
                };
                // A measure most seeds can't answer (no sand anywhere, say)
                // misses outright.
                let off = if seen.len() * 2 <= got.len() {
                    MISSING
                } else {
                    let mean = seen.iter().sum::<f64>() / seen.len() as f64;
                    let noise = spread[n].powi(2) * (1.0 + 1.0 / seen.len() as f64);
                    (mean - target) / (noise + m.floor.powi(2)).sqrt()
                };
                off * m.weight.sqrt()
            })
            .collect()
    }

    /// Each measure's spread from seed to seed.
    pub fn spread(&self, got: &[Vec<Option<f64>>]) -> Vec<f64> {
        (0..self.measures.len())
            .map(|n| {
                let seen: Vec<f64> = got.iter().filter_map(|g| g[n]).collect();
                if seen.len() < 2 {
                    return 0.0;
                }
                let mean = seen.iter().sum::<f64>() / seen.len() as f64;
                let sum: f64 = seen.iter().map(|v| (v - mean).powi(2)).sum();
                (sum / (seen.len() - 1) as f64).sqrt()
            })
            .collect()
    }

    /// The miss of each part of the land, from `misses`.
    pub fn parts(&self, misses: &[f64]) -> Vec<(Part, f64)> {
        Part::ALL
            .into_iter()
            .filter_map(|part| {
                let (mut sum, mut weight) = (0.0, 0.0);
                for (m, miss) in self.measures.iter().zip(misses) {
                    if m.part == part {
                        sum += miss * miss;
                        weight += m.weight;
                    }
                }
                (weight > 0.0).then(|| (part, (sum / weight).sqrt()))
            })
            .collect()
    }
}

/// What a measure nobody could take counts as, in seed spreads.
const MISSING: f64 = 4.0;

/// The mean distance from each point to its nearest neighbour.
pub fn nearest(at: &[[i32; 2]]) -> f64 {
    let mut sum = 0.0;
    // Bins as wide as the average room each point has keep this near linear.
    let lo = [0, 1].map(|a| at.iter().map(|p| p[a]).min().unwrap_or(0));
    let hi = [0, 1].map(|a| at.iter().map(|p| p[a]).max().unwrap_or(0));
    let area = f64::from(hi[0] - lo[0] + 1) * f64::from(hi[1] - lo[1] + 1);
    let bin = (area / at.len() as f64).sqrt().ceil().max(1.0) as i32;
    let of = |p: &[i32; 2]| [0, 1].map(|a| (p[a] - lo[a]) / bin);
    let mut bins: BTreeMap<[i32; 2], Vec<usize>> = BTreeMap::new();
    for (n, p) in at.iter().enumerate() {
        bins.entry(of(p)).or_default().push(n);
    }
    let far = ((hi[0] - lo[0]).max(hi[1] - lo[1]) / bin) + 1;
    for (n, p) in at.iter().enumerate() {
        let c = of(p);
        let mut best = f64::INFINITY;
        for r in 0..=far {
            // Nothing in ring r is closer than this.
            if f64::from((r - 1).max(0) * bin) > best {
                break;
            }
            for dz in -r..=r {
                for dx in -r..=r {
                    if dx.abs() != r && dz.abs() != r {
                        continue;
                    }
                    for m in bins.get(&[c[0] + dx, c[1] + dz]).into_iter().flatten() {
                        if *m != n {
                            let q = at[*m];
                            let d = [0, 1].map(|a| f64::from(p[a] - q[a]));
                            best = best.min((d[0] * d[0] + d[1] * d[1]).sqrt());
                        }
                    }
                }
            }
        }
        if best.is_finite() {
            sum += best;
        }
    }
    sum / at.len() as f64
}
