//! Where a ray meets the ground, asked of the land itself and not of what
//! happens to be drawn. A pick from orbit and one from a metre away name the
//! same spot.

use crate::air::in_ball;
use crate::ground::Ground;
use crate::sphere::unit;
use glam::DVec3;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hit {
    /// Metres along the ray.
    pub far: f64,
    /// From the planet's middle, in its axes.
    pub at: DVec3,
    /// Of the land as grown there, metres over the radius.
    pub height: f64,
}

impl Ground {
    /// Whether there is ground at a point. Water is none.
    pub fn solid(&self, at: DVec3) -> bool {
        if at.length() < self.radius() + self.lowest() {
            return true;
        }
        let dug = self.volumes.iter().find_map(|v| v.solid(at));
        dug.unwrap_or_else(|| at.length() < self.radius() + self.height(unit(at)))
    }

    /// Away from the ground near a point on it, as the land slopes there.
    /// Dug walls aren't looked at.
    pub fn normal_at(&self, at: DVec3) -> DVec3 {
        let up = unit(at);
        let (east, north) = crate::sphere::ground_axes(up);
        let step = self.grain_of(self.finest) / self.radius();
        let rise =
            |way: DVec3| self.height(unit(up + way * step)) - self.height(unit(up - way * step));
        let run = 2.0 * step * at.length().max(1e-9);
        unit(up - (east * rise(east) + north * rise(north)) / run)
    }

    /// The first ground along a ray, up to `most` metres. `way` has length
    /// one.
    pub fn cast(&self, from: DVec3, way: DVec3, most: f64) -> Option<Hit> {
        let r = self.radius();
        let [enter, leave] = in_ball(from, way, r + self.highest() + 1.0)?;
        // Under the lowest height all is solid, so a ray ends there at last.
        let deep = in_ball(from, way, r + self.lowest()).map_or(f64::MAX, |[a, _]| a);
        let end = leave.min(most);
        let end = if deep > 0.0 {
            end.min(deep + 1e-3)
        } else {
            end
        };
        let least = self.grain_of(self.finest) * 0.25;
        let mut t = enter.max(0.0);
        if t > end {
            return None;
        }
        if self.solid(from + way * t) {
            return Some(self.hit(from, way, t));
        }
        let mut last = t;
        while t < end {
            let at = from + way * t;
            let over = at.length() - r - self.height(unit(at));
            let digging = self.volumes.iter().any(|v| v.holds(at, over.abs()));
            // Slopes are rarely over one in one, so the height over the
            // ground is most of a safe step.
            let step = if digging {
                least
            } else {
                (over * 0.5).max(least)
            };
            last = t;
            t = (t + step).min(end);
            if self.solid(from + way * t) {
                let (mut out, mut inside) = (last, t);
                for _ in 0..48 {
                    let mid = (out + inside) * 0.5;
                    if self.solid(from + way * mid) {
                        inside = mid;
                    } else {
                        out = mid;
                    }
                }
                return Some(self.hit(from, way, inside));
            }
        }
        let _ = last;
        None
    }

    fn hit(&self, from: DVec3, way: DVec3, far: f64) -> Hit {
        let at = from + way * far;
        Hit {
            far,
            at,
            height: self.height(unit(at)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::{Dig, Planet, Site};
    use crate::sphere::{from_lat_lon, ground_axes};
    use std::sync::Arc;

    #[test]
    fn a_ray_from_any_distance_names_the_same_spot() {
        let ground = Ground::new(Arc::new(Planet::default()));
        for at in [[10.0, 20.0], [89.99, 0.0], [-35.2, 45.0]] {
            let dir = from_lat_lon(at);
            let spot = dir * (ground.radius() + ground.height(dir));
            for far in [1.0, 300.0, 2e4, 1e7, 1e10] {
                let hit = ground.cast(spot + dir * far, -dir, f64::MAX).unwrap();
                assert!(
                    (hit.at - spot).length() < 1e-4 * (1.0 + far * 1e-9),
                    "{at:?} {far}"
                );
            }
            assert_eq!(ground.cast(spot + dir * 50.0, -dir, 40.0), None);
            assert_eq!(ground.cast(spot + dir * 50.0, dir, f64::MAX), None);
        }
    }

    #[test]
    fn a_ray_goes_down_a_shaft_and_along_a_tunnel() {
        let mut planet = Planet::default();
        planet.land.mountains = 0.0;
        planet.land.cliffs = 0.0;
        planet.sites.push(Site {
            id: "s".into(),
            at: [12.0, 33.0],
            cells: 32,
            down: 18.0,
            up: 14.0,
            digs: vec![Dig {
                id: 1,
                fill: false,
                from: [0.0, 4.0, 0.0],
                to: [0.0, -9.0, 0.0],
                size: 2.5,
            }],
            ..Site::default()
        });
        let ground = Ground::new(Arc::new(planet));
        let volume = &ground.volumes[0];
        let up = volume.middle();
        let hit = ground
            .cast(volume.origin() + up * 100.0, -up, f64::MAX)
            .unwrap();
        let deep = (hit.at - volume.origin()).dot(up);
        assert!((-12.5..-10.5).contains(&deep), "{deep}");
        let (east, _) = ground_axes(up);
        let side = ground
            .cast(volume.point([0.0, -6.0, 0.0]), east, f64::MAX)
            .unwrap();
        assert!((side.far - 2.5).abs() < 0.5, "{}", side.far);
    }
}
