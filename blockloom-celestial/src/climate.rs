//! A climate of a few bands, each as large as the next, that store heat,
//! send some out and pass some on. Worked out exactly for light that changes
//! as a curve, and split where ice comes or goes, so what follows is always
//! worked out with the ground that is there.

use crate::doc::Climate;
use crate::light::{Disk, Look, Moments, Spot, crossings, flux, gauss, seen};
use crate::time::{Fine, PARTS, long};
use glam::DVec3;
use serde::{Deserialize, Serialize};
use std::f64::consts::PI;

/// How a climate is, and where all its energy went since the start.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct State {
    /// Degrees Celsius, south to north.
    pub warm: Vec<f64>,
    pub ice: Vec<bool>,
    pub books: Vec<Books>,
}

/// Joules a square metre of one band, since the start.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Books {
    pub came: f64,
    pub sent_back: f64,
    pub sent_out: f64,
    /// From its neighbours, and under 0 to them.
    pub passed: f64,
    /// From the tide inside.
    pub tide: f64,
}

impl State {
    pub fn new(climate: &Climate) -> Self {
        let n = climate.bands as usize;
        Self {
            warm: vec![climate.start; n],
            ice: vec![climate.start < climate.freezes; n],
            books: vec![Books::default(); n],
        }
    }

    pub fn mean(&self) -> f64 {
        self.warm.iter().sum::<f64>() / self.warm.len() as f64
    }

    /// The band a latitude is in.
    pub fn band(&self, latitude: f64) -> usize {
        let n = self.warm.len();
        let x = (libm::sin(latitude.to_radians()) + 1.0) * 0.5;
        ((x * n as f64) as usize).min(n - 1)
    }

    /// Joules a square metre of each band that its books can't explain.
    pub fn amiss(&self, climate: &Climate) -> f64 {
        (self.warm.iter().zip(&self.books))
            .map(|(warm, b)| {
                let stored = climate.holds * (warm - climate.start);
                let moved = b.came - b.sent_back - b.sent_out + b.passed + b.tide;
                (stored - moved).abs()
            })
            .fold(0.0, f64::max)
    }
}

/// `(e^z - 1 - z - ..) / z^k` for k from 1 to 4, and `e^z` at 0.
fn phi(z: f64) -> [f64; 5] {
    let mut out = [0.0; 5];
    if z.abs() > 0.5 {
        out[0] = libm::exp(z);
        out[1] = libm::expm1(z) / z;
        let mut factor = 1.0;
        for k in 2..5 {
            factor /= (k - 1) as f64;
            out[k] = (out[k - 1] - factor) / z;
        }
        return out;
    }
    // By the sum itself from the top down, where subtracting would lose it.
    let mut last = 0.0;
    let mut term = 1.0 / 24.0;
    for n in 0..16 {
        last += term;
        term *= z / (n + 5) as f64;
    }
    out[4] = last;
    let mut factor = 1.0 / 6.0;
    for k in (1..4).rev() {
        out[k] = out[k + 1] * z + factor;
        factor *= k as f64;
    }
    out[0] = out[1] * z + 1.0;
    out
}

/// One stretch in which what comes in is a parabola and no ground changes.
struct Stretch<'a> {
    climate: &'a Climate,
    from: Vec<f64>,
    /// What warms each band, degrees a second, as `a + b s + c s²` over the
    /// whole stretch.
    drive: Vec<[f64; 3]>,
    span: f64,
}

impl Stretch<'_> {
    /// How warm each band is after a share of it, and its warmth added up
    /// over that time.
    fn after(&self, s: f64) -> (Vec<f64>, Vec<f64>) {
        let (n, h) = (self.from.len(), self.span * s);
        let (mut warm, mut sum) = (vec![0.0; n], vec![0.0; n]);
        // The bands pass heat along a line, which comes apart into waves.
        for k in 0..n {
            let wave = |j: usize| {
                let size = if k == 0 {
                    1.0 / n as f64
                } else {
                    2.0 / n as f64
                };
                size.sqrt() * libm::cos(PI * k as f64 * (j as f64 + 0.5) / n as f64)
            };
            let c = self.climate;
            let rate = (c.sends_more
                + c.passes * (2.0 - 2.0 * libm::cos(PI * k as f64 / n as f64)))
                / c.holds;
            let (mut y, mut g) = (0.0, [0.0; 3]);
            for j in 0..n {
                let w = wave(j);
                y += w * self.from[j];
                for (g, d) in g.iter_mut().zip(self.drive[j]) {
                    *g += w * d;
                }
            }
            // In shares of this part of the stretch.
            let g = [g[0], g[1] * s, g[2] * s * s * 2.0];
            let p = phi(-rate * h);
            let end = p[0] * y + h * (p[1] * g[0] + p[2] * g[1] + p[3] * g[2]);
            let all = h * (p[1] * y + h * (p[2] * g[0] + p[3] * g[1] + p[4] * g[2]));
            for j in 0..n {
                let w = wave(j);
                warm[j] += w * end;
                sum[j] += w * all;
            }
        }
        (warm, sum)
    }
}

