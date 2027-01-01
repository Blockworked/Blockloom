//! Starlight: how much of each star a place sees, and how much light arrives
//! over a stretch of time.
//!
//! Light takes no time here: a place is lit by where everything is at that
//! same moment. A star is an even disk. What covers it is put together as
//! one shape, so two moons before the sun never count twice. Nothing here
//! knows of a camera, a picture or its exposure.

use crate::star::Shine;
use crate::time::{Fine, PARTS, long};
use blockloom_planet::place::Place;
use glam::{DQuat, DVec3};
use std::f64::consts::{FRAC_PI_2, PI};

/// Where a body is at one moment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spot {
    pub at: Place,
    pub turn: DQuat,
    pub radius: f64,
    /// When it is a star.
    pub shine: Option<Shine>,
}

/// Everything at any moment of a stretch that is already worked out.
pub trait Moments {
    fn count(&self) -> usize;
    /// None outside of what is known.
    fn spot(&self, body: usize, at: Fine) -> Option<Spot>;
    /// No two bodies, or places on them, move faster past each other than
    /// this in the stretch, metres a second.
    fn fastest(&self, a: usize, b: usize, from: Fine, to: Fine) -> Option<f64>;
    /// Radians a second it turns at most.
    fn turns(&self, body: usize, from: Fine, to: Fine) -> Option<f64>;
    /// Moments in the stretch at which a star changes its course.
    fn bends(&self, from: Fine, to: Fine, out: &mut Vec<Fine>);
}

/// Something round in the sky: the way to it and the sine of half its width.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Disk {
    pub way: DVec3,
    pub wide: f64,
    pub far: f64,
}

impl Disk {
    pub fn new(way: DVec3, radius: f64) -> Option<Self> {
        let far = way.length();
        (far > 0.0).then(|| Self {
            way: way / far,
            wide: (radius / far).min(1.0),
            far,
        })
    }

    fn half(&self) -> f64 {
        libm::asin(self.wide)
    }
}

pub fn apart(a: DVec3, b: DVec3) -> f64 {
    libm::atan2(a.cross(b).length(), a.dot(b))
}

/// Watts to a square metre that faces a star.
pub fn flux(power: f64, far: f64) -> f64 {
    power / (4.0 * PI * far * far)
}

/// Gauss's points and weights for twelve, one half of them.
#[allow(clippy::excessive_precision)]
const GAUSS: [(f64, f64); 6] = [
    (0.125_233_408_511_468_92, 0.249_147_045_813_402_8),
    (0.367_831_498_998_180_2, 0.233_492_536_538_354_8),
    (0.587_317_954_286_617_4, 0.203_167_426_723_065_9),
    (0.769_902_674_194_304_7, 0.160_078_328_543_346_2),
    (0.904_117_256_370_474_8, 0.106_939_325_995_318_4),
    (0.981_560_634_246_719_3, 0.047_175_336_386_511_83),
];

/// Adds `f` up from `a` to `b`.
pub fn gauss(a: f64, b: f64, mut f: impl FnMut(f64) -> f64) -> f64 {
    let (middle, half) = ((a + b) * 0.5, (b - a) * 0.5);
    let sum: f64 = (GAUSS.iter())
        .map(|(x, w)| w * (f(middle - half * x) + f(middle + half * x)))
        .sum();
    sum * half
}

