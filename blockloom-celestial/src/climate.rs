//! A climate of a few bands, each as large as the next, that store heat,
//! send some out and pass some on. Worked out exactly for light that changes
//! as a curve, and split where ice comes or goes, so what follows is always
//! worked out with the ground that is there.

use crate::doc::Climate;
use crate::light::{Disk, Moments, covers, crossings, flux, gauss, seen};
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
    let home = all.spot(body, at)?;
    let mut out = vec![0.0; bands];
    for star in 0..all.count() {
        let spot = all.spot(star, at)?;
        let Some(shine) = spot.shine.filter(|_| star != body) else {
            continue;
        };
        let way = spot.at.from(&home.at, f64::MAX)?;
        let far = way.length();
        let (sun, light) = (way / far, flux(shine.power, far));
        let high = (home.turn.inverse() * sun).y.clamp(-1.0, 1.0);
        for (band, out) in out.iter_mut().enumerate() {
            *out += light * mean_over(band, bands, high);
        }
        shadows(all, body, star, at, light, &mut out)?;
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

/// Takes away what other bodies keep off this one. Looked at in the shadow
/// and not on the ground, so a small one is never missed between two places.
fn shadows(
    all: &dyn Moments,
    body: usize,
    star: usize,
    at: Fine,
    light: f64,
    out: &mut [f64],
) -> Option<()> {
    let (home, sun) = (all.spot(body, at)?, all.spot(star, at)?);
    let way = sun.at.from(&home.at, f64::MAX)?;
    let far = way.length();
    let to_sun = way / far;
    let width = sun.shine.map_or(sun.radius, |s| s.radius);
    let (x, y) = to_sun.any_orthonormal_pair();
    let back = home.turn.inverse();
    let mut before: Vec<usize> = Vec::new();
    for other in 0..all.count() {
        if other == body || other == star {
            continue;
        }
        let moon = all.spot(other, at)?;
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
                let here = home.at.offset(spot)?;
                let disk = Disk::new(sun.at.from(&here, f64::MAX)?, width)?;
                let mut hide = before.clone();
                let share = |which: &[usize]| -> Option<f64> {
                    let skip: Vec<usize> =
                        (0..all.count()).filter(|k| !which.contains(k)).collect();
                    Some(seen(&disk, None, &covers(all, &here, &skip, at)?))
                };
                let was = if before.is_empty() {
                    1.0
                } else {
                    share(&hide)?
                };
                hide.push(other);
                let lost = was - share(&hide)?;
                if lost > 0.0 {
                    let area = PI * reach * reach / (RINGS * ROUND) as f64;
                    let band = 4.0 * PI * home.radius * home.radius / out.len() as f64;
                    let north = (back * (spot / home.radius)).y;
                    let k = ((north + 1.0) * 0.5 * out.len() as f64) as usize;
                    let k = k.min(out.len() - 1);
                    out[k] = (out[k] - light * lost * area / band).max(0.0);
                }
            }
        }
        before.push(other);
    }
    Some(())
}

/// Moments at which a shadow comes onto a body or leaves it.
fn touched(all: &dyn Moments, body: usize, from: Fine, to: Fine) -> Option<Vec<Fine>> {
    let mut out = vec![from, to];
    all.bends(from, to, &mut out);
    for star in 0..all.count() {
        if star == body || all.spot(star, from)?.shine.is_none() {
            continue;
        }
        for other in 0..all.count() {
            if other == body || other == star {
                continue;
            }
            let fast = all.fastest(body, other, from, to)? + all.fastest(body, star, from, to)?;
            let mut f = |at: Fine| {
                let (home, sun, moon) = (
                    all.spot(body, at)?,
                    all.spot(star, at)?,
                    all.spot(other, at)?,
                );
                let way = sun.at.from(&home.at, f64::MAX)?;
                let off = moon.at.from(&home.at, f64::MAX)?;
                let width = sun.shine.map_or(sun.radius, |s| s.radius);
                // How far it is from the line that touches both, on the
                // moon's side. Lengths, so it changes no faster than they go.
                let far = way.length();
                let along = off.dot(way) / far;
                let side = (off - way * (along / far)).length();
                let share = (along / far).clamp(0.0, 1.0);
                let reach = home.radius * (1.0 - share) + width * share + moon.radius;
                Some(side - reach + (-along).max(0.0))
            };
            crossings(from, to, fast * 4.0, &mut f, &mut out)?;
        }
    }
    out.sort_unstable();
    out.dedup();
    Some(out)
}

/// Takes a climate from one moment to another. `tide` is watts that warm the
/// whole body. Gives how often its ground changed, and the work it was.
pub fn go_on(
    climate: &Climate,
    state: &mut State,
    all: &dyn Moments,
    body: usize,
    tide: &dyn Fn(Fine, Fine) -> f64,
    from: Fine,
    to: Fine,
) -> Option<(u32, u64)> {
    let (mut changed, mut work) = (0, 0);
    let n = climate.bands as usize;
    let area = {
        let r = all.spot(body, from)?.radius;
        4.0 * PI * r * r
    };
    for pair in touched(all, body, from, to)?.windows(2) {
        let (mut at, end) = (pair[0], pair[1]);
        while at < end {
            // No longer than in which the star wanders far over the body.
            let most = crate::time::floor(0.1 / slide(all, body, at, end)?.max(1e-12))?;
            let stop = end.min(at.saturating_add(most.max(PARTS)));
            work += 3 * (n * all.count()) as u64;
            let last = (stop - 1).max(at);
            let light = [at, at + (stop - at) / 2, last]
                .into_iter()
                .map(|t| falls(all, body, n, t))
                .collect::<Option<Vec<_>>>()?;
            let inside = tide(at, stop) / area / long(stop - at);
            let (next, flips) = one(climate, state, &light, inside, at, stop);
            changed += flips;
            at = next;
        }
    }
    Some((changed, work))
}

/// Radians a second by which the light's direction may change over a body.
fn slide(all: &dyn Moments, body: usize, from: Fine, to: Fine) -> Option<f64> {
    let mut most = 0.0f64;
    for star in 0..all.count() {
        let spot = all.spot(star, from)?;
        if star == body || spot.shine.is_none() {
            continue;
        }
        let far = spot.at.from(&all.spot(body, from)?.at, f64::MAX)?.length();
        most = most.max(all.fastest(body, star, from, to)? / far);
    }
    Some(most)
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