/// What falls on each band of a body at one moment, watts a square metre of
/// it. Something before a star takes its shadow out of the bands it lies on.
pub fn falls(all: &dyn Moments, body: usize, bands: usize, at: Fine) -> Option<Vec<f64>> {
    fall(all, &vec![true; all.count()], body, bands, at)
}

/// The same with only some looked at, where the others are known to be dark
/// and to throw no shadow on it.
fn fall(all: &dyn Moments, of: &[bool], body: usize, bands: usize, at: Fine) -> Option<Vec<f64>> {
    let who: Vec<usize> = (0..of.len()).filter(|k| of[*k] && *k != body).collect();
    let home = all.spot(body, at)?;
    let spots = (who.iter())
        .map(|k| all.spot(*k, at))
        .collect::<Option<Vec<_>>>()?;
    let mut out = vec![0.0; bands];
    for (star, spot) in spots.iter().enumerate() {
        let Some(shine) = spot.shine else {
            continue;
        };
        let way = spot.at.from(&home.at, f64::MAX)?;
        let far = way.length();
        let (sun, light) = (way / far, flux(shine.power, far));
        let high = (home.turn.inverse() * sun).y.clamp(-1.0, 1.0);
        let mut lit: Vec<f64> = (0..bands)
            .map(|b| light * mean_over(b, bands, high))
            .collect();
        shadows(&home, &spots, star, light, &mut lit)?;
        for (out, lit) in out.iter_mut().zip(lit) {
            *out += lit;
        }
    }
    Some(out)
}

/// The mean of how high a star stands over one band, all round, where it is
/// over the ground. `high` is the sine of its latitude.
fn mean_over(band: usize, bands: usize, high: f64) -> f64 {
    let edge = |k: usize| -1.0 + 2.0 * k as f64 / bands as f64;
    let (low, top) = (edge(band), edge(band + 1));
    let side = ((1.0 - high) * (1.0 + high)).max(0.0).sqrt();
    let at = |x: f64| {
        let wide = ((1.0 - x) * (1.0 + x)).max(0.0).sqrt() * side;
        let rise = x * high;
        // How far round the sun is up, from never to always.
        let half = if rise >= wide {
            PI
        } else if rise <= -wide {
            return 0.0;
        } else {
            libm::acos((-rise / wide).clamp(-1.0, 1.0))
        };
        (half * rise + wide * libm::sin(half)) / PI
    };
    // Where days without night begin and end the curve has a corner.
    let mut edges = vec![low, top];
    edges.extend([-side, side].into_iter().filter(|x| *x > low && *x < top));
    edges.sort_by(f64::total_cmp);
    // By latitude, so that it is smooth at the poles.
    let by_angle = |a: f64| at(libm::sin(a)) * libm::cos(a);
    let angle = |x: f64| libm::asin(x.clamp(-1.0, 1.0));
    let sum: f64 = (edges.windows(2))
        .map(|w| gauss(angle(w[0]), angle(w[1]), by_angle))
        .sum();
    sum / (top - low)
}

