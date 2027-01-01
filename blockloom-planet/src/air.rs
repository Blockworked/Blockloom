//! Light through a shell of air, worked out once for each planet.
//!
//! What the sun's light has lost on its way to any height, and how much
//! light the whole sky gives the ground, both only depend on how high the
//! sun stands there. So they are tables, and a picture looks them up. The
//! same tables light the ground, the clouds and the air itself, from the
//! ground and from space, so none of them can disagree.

use crate::doc::{Air, Planet};
use glam::{DVec3, Vec3};

/// Heights and sun angles the tables are worked out for.
pub const ROWS: usize = 32;
pub const COLUMNS: usize = 64;

/// One planet's air, in numbers that only need a height.
#[derive(Debug, Clone, PartialEq)]
pub struct Optics {
    /// Metres from the middle: where heights count from and where it ends.
    pub ground: f64,
    pub top: f64,
    /// Share scattered a metre at height 0, and the height it thins over.
    pub scatter: [f64; 3],
    pub thinning: f64,
    pub haze: f64,
    pub haze_thinning: f64,
    pub glow: f64,
    pub fill: f64,
}

/// Light and what it lost: what comes from a stretch of air towards the eye
/// and the share of what lies behind it that still gets through.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stretch {
    pub light: DVec3,
    pub through: DVec3,
}

impl Stretch {
    pub const NOTHING: Self = Self {
        light: DVec3::ZERO,
        through: DVec3::ONE,
    };

    /// This stretch with another behind it.
    pub fn then(self, behind: Self) -> Self {
        Self {
            light: self.light + self.through * behind.light,
            through: self.through * behind.through,
        }
    }
}

/// Where a ray is between two balls round the middle, nearest first: none,
/// one or two stretches, in metres along `way` and never past `far`.
pub fn between_balls(eye: DVec3, way: DVec3, inner: f64, outer: f64, far: f64) -> Vec<[f64; 2]> {
    let Some([a, b]) = in_ball(eye, way, outer) else {
        return Vec::new();
    };
    let cut = |a: f64, b: f64| {
        let (a, b) = (a.max(0.0), b.min(far));
        (b > a).then_some([a, b])
    };
    match in_ball(eye, way, inner) {
        Some([c, d]) => [cut(a, c), cut(d, b)].into_iter().flatten().collect(),
        None => cut(a, b).into_iter().collect(),
    }
}

/// Where a ray's line is inside a ball, behind the eye too. Worked out from
/// where it passes closest, which keeps its digits far away.
pub fn in_ball(eye: DVec3, way: DVec3, radius: f64) -> Option<[f64; 2]> {
    let close = -eye.dot(way);
    let off = (eye + way * close).length();
    let half = (radius - off) * (radius + off);
    (half > 0.0).then(|| [close - half.sqrt(), close + half.sqrt()])
}

impl Optics {
    pub fn new(planet: &Planet) -> Option<Self> {
        let air = planet.air.as_ref()?;
        Some(Self::of(air, planet.radius))
    }

    /// No air at all, for a ball whose shadow is still its own.
    pub fn none(radius: f64) -> Self {
        Self {
            ground: radius,
            top: radius * 1.05,
            scatter: [0.0; 3],
            thinning: radius * 0.01,
            haze: 0.0,
            haze_thinning: radius * 0.01,
            glow: 0.0,
            fill: 0.0,
        }
    }

    fn of(air: &Air, radius: f64) -> Self {
        // The author says what a ray straight down loses of the color lost
        // most; the rest follows from how the air thins.
        let most = air.color.iter().copied().fold(1e-6f32, f32::max);
        let all = -libm::log(1.0 - air.thickness.clamp(0.0, 0.99)) / air.thinning;
        let haze = -libm::log(1.0 - air.haze.clamp(0.0, 0.99)) / air.haze_thinning;
        Self {
            ground: radius,
            top: radius + air.height,
            scatter: air.color.map(|c| f64::from(c / most) * all),
            thinning: air.thinning,
            haze,
            haze_thinning: air.haze_thinning,
            glow: f64::from(air.glow).clamp(0.0, 0.95),
            fill: f64::from(air.fill).clamp(0.0, 1.0),
        }
    }

    /// How thick the air and the haze are at a height, against height 0.
    /// Both are down to nothing at the top, so there is no edge to see.
    pub fn density(&self, height: f64) -> (f64, f64) {
        let end =
            ((self.top - self.ground - height) / ((self.top - self.ground) * 0.25)).clamp(0.0, 1.0);
        let end = end * end * (3.0 - 2.0 * end);
        let of = |thin: f64| libm::exp(-height.max(0.0) / thin) * end;
        (of(self.thinning), of(self.haze_thinning))
    }