/// How much of a star's disk is seen past `covers`, and with `up` how much
/// of its light falls on level ground there, both as shares of all of it
/// straight on. Ground ends the sky at the level line.
pub fn seen(star: &Disk, up: Option<DVec3>, covers: &[Disk]) -> f64 {
    let high = up.map_or(1.0, |up| star.way.dot(up));
    // Towards up across the disk. Any way does without a ground.
    let axis = up
        .map(|up| up - star.way * high)
        .and_then(|a| a.try_normalize())
        .unwrap_or_else(|| star.way.any_orthonormal_vector());
    let side = star.way.cross(axis);
    let steep = up.map_or(0.0, |up| axis.dot(up)) * star.wide;
    // Covers as circles over the star's own, which is one wide.
    let mut over: Vec<(f64, f64, f64)> = Vec::new();
    for cover in covers {
        if cover.far >= star.far || cover.way.dot(star.way) <= 0.0 {
            continue;
        }
        let off = [cover.way.dot(side), cover.way.dot(axis)].map(|v| v / star.wide);
        let wide = cover.wide / star.wide;
        let far = libm::hypot(off[0], off[1]);
        if far >= 1.0 + wide {
            continue;
        }
        if far + 1.0 <= wide {
            return 0.0;
        }
        over.push((off[0], off[1], wide));
    }
    let level = |y: f64| if up.is_some() { high + y * steep } else { 1.0 };
    // The lowest part that is over the ground.
    let low = match up {
        None => -1.0,
        Some(_) if steep > 0.0 => (-high / steep).clamp(-1.0, 1.0),
        Some(_) if high > 0.0 => -1.0,
        Some(_) => 1.0,
    };
    if low >= 1.0 {
        return 0.0;
    }
    if over.is_empty() && low <= -1.0 {
        return level(0.0).max(0.0);
    }
    // Strips across the disk, by angle so that its round ends are smooth,
    // broken where a cover begins or ends.
    let mut breaks = vec![libm::asin(low), FRAC_PI_2];
    for (_, y, wide) in &over {
        for edge in [y - wide, y + wide] {
            if edge > low && edge < 1.0 {
                breaks.push(libm::asin(edge));
            }
        }
    }
    breaks.sort_by(f64::total_cmp);
    let mut cuts: Vec<(f64, f64)> = Vec::with_capacity(over.len());
    let mut strip = |angle: f64| {
        let (y, half) = (libm::sin(angle), libm::cos(angle));
        cuts.clear();
        for (x, cy, wide) in &over {
            let reach = wide * wide - (y - cy) * (y - cy);
            if reach > 0.0 {
                let reach = reach.sqrt();
                let cut = ((x - reach).max(-half), (x + reach).min(half));
                if cut.1 > cut.0 {
                    cuts.push(cut);
                }
            }
        }
        cuts.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (mut covered, mut end) = (0.0, f64::NEG_INFINITY);
        for (a, b) in cuts.iter() {
            covered += (b - a.max(end)).max(0.0);
            end = end.max(*b);
        }
        (2.0 * half - covered) * half * level(y).max(0.0)
    };
    let sum: f64 = (breaks.windows(2))
        .map(|w| gauss(w[0], w[1], &mut strip))
        .sum();
    (sum / PI).clamp(0.0, 1.0)
}

/// Light a place gets in some time, joules a square metre of level ground.
#[derive(Debug, Clone, Copy, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct Got {
    pub light: f64,
    /// What it would have been with nothing before any star.
    pub clear: f64,
}

/// Watts a square metre of level ground gets right now, and without anything
/// before the stars.
pub fn now(all: &dyn Moments, body: usize, way: DVec3, at: Fine) -> Option<[f64; 2]> {
    let home = all.spot(body, at)?;
    let up = home.turn * way;
    let here = home.at.offset(up * home.radius)?;
    at_place(all, &here, Some(up), Some(body), at)
}

/// The same for any place: level ground on a body, which ends its sky at the
/// level line, or with no `up` whatever faces each star out in the open.
pub fn at_place(
    all: &dyn Moments,
    here: &Place,
    up: Option<DVec3>,
    ground: Option<usize>,
    at: Fine,
) -> Option<[f64; 2]> {
    let mut sum = [0.0; 2];
    for star in 0..all.count() {
        let spot = all.spot(star, at)?;
        let Some(shine) = spot.shine.filter(|_| Some(star) != ground) else {
            continue;
        };
        let disk = Disk::new(spot.at.from(here, f64::MAX)?, shine.radius)?;
        let all_of_it = flux(shine.power, disk.far);
        let bare = seen(&disk, up, &[]);
        if bare == 0.0 {
            continue;
        }
        let covers = covers(all, here, &[ground.unwrap_or(star), star], at)?;
        sum[0] += all_of_it * seen(&disk, up, &covers);
        sum[1] += all_of_it * bare;
    }
    Some(sum)
}

/// Everything at one moment and no other, for whoever only has that.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Still(pub Vec<Spot>);

impl Moments for Still {
    fn count(&self) -> usize {
        self.0.len()
    }

    fn spot(&self, body: usize, _: Fine) -> Option<Spot> {
        self.0.get(body).copied()
    }

    fn fastest(&self, _: usize, _: usize, from: Fine, to: Fine) -> Option<f64> {
        (from == to).then_some(0.0)
    }

    fn turns(&self, _: usize, from: Fine, to: Fine) -> Option<f64> {
        (from == to).then_some(0.0)
    }

    fn bends(&self, _: Fine, _: Fine, _: &mut Vec<Fine>) {}
}