/// Takes away what other bodies keep off this one. Looked at across whatever
/// is smaller, the shadow or the body, so neither is missed between two looks.
fn shadows(home: &Spot, spots: &[Spot], star: usize, light: f64, out: &mut [f64]) -> Option<()> {
    let sun = &spots[star];
    let clear = out.to_vec();
    let way = sun.at.from(&home.at, f64::MAX)?;
    let far = way.length();
    let to_sun = way / far;
    let width = sun.radius;
    let (x, y) = to_sun.any_orthonormal_pair();
    let back = home.turn.inverse();
    let mut before: Vec<&Spot> = Vec::new();
    for (other, moon) in spots.iter().enumerate() {
        if other == star {
            continue;
        }
        let off = moon.at.from(&home.at, f64::MAX)?;
        let along = off.dot(to_sun);
        if along <= 0.0 || along >= far {
            continue;
        }
        // The edge of its half shadow where the body is.
        let grows = (moon.radius + width) / (far - along) * (along + home.radius);
        let reach = moon.radius + grows;
        // Its middle there lies on the line from the star through it.
        let side = off - to_sun * along;
        let middle = side * (far / (far - along));
        if middle.length() >= reach + home.radius {
            continue;
        }
        // What it takes of the light at a place on the ground.
        let lost = |spot: DVec3| -> Option<f64> {
            let here = home.at.offset(spot)?;
            let disk = Disk::new(sun.at.from(&here, f64::MAX)?, width)?;
            let mut covers = (before.iter().copied().chain([moon]))
                .map(|k| Disk::new(k.at.from(&here, f64::MAX)?, k.radius))
                .collect::<Option<Vec<_>>>()?;
            let left = seen(&disk, None, &covers);
            covers.pop();
            Some((seen(&disk, None, &covers) - left).max(0.0))
        };
        let bands = out.len();
        if reach > home.radius {
            // Over each band by itself, so one that is all dark gets nothing.
            let rows = 12usize.div_ceil(bands).max(4);
            const ROUND: usize = 32;
            for (band, out) in out.iter_mut().enumerate() {
                let (mut dark, mut whole) = (0.0, 0.0);
                for row in 0..rows {
                    let up = (row as f64 + 0.5) / rows as f64;
                    let north = (band as f64 + up) / bands as f64 * 2.0 - 1.0;
                    let round = ((1.0 - north) * (1.0 + north)).max(0.0).sqrt();
                    // No two rows look along the same lines.
                    let turned = ((band * rows + row) as f64 * 0.618_034).fract();
                    for k in 0..ROUND {
                        let angle = (k as f64 + turned) / ROUND as f64 * 2.0 * PI;
                        let spot =
                            DVec3::new(round * libm::cos(angle), north, round * libm::sin(angle));
                        let spot = home.turn * spot;
                        let high = spot.dot(to_sun);
                        if high > 0.0 {
                            whole += high;
                            dark += high * lost(spot * home.radius)?;
                        }
                    }
                }
                if whole > 0.0 {
                    *out = (*out - clear[band] * dark / whole).max(0.0);
                }
            }
        } else {
            const RINGS: usize = 8;
            const ROUND: usize = 24;
            for ring in 0..RINGS {
                // Rings of one area each.
                let r = reach * ((ring as f64 + 0.5) / RINGS as f64).sqrt();
                for k in 0..ROUND {
                    let angle = (k as f64 + 0.5 * (ring % 2) as f64) / ROUND as f64 * 2.0 * PI;
                    let q = middle + (x * libm::cos(angle) + y * libm::sin(angle)) * r;
                    let deep = home.radius * home.radius - q.length_squared();
                    if deep <= 0.0 {
                        continue;
                    }
                    let spot = q + to_sun * deep.sqrt();
                    let lost = lost(spot)?;
                    let area = PI * reach * reach / (RINGS * ROUND) as f64;
                    let band = 4.0 * PI * home.radius * home.radius / bands as f64;
                    let north = (back * (spot / home.radius)).y;
                    let k = ((north + 1.0) * 0.5 * bands as f64) as usize;
                    let k = k.min(bands - 1);
                    out[k] = (out[k] - light * lost * area / band).max(0.0);
                }
            }
        }
        before.push(moon);
    }
    Some(())
}

/// Moments at which a shadow comes onto a body or leaves it, and who may
/// throw one.
type Shades = (Vec<Fine>, Vec<[usize; 2]>);

fn touched(look: &Look) -> Option<Shades> {
    let (all, body, from, to) = (look.all, look.body, look.from, look.to);
    let (mut out, mut by) = (vec![from, to], Vec::new());
    all.bends(from, to, &mut out);
    let half = long((to - from) / 2 + 1);
    for star in look.stars() {
        for other in 0..look.middle.len() {
            if other == body || other == star {
                continue;
            }
            let moves = |past: f64, seconds: f64| {
                let fast = look.fast[other] + look.fast[star];
                (fast * 4.0 * past.max(1.0) + look.grows[star]) * seconds
            };
            // Most never throw one.
            let m = &look.middle;
            let (gap, past) = gap(&m[body], &m[star], &m[other])?;
            if gap > moves(past, half) {
                continue;
            }
            by.push([star, other]);
            let mut f = |at: Fine, seconds: f64| {
                let (gap, past) = gap_at(all, body, star, other, at)?;
                Some((gap, moves(past, seconds)))
            };
            crossings(from, to, &mut f, &mut out)?;
        }
    }
    out.sort_unstable();
    out.dedup();
    Some((out, by))
}