    fn lost(&self, air: f64, haze: f64) -> DVec3 {
        DVec3::from_array(self.scatter) * air + DVec3::splat(self.haze * 1.1 * haze)
    }

    /// The share of light that gets through from `from` along `way` to the
    /// end of the air, not looking at the ground.
    pub fn out(&self, from: DVec3, way: DVec3) -> DVec3 {
        let Some([_, end]) = in_ball(from, way, self.top) else {
            return DVec3::ONE;
        };
        let steps = 48;
        let (mut air, mut haze) = (0.0, 0.0);
        let mut last = 0.0;
        for k in 0..steps {
            // Shorter steps where it is thick.
            let to = end.max(0.0) * ((k + 1) as f64 / steps as f64).powi(2);
            let at = from + way * ((last + to) * 0.5);
            let (a, h) = self.density(at.length() - self.ground);
            air += a * (to - last);
            haze += h * (to - last);
            last = to;
        }
        exp(-self.lost(air, haze))
    }

    /// The share of the sun that gets to a height where it stands at `up`,
    /// the cosine from straight up. It sinks behind the ball over about a
    /// degree and a half.
    pub fn sun(&self, height: f64, up: f64) -> DVec3 {
        let r = self.ground + height.max(0.0);
        let horizon = -libm::sqrt((1.0 - (self.ground / r).powi(2)).max(0.0));
        let seen = ((up - horizon) / 0.026 + 0.5).clamp(0.0, 1.0);
        let seen = seen * seen * (3.0 - 2.0 * seen);
        if seen == 0.0 {
            return DVec3::ZERO;
        }
        // While it sinks its light comes along the horizon.
        let up = up.max(horizon + 1e-4).min(1.0);
        let way = DVec3::new((1.0 - up * up).sqrt(), up, 0.0);
        self.out(DVec3::Y * r, way) * seen
    }

    /// How much is scattered towards an eye that looks `along` the sun's
    /// light by so much (a cosine): by the air and by the haze.
    pub fn phase(&self, along: f64) -> (f64, f64) {
        let g = self.glow;
        let air = 0.75 * (1.0 + along * along) / (4.0 * std::f64::consts::PI);
        let haze = (1.0 - g * g)
            / (4.0 * std::f64::consts::PI * (1.0 + g * g - 2.0 * g * along).powf(1.5));
        (air, haze)
    }

    /// Light from a stretch of a ray, for a sun of strength one. What the
    /// shader does, in the same order.
    pub fn stretch(
        &self,
        table: &Table,
        eye: DVec3,
        way: DVec3,
        [from, to]: [f64; 2],
        sun: DVec3,
        steps: usize,
    ) -> Stretch {
        let (pa, ph) = self.phase(way.dot(sun));
        let even = 1.0 / (4.0 * std::f64::consts::PI);
        let mut all = Stretch::NOTHING;
        let long = (to - from) / steps as f64;
        for k in 0..steps {
            let at = eye + way * (from + (k as f64 + 0.5) * long);
            let r = at.length();
            let (air, haze) = self.density(r - self.ground);
            let lit = table.sun(r - self.ground, at.dot(sun) / r);
            let sky = table.sky(at.dot(sun) / r);
            let s = DVec3::from_array(self.scatter) * air;
            let h = DVec3::splat(self.haze * haze);
            let light = lit * (s * pa + h * ph) + sky * (s + h) * (even * self.fill);
            let lost = self.lost(air, haze);
            // What a step gives when its light fades within it.
            let keep = exp(-lost * long);
            let gives = DVec3::from_array(std::array::from_fn(|c| {
                if lost[c] * long > 1e-6 {
                    light[c] * (1.0 - keep[c]) / lost[c]
                } else {
                    light[c] * long
                }
            }));
            all = all.then(Stretch {
                light: gives,
                through: keep,
            });
        }
        all
    }
}

fn exp(v: DVec3) -> DVec3 {
    DVec3::new(libm::exp(v.x), libm::exp(v.y), libm::exp(v.z))
}

/// Both tables. Looked up with straight lines between, as a texture is.
#[derive(Debug, Clone, PartialEq)]
pub struct Table {
    ground: f64,
    height: f64,
    /// The sun by height ([`ROWS`]) and by how high it stands.
    pub sun: Vec<[f32; 3]>,
    /// The sky's light on level ground, by how high the sun stands.
    pub sky: Vec<[f32; 3]>,
}