/// Everything else in the sky of a place, but for some.
pub fn covers(all: &dyn Moments, here: &Place, but: &[usize], at: Fine) -> Option<Vec<Disk>> {
    (0..all.count())
        .filter(|k| !but.contains(k))
        .map(|k| {
            let spot = all.spot(k, at)?;
            Disk::new(spot.at.from(here, f64::MAX)?, spot.radius)
        })
        .collect()
}

/// Every moment at which something may pass through nought. `f` gives it at a
/// moment, and how far it may be from that within so many seconds on either
/// side. Passes over nothing: a stretch is only left out when nought can't be
/// reached from its middle. Found to a step of the clock.
pub fn crossings(
    from: Fine,
    to: Fine,
    f: &mut impl FnMut(Fine, f64) -> Option<(f64, f64)>,
    out: &mut Vec<Fine>,
) -> Option<()> {
    let middle = from + (to - from) / 2;
    // A little more than half, for the odd part that halving drops.
    let (v, moves) = f(middle, long((to - from) / 2 + 1))?;
    if v.abs() > moves {
        return Some(());
    }
    if to - from <= PARTS {
        let (a, b) = (f(from, 0.0)?.0, f(to, 0.0)?.0);
        if a.signum() != b.signum() || v.signum() != a.signum() {
            out.push(middle);
        }
        return Some(());
    }
    crossings(from, middle, f, out)?;
    crossings(middle, to, f, out)
}

/// What is the same for every place on one body over one stretch.
pub struct Look<'a> {
    pub all: &'a dyn Moments,
    pub body: usize,
    pub from: Fine,
    pub to: Fine,
    /// Everybody in the middle of it.
    pub middle: Vec<Spot>,
    /// Metres a second past the body at most, and by which each one's own
    /// size may change.
    pub fast: Vec<f64>,
    pub grows: Vec<f64>,
    turns: f64,
    swing: f64,
}

/// How a place's light goes over a stretch: where its course breaks, and
/// what may come before the star at all.
struct Course {
    breaks: Vec<Fine>,
    before: Vec<usize>,
}

impl<'a> Look<'a> {
    pub fn new(all: &'a dyn Moments, body: usize, from: Fine, to: Fine) -> Option<Self> {
        let at = from + (to - from) / 2;
        let middle = (0..all.count())
            .map(|k| all.spot(k, at))
            .collect::<Option<Vec<_>>>()?;
        let fast = (0..all.count())
            .map(|k| all.fastest(body, k, from, to))
            .collect::<Option<Vec<_>>>()?;
        let mut ends = vec![from, to];
        all.bends(from, to, &mut ends);
        ends.sort_unstable();
        let mut grows = vec![0.0f64; middle.len()];
        for (k, spot) in middle.iter().enumerate() {
            if spot.shine.is_none() {
                continue;
            }
            // Between two of its rows a star's size is a line.
            for w in ends.windows(2).filter(|w| w[1] - w[0] > 1) {
                let (a, b) = (all.spot(k, w[0])?.radius, all.spot(k, w[1] - 1)?.radius);
                grows[k] = grows[k].max((b - a).abs() / long(w[1] - 1 - w[0]));
            }
        }
        let turns = all.turns(body, from, to)?;
        Some(Self {
            all,
            body,
            from,
            to,
            swing: turns * middle[body].radius,
            middle,
            fast,
            grows,
            turns,
        })
    }

    fn here(&self, home: &Spot, way: DVec3) -> Option<(Place, DVec3)> {
        let up = home.turn * way;
        Some((home.at.offset(up * home.radius)?, up))
    }

    /// Radians by which the way to something and half its width may change
    /// together in so many seconds, from where it is `far` now.
    fn moves(&self, k: usize, radius: f64, far: f64, seconds: f64) -> f64 {
        let fast = self.fast[k] + self.swing;
        let (near, wide) = (far - fast * seconds, radius + self.grows[k] * seconds);
        let clear = (near - wide) * (near + wide);
        if near <= 0.0 || clear <= 0.0 {
            return f64::INFINITY;
        }
        let edge = clear.sqrt();
        seconds * (fast / near * (1.0 + wide / edge) + self.grows[k] / edge)
    }