/// Metres from a body to the shadow another throws by a star, under 0 when
/// it lies on it. The second is how far off the other is, as a share of the
/// way to the star.
fn gap(home: &Spot, sun: &Spot, moon: &Spot) -> Option<(f64, f64)> {
    let way = sun.at.from(&home.at, f64::MAX)?;
    let off = moon.at.from(&home.at, f64::MAX)?;
    // How far it is from the line that touches both, on the moon's side.
    // Lengths, so it changes no faster than they go.
    let far = way.length();
    let along = off.dot(way) / far;
    let side = (off - way * (along / far)).length();
    let share = (along / far).clamp(0.0, 1.0);
    let reach = home.radius * (1.0 - share) + sun.radius * share + moon.radius;
    Some((side - reach + (-along).max(0.0), off.length() / far))
}

fn gap_at(
    all: &dyn Moments,
    body: usize,
    star: usize,
    other: usize,
    at: Fine,
) -> Option<(f64, f64)> {
    gap(
        &all.spot(body, at)?,
        &all.spot(star, at)?,
        &all.spot(other, at)?,
    )
}

/// Takes a climate from one moment to another. `tide` is watts that warm the
/// whole body. Gives how often its ground changed, and how many bands it
/// worked out the light of a star for.
pub fn go_on(
    climate: &Climate,
    state: &mut State,
    look: &Look,
    tide: &dyn Fn(Fine, Fine) -> f64,
) -> Option<(u32, u64)> {
    let (all, body, from) = (look.all, look.body, look.from);
    let (mut changed, mut lit) = (0, 0);
    let stars = look.stars().count() as u64;
    let n = climate.bands as usize;
    let area = {
        let r = all.spot(body, from)?.radius;
        4.0 * PI * r * r
    };
    let (moments, by) = touched(look)?;
    let mut of = vec![false; look.middle.len()];
    let pairs = by.iter().flatten().copied();
    look.stars().chain(pairs).for_each(|k| of[k] = true);
    // Radians a second by which the light's way may change over the body.
    let slide = (look.stars())
        .map(|star| {
            let far = look.middle[star].at.from(&look.middle[body].at, f64::MAX)?;
            Some(look.fast[star] / far.length())
        })
        .collect::<Option<Vec<_>>>()?;
    let slide = slide.into_iter().fold(0.0, f64::max);
    for pair in moments.windows(2) {
        let (mut at, end) = (pair[0], pair[1]);
        // No longer than in which a shadow goes some way over the body.
        let mut looks = Fine::MAX;
        for [star, other] in &by {
            let middle = at + (end - at) / 2;
            let (gap, past) = gap_at(all, body, *star, *other, middle)?;
            if gap < 0.0 {
                let size = all.spot(body, middle)?.radius + all.spot(*other, middle)?.radius;
                let fast = look.fast[*other] + look.fast[*star] * past.min(1.0);
                let long = size / fast.max(1e-9) / 12.0;
                looks = looks.min(crate::time::floor(long.min(1e9))?.max(PARTS));
            }
        }
        while at < end {
            // No longer than in which the star wanders far over the body.
            let most = crate::time::floor(0.1 / slide.max(1e-12))?;
            let stop = end.min(at.saturating_add(most.max(PARTS).min(looks)));
            lit += 3 * n as u64 * stars;
            let last = (stop - 1).max(at);
            let light = [at, at + (stop - at) / 2, last]
                .into_iter()
                .map(|t| fall(all, &of, body, n, t))
                .collect::<Option<Vec<_>>>()?;
            let inside = tide(at, stop) / area / long(stop - at);
            let (next, flips) = one(climate, state, &light, inside, at, stop);
            changed += flips;
            at = next;
        }
    }
    Some((changed, lit))
}