impl Table {
    pub fn new(optics: &Optics) -> Self {
        let mut table = Self {
            ground: optics.ground,
            height: optics.top - optics.ground,
            sun: Vec::with_capacity(ROWS * COLUMNS),
            sky: vec![[0.0; 3]; COLUMNS],
        };
        for row in 0..ROWS {
            let t = row as f64 / (ROWS - 1) as f64;
            let height = table.height * t * t;
            for column in 0..COLUMNS {
                let up = table.up(height, column as f64 / (COLUMNS - 1) as f64);
                table.sun.push(optics.sun(height, up).as_vec3().to_array());
            }
        }
        // One bounce from the sun first. What the ground and the air then
        // give back is a share of that, as the author likes it.
        let mut sky = Vec::with_capacity(COLUMNS);
        for column in 0..COLUMNS {
            let up = Self::sky_up(column as f64 / (COLUMNS - 1) as f64);
            let sun = DVec3::new((1.0 - up * up).max(0.0).sqrt(), up, 0.0);
            let eye = DVec3::Y * (optics.ground + 2.0);
            let (mut sum, n) = (DVec3::ZERO, 48);
            for way in crate::ground::spread_out(n * 2) {
                if way.y <= 0.0 {
                    continue;
                }
                let Some([_, end]) = in_ball(eye, way, optics.top) else {
                    continue;
                };
                let got = optics.stretch(&table, eye, way, [0.0, end], sun, 12);
                sum += got.light * way.y;
            }
            let all = sum * (2.0 * std::f64::consts::PI / n as f64);
            sky.push((all * (1.0 + optics.fill)).as_vec3().to_array());
        }
        table.sky = sky;
        table
    }

    /// Columns are closest together at the height's own horizon.
    fn up(&self, height: f64, u: f64) -> f64 {
        let horizon = self.horizon(height);
        let t = u * 2.0 - 1.0;
        if t < 0.0 {
            horizon + (horizon + 1.0) * -(t * t)
        } else {
            horizon + (1.0 - horizon) * t * t
        }
    }

    fn horizon(&self, height: f64) -> f64 {
        let r = self.ground + height.max(0.0);
        -libm::sqrt((1.0 - (self.ground / r).powi(2)).max(0.0))
    }

    /// The sky fades over a few degrees under the horizon.
    fn sky_up(u: f64) -> f64 {
        let t = u * 2.0 - 1.0;
        t * t.abs()
    }

    pub fn sun(&self, height: f64, up: f64) -> DVec3 {
        let horizon = self.horizon(height);
        let off = up.clamp(-1.0, 1.0) - horizon;
        let t = if off < 0.0 {
            -(off / -(horizon + 1.0)).max(0.0).sqrt()
        } else {
            (off / (1.0 - horizon)).sqrt()
        };
        let u = (t + 1.0) * 0.5 * (COLUMNS - 1) as f64;
        let v = (height / self.height).clamp(0.0, 1.0).sqrt() * (ROWS - 1) as f64;
        let row = (v as usize).min(ROWS - 2);
        let a = line(&self.sun[row * COLUMNS..][..COLUMNS], u);
        let b = line(&self.sun[(row + 1) * COLUMNS..][..COLUMNS], u);
        a.lerp(b, v - row as f64)
    }

    pub fn sky(&self, up: f64) -> DVec3 {
        let t = up.signum() * up.abs().min(1.0).sqrt();
        line(&self.sky, (t + 1.0) * 0.5 * (COLUMNS - 1) as f64)
    }
}