    /// A star's edge meets the ground, or the edge of something before it.
    fn course(&self, way: DVec3, star: usize) -> Option<Course> {
        let mut breaks = Vec::new();
        for edge in [-1.0, 1.0] {
            let mut f = |at: Fine, seconds: f64| {
                let (place, up) = self.here(&self.all.spot(self.body, at)?, way)?;
                let spot = self.all.spot(star, at)?;
                let sun = Disk::new(spot.at.from(&place, f64::MAX)?, spot.radius)?;
                let high = libm::asin(sun.way.dot(up).clamp(-1.0, 1.0));
                let moves = self.moves(star, spot.radius, sun.far, seconds);
                Some((high + edge * sun.half(), moves + self.turns * seconds))
            };
            crossings(self.from, self.to, &mut f, &mut breaks)?;
        }
        let mut before = Vec::new();
        let (place, _) = self.here(&self.middle[self.body], way)?;
        let half = long((self.to - self.from) / 2 + 1);
        let disk =
            |spot: &Spot, place: &Place| Disk::new(spot.at.from(place, f64::MAX)?, spot.radius);
        let sun = disk(&self.middle[star], &place)?;
        let sun_moves = self.moves(star, self.middle[star].radius, sun.far, half);
        for other in 0..self.all.count() {
            if other == self.body || other == star {
                continue;
            }
            // Most never come near it.
            let spot = &self.middle[other];
            let cover = disk(spot, &place)?;
            let moves = self.moves(other, spot.radius, cover.far, half) + sun_moves;
            if apart(sun.way, cover.way) - sun.half() - cover.half() > moves {
                continue;
            }
            before.push(other);
            for inner in [false, true] {
                let mut f = |at: Fine, seconds: f64| {
                    let (place, _) = self.here(&self.all.spot(self.body, at)?, way)?;
                    let [s, o] = [star, other].map(|k| self.all.spot(k, at));
                    let (s, o) = (s?, o?);
                    let (sun, cover) = (disk(&s, &place)?, disk(&o, &place)?);
                    let (a, b) = (sun.half(), cover.half());
                    let reach = if inner { (a - b).abs() } else { a + b };
                    let moves = self.moves(star, s.radius, sun.far, seconds)
                        + self.moves(other, o.radius, cover.far, seconds);
                    Some((apart(sun.way, cover.way) - reach, moves))
                };
                crossings(self.from, self.to, &mut f, &mut breaks)?;
            }
        }
        self.all.bends(self.from, self.to, &mut breaks);
        breaks.extend([self.from, self.to]);
        breaks.sort_unstable();
        breaks.dedup();
        Some(Course { breaks, before })
    }