/// Up to the end, or to the first moment at which some ground changes.
fn one(
    climate: &Climate,
    state: &mut State,
    light: &[Vec<f64>],
    tide: f64,
    from: Fine,
    to: Fine,
) -> (Fine, u32) {
    let n = state.warm.len();
    let back = |ice: bool| {
        if ice {
            climate.ice_reflects
        } else {
            climate.reflects
        }
    };
    let curve = |j: usize| {
        let [a, m, b] = [0, 1, 2].map(|k| light[k][j]);
        // The parabola through the start, the middle and the end.
        [a, 4.0 * m - 3.0 * a - b, 2.0 * (a + b) - 4.0 * m]
    };
    let drive = (0..n)
        .map(|j| {
            let keeps = (1.0 - back(state.ice[j])) / climate.holds;
            let [a, b, c] = curve(j);
            let always = (tide - climate.sends) / climate.holds;
            [a * keeps + always, b * keeps, c * keeps]
        })
        .collect();
    let stretch = Stretch {
        climate,
        from: state.warm.clone(),
        drive,
        span: long(to - from),
    };
    let over = |j: usize, warm: f64| {
        if state.ice[j] {
            warm >= climate.thaws
        } else {
            warm < climate.freezes
        }
    };
    let flips = |warm: &[f64]| (0..n).filter(|j| over(*j, warm[*j])).collect::<Vec<_>>();
    // How fast any band can change, for a look that misses nothing.
    let most = (stretch.from.iter().copied().map(f64::abs)).fold(0.0, f64::max) + 1.0;
    let push = (stretch.drive.iter())
        .map(|d| d.iter().map(|v| v.abs()).sum::<f64>())
        .fold(0.0, f64::max);
    let pace = push
        + (climate.sends_more + 4.0 * climate.passes) / climate.holds
            * (most + push * stretch.span);
    let mut end = to;
    if climate.reflects != climate.ice_reflects {
        let share = |at: Fine| (at - from) as f64 / (to - from) as f64;
        let mut first = None;
        // By halves, earliest first.
        let mut left = vec![(from, to)];
        while let Some((a, b)) = left.pop() {
            let middle = a + (b - a) / 2;
            let warm = stretch.after(share(middle)).0;
            let reach = pace * long((b - a) / 2 + 1);
            let near = (0..n).any(|j| {
                let line = if state.ice[j] {
                    climate.thaws
                } else {
                    climate.freezes
                };
                over(j, warm[j]) || (warm[j] - line).abs() <= reach
            });
            if !near {
                continue;
            }
            if b - a <= PARTS {
                if !flips(&stretch.after(share(b)).0).is_empty() {
                    first = Some(b);
                    break;
                }
                continue;
            }
            left.push((middle, b));
            left.push((a, middle));
        }
        end = first.unwrap_or(to);
    }
    let s = (end - from) as f64 / (to - from) as f64;
    let (warm, sum) = stretch.after(s);
    let span = stretch.span * s;
    for j in 0..n {
        let [a, b, c] = curve(j);
        let came = span * (a + s * (b / 2.0 + s * c / 3.0));
        let books = &mut state.books[j];
        books.came += came;
        books.sent_back += came * back(state.ice[j]);
        books.sent_out += climate.sends * span + climate.sends_more * sum[j];
        books.tide += tide * span;
        for other in [j.checked_sub(1), (j + 1 < n).then_some(j + 1)]
            .into_iter()
            .flatten()
        {
            books.passed += climate.passes * (sum[other] - sum[j]);
        }
    }
    let changed = flips(&warm);
    state.warm = warm;
    for j in &changed {
        state.ice[*j] = !state.ice[*j];
    }
    (end, changed.len() as u32)
}

/// Warmth a latitude has right now, between the middles of its bands.
pub fn warm_at(state: &State, latitude: f64) -> f64 {
    let n = state.warm.len();
    let x = (libm::sin(latitude.to_radians()) + 1.0) * 0.5 * n as f64 - 0.5;
    let low = (x.floor().max(0.0) as usize).min(n - 1);
    let high = (low + 1).min(n - 1);
    let t = (x - low as f64).clamp(0.0, 1.0);
    state.warm[low] * (1.0 - t) + state.warm[high] * t
}

/// The way to a latitude and longitude in a body's own axes.
pub fn way(at: [f64; 2]) -> DVec3 {
    blockloom_planet::sphere::from_lat_lon(at)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_and_large_sums_agree_where_they_meet() {
        for z in [-3.0, -0.51, -0.5, -0.49, -1e-3, -1e-12, 0.0] {
            let p = phi(z);
            // Each from the next, as they are defined.
            let mut factor = 1.0;
            assert!((p[0] - libm::exp(z)).abs() < 1e-15);
            for k in 1..5 {
                let want = p[k] * z + factor;
                assert!((p[k - 1] - want).abs() < 2e-15, "{z} {k}");
                factor /= k as f64;
            }
        }
    }

    #[test]
    fn a_ball_gets_as_much_as_its_shadow_is_wide_whatever_leans() {
        for bands in [1, 2, 9, 40] {
            for high in [-1.0, -0.4, 0.0, 0.3, 0.97, 1.0] {
                let sum: f64 = (0..bands).map(|b| mean_over(b, bands, high)).sum();
                let mean = sum / bands as f64;
                assert!((mean - 0.25).abs() < 1e-5, "{bands} {high}: {mean}");
            }
        }
    }
}