fn line(row: &[[f32; 3]], u: f64) -> DVec3 {
    let i = (u.max(0.0) as usize).min(row.len() - 2);
    let (a, b) = (Vec3::from_array(row[i]), Vec3::from_array(row[i + 1]));
    a.as_dvec3()
        .lerp(b.as_dvec3(), (u - i as f64).clamp(0.0, 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sphere::unit;

    fn air() -> (Optics, Table) {
        let optics = Optics::new(&Planet::default()).unwrap();
        let table = Table::new(&optics);
        (optics, table)
    }

    /// All the air a ray goes through, up to `far`.
    fn look(o: &Optics, t: &Table, eye: DVec3, way: DVec3, far: f64, sun: DVec3) -> Stretch {
        (between_balls(eye, way, 0.0, o.top, far).into_iter())
            .map(|s| o.stretch(t, eye, way, s, sun, 64))
            .fold(Stretch::NOTHING, Stretch::then)
    }

    #[test]
    fn a_ray_past_a_ball_has_up_to_two_stretches() {
        let eye = DVec3::new(0.0, 0.0, 5000.0);
        let way = DVec3::NEG_Z;
        let all = between_balls(eye, way, 2000.0, 2600.0, f64::MAX);
        assert_eq!(all, [[2400.0, 3000.0], [7000.0, 7600.0]]);
        assert_eq!(
            between_balls(eye, way, 2000.0, 2600.0, 2900.0),
            [[2400.0, 2900.0]]
        );
        // From between them, over the horizon and out.
        let low = DVec3::new(0.0, 2100.0, 0.0);
        assert_eq!(
            between_balls(low, DVec3::X, 2000.0, 2600.0, f64::MAX).len(),
            1
        );
        assert!(between_balls(eye, DVec3::Z, 2000.0, 2600.0, f64::MAX).is_empty());
        // A billion kilometres off it is still the same shell.
        let far = DVec3::new(2300.0, 0.0, 1e12);
        let [[a, b]] = between_balls(far, way, 2000.0, 2600.0, f64::MAX)[..] else {
            panic!("one stretch over the edge");
        };
        assert!((b - a - 2.0 * (2600f64.powi(2) - 2300f64.powi(2)).sqrt()).abs() < 1e-2);
    }

    #[test]
    fn air_cut_in_two_is_the_same_air() {
        let (o, t) = air();
        let eye = DVec3::new(0.0, 2050.0, 0.0);
        let (way, sun) = (
            unit(DVec3::new(1.0, 0.2, 0.3)),
            unit(DVec3::new(1.0, 0.5, 0.0)),
        );
        let whole = o.stretch(&t, eye, way, [0.0, 800.0], sun, 80);
        let near = o.stretch(&t, eye, way, [0.0, 300.0], sun, 30);
        let far = o.stretch(&t, eye, way, [300.0, 800.0], sun, 50);
        let both = near.then(far);
        assert!((whole.light - both.light).length() < 1e-9);
        assert!((whole.through - both.through).length() < 1e-9);
        // The other way round it isn't: order matters.
        assert!((far.then(near).light - whole.light).length() > 1e-6);
    }

    #[test]
    fn going_up_through_the_top_changes_nothing_at_once() {
        let (o, t) = air();
        let sun = unit(DVec3::new(0.4, 1.0, 0.1));
        for way in [
            DVec3::NEG_Y,
            unit(DVec3::new(1.0, -0.4, 0.0)),
            DVec3::Y,
            DVec3::X,
        ] {
            let mut last: Option<Stretch> = None;
            for k in -40..40 {
                let eye = DVec3::Y * (o.top + f64::from(k));
                let far = in_ball(eye, way, o.ground).map_or(f64::MAX, |[a, _]| a);
                let now = look(&o, &t, eye, way, far, sun);
                if let Some(last) = last {
                    assert!((now.light - last.light).length() < 2e-3, "{way} {k}");
                    assert!((now.through - last.through).length() < 2e-3);
                }
                last = Some(now);
            }
        }
    }

    #[test]
    fn one_side_has_day_while_the_other_has_night() {
        let (_, t) = air();
        let sun = unit(DVec3::new(0.3, 0.9, -0.2));
        for up in crate::ground::spread_out(40) {
            let (here, there) = (up.dot(sun), (-up).dot(sun));
            let bright = |h: f64| (t.sun(2.0, h) * h.max(0.0) + t.sky(h)).length();
            // Nearer to dusk the high air still gives the dark side some.
            if here > 0.5 {
                assert!(bright(here) > 20.0 * bright(there), "{here}");
            }
            if here > 0.1 {
                assert_eq!(t.sun(2.0, there), DVec3::ZERO);
            }
        }
        // And between them nothing jumps.
        let mut last = f64::NAN;
        for k in 0..=400 {
            let h = f64::from(k) / 200.0 - 1.0;
            let now = (t.sun(2.0, h) * h.max(0.0) + t.sky(h)).length();
            assert!(!((now - last).abs() > 0.02), "{h}: {last} to {now}");
            last = now;
        }
    }

    #[test]
    fn a_low_sun_is_red_and_the_sky_by_day_is_blue() {
        let (o, t) = air();
        let low = t.sun(0.0, 0.02);
        assert!(low.x > low.z * 1.5, "{low}");
        let noon = t.sky(1.0);
        assert!(noon.z > noon.x * 1.5, "{noon}");
        // The table is the thing itself but for a few hundredths.
        for (h, up) in [
            (0.0, 1.0),
            (30.0, 0.3),
            (200.0, 0.05),
            (400.0, -0.3),
            (90.0, 0.0),
        ] {
            assert!((t.sun(h, up) - o.sun(h, up)).length() < 0.05, "{h} {up}");
        }
    }

    #[test]
    fn no_air_over_the_top() {
        let (o, _) = air();
        assert_eq!(o.density(o.top - o.ground), (0.0, 0.0));
        assert_eq!(o.density(o.top - o.ground + 50.0), (0.0, 0.0));
        assert!((o.out(DVec3::Y * o.ground, DVec3::Y).z - 0.72 * 0.95).abs() < 0.05);
    }
}