    pub fn stars(&self) -> impl Iterator<Item = usize> + '_ {
        (0..self.middle.len())
            .filter(|star| *star != self.body && self.middle[*star].shine.is_some())
    }

    /// Moments at which something comes before a star or leaves it, as a
    /// place on the body sees them.
    pub fn touches(&self, way: DVec3) -> Option<Vec<Fine>> {
        let mut out = Vec::new();
        for star in self.stars() {
            out.extend(self.course(way, star)?.breaks);
        }
        out.sort_unstable();
        out.dedup();
        Some(out)
    }

    /// Light that arrives at a place, split wherever something begins or
    /// ends, so no flash or eclipse falls between two looks.
    pub fn arrives(&self, way: DVec3) -> Option<Got> {
        let mut got = Got::default();
        if self.to <= self.from {
            return Some(got);
        }
        for star in self.stars() {
            let course = self.course(way, star)?;
            for pair in course.breaks.windows(2) {
                let (a, b) = (pair[0], pair[1]);
                // Short enough that the sun's height is a smooth curve.
                let parts = ((self.turns * long(b - a) / 0.5).ceil() as Fine).clamp(1, 64);
                for part in 0..parts {
                    let ends = [part, part + 1].map(|k| a + (b - a) * k / parts);
                    let part = self.one_star(way, star, &course.before, ends[0], ends[1])?;
                    got.light += part.light;
                    got.clear += part.clear;
                }
            }
        }
        Some(got)
    }

    /// One smooth stretch of one star.
    fn one_star(
        &self,
        way: DVec3,
        star: usize,
        before: &[usize],
        from: Fine,
        to: Fine,
    ) -> Option<Got> {
        let (mut got, half, span) = (Got::default(), (to - from) as f64 * 0.5, long(to - from));
        for (x, w) in GAUSS {
            for x in [-x, x] {
                // Inside, so a jump at either end belongs to one side.
                let at = (from + (half * (1.0 + x)) as Fine).clamp(from, (to - 1).max(from));
                let (here, up) = self.here(&self.all.spot(self.body, at)?, way)?;
                let spot = self.all.spot(star, at)?;
                let shine = spot.shine?;
                let disk = Disk::new(spot.at.from(&here, f64::MAX)?, shine.radius)?;
                let bare = seen(&disk, Some(up), &[]);
                if bare == 0.0 {
                    continue;
                }
                let full = flux(shine.power, disk.far) * w * span * 0.5;
                let covers = before
                    .iter()
                    .map(|k| {
                        let spot = self.all.spot(*k, at)?;
                        Disk::new(spot.at.from(&here, f64::MAX)?, spot.radius)
                    })
                    .collect::<Option<Vec<_>>>()?;
                got.clear += full * bare;
                got.light += full * seen(&disk, Some(up), &covers);
            }
        }
        Some(got)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn disk(x: f64, y: f64, wide: f64, far: f64) -> Disk {
        let way = DVec3::new(x, y, (1.0 - x * x - y * y).sqrt());
        Disk { way, wide, far }
    }

    /// Counts points of the disk, and shares nothing with `seen`.
    fn count(star: &Disk, up: Option<DVec3>, covers: &[Disk]) -> f64 {
        let n = 1400;
        let axis = star.way.any_orthonormal_vector();
        let side = star.way.cross(axis);
        let (mut sum, mut all) = (0.0, 0.0);
        for i in 0..n {
            for j in 0..n {
                let [x, y] = [i, j].map(|k| (f64::from(k) + 0.5) / f64::from(n) * 2.0 - 1.0);
                if x * x + y * y > 1.0 {
                    continue;
                }
                all += 1.0;
                let off = (axis * x + side * y) * star.wide;
                let flat = star.way + off;
                let hidden = covers.iter().any(|c| {
                    let there = c.way - star.way * c.way.dot(star.way);
                    c.far < star.far && (off - there).length() < c.wide
                });
                let level = up.map_or(1.0, |up| flat.dot(up).max(0.0));
                if !hidden {
                    sum += level;
                }
            }
        }
        sum / all
    }

    #[test]
    fn what_covers_a_star_is_one_shape_however_many_make_it() {
        let star = disk(0.0, 0.0, 0.02, 100.0);
        let cases: [&[Disk]; 6] = [
            &[],
            &[disk(0.01, 0.004, 0.012, 9.0)],
            // Half over each other: adding both up would say too much.
            &[
                disk(0.01, 0.004, 0.012, 9.0),
                disk(0.004, 0.006, 0.011, 8.0),
            ],
            // A ring of light stays round it.
            &[disk(0.001, 0.0, 0.015, 9.0)],
            &[disk(0.0, 0.035, 0.016, 9.0)],
            // Behind the star it covers nothing.
            &[disk(0.0, 0.0, 0.019, 101.0)],
        ];
        for covers in cases {
            for up in [None, Some(0.5f64), Some(0.01), Some(0.0), Some(-0.012)] {
                let up = up.map(|h| DVec3::new(0.0, (1.0 - h * h).sqrt(), h));
                let (got, want) = (seen(&star, up, covers), count(&star, up, covers));
                let whole = up.map_or(1.0, |up| (up.z + 0.02).max(0.0));
                assert!(
                    (got - want).abs() < whole * 2e-3,
                    "{covers:?} {up:?}: {got} {want}"
                );
            }
        }
        // However many there are, and whichever comes first.
        let mut many: Vec<Disk> = (0..9)
            .map(|k| disk(-0.018 + 0.002 * f64::from(k), 0.019, 0.002, 9.0))
            .collect();
        many.push(disk(0.0, -0.01, 0.018, 9.0));
        let (got, want) = (seen(&star, None, &many), count(&star, None, &many));
        assert!((got - want).abs() < 2e-3, "{got} {want}");
        many.rotate_right(1);
        assert!((got - seen(&star, None, &many)).abs() < 1e-12);
        let near = disk(0.001, 0.0, 0.021_1, 9.0);
        assert_eq!(seen(&star, None, &[near]), 0.0);
    }

    #[test]
    fn a_dip_between_two_looks_is_found() {
        // Under nought for 30 steps in the middle of four million.
        let dip = 2_345_678 * PARTS;
        let f = |at: Fine| (long(at - dip)).abs() - long(15 * PARTS);
        let mut out = Vec::new();
        let mut both = |at, seconds| Some((f(at), seconds));
        crossings(0, 4_000_000 * PARTS, &mut both, &mut out).unwrap();
        assert_eq!(out.len(), 2, "{out:?}");
        assert!((out[0] - (dip - 15 * PARTS)).abs() <= PARTS);
        assert!((out[1] - (dip + 15 * PARTS)).abs() <= PARTS);
        // Both ends are over nought, and so is the middle of them.
        assert!(f(0) > 0.0 && f(2_000_000 * PARTS) > 0.0);
    }
}
