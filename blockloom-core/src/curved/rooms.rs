//! Rooms and halls that fit together in any space.
//!
//! Where space curves, six equal slabs put round a cube leave gaps or run
//! into each other: how wide a wall has to be depends on how far it stands
//! from the middle. This works out the slabs, so one plan of a building makes
//! sense in flat, spherical and hyperbolic space alike. What comes out are
//! ordinary boxes.

use super::kernel::volume::{Pose, V3, V4, Volume, about, chain};
use serde::{Deserialize, Serialize};

/// How much one piece goes into the next.
const LAP: f64 = 0.05;
/// How far pieces that would lie in one face stand back from each other, so
/// that it is never in doubt which shows.
const STEP: f64 = 0.006;

/// What a room has on one of its sides.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "is")]
pub enum Wall {
    #[default]
    Closed,
    /// Nothing there at all.
    Gone,
    /// A way through, so wide and so high, with its middle `at` metres right
    /// of and above the middle of the wall. On the floor and the ceiling
    /// "above" is toward the back.
    Opening {
        size: [f64; 2],
        #[serde(default)]
        at: [f64; 2],
    },
}

/// The sides in the order a room has its walls.
pub const SIDES: [&str; 6] = ["right", "left", "ceiling", "floor", "back", "front"];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Room {
    /// Its middle, and which way it is turned. Its front is ahead.
    pub at: Pose,
    /// Inside, through the middle.
    pub size: V3,
    /// How thick the walls are.
    pub thick: f64,
    pub walls: [Wall; 6],
}

/// One box of a room.
#[derive(Debug, Clone, PartialEq)]
pub struct Piece {
    pub name: String,
    pub pose: Pose,
    pub size: V3,
}

/// The inverse of [`Volume::tn`], or nothing past the end of space.
fn atn(space: &Volume, t: f64) -> Option<f64> {
    let r = space.radius();
    if space.sign() < 0.0 {
        (t < 1.0).then(|| t.atanh() * r)
    } else if space.sign() > 0.0 {
        Some(t.atan() * r)
    } else {
        Some(t * r)
    }
}

/// How far to the side a plane `half` from the middle line is from a spot
/// `off` metres along it, at the farthest of the way from `lo` to `hi`.
fn reach(space: &Volume, half: f64, lo: f64, hi: f64) -> Option<f64> {
    let (near, far) = (lo.abs().min(hi.abs()), lo.abs().max(hi.abs()));
    let near = if lo * hi <= 0.0 { 0.0 } else { near };
    let r = space.radius();
    let by = if space.sign() < 0.0 {
        (far / r).cosh()
    } else if space.sign() > 0.0 {
        (near / r).cos()
    } else {
        1.0
    };
    atn(space, space.tn(half / r) * by)
}

fn along(axis: usize, by: f64) -> V3 {
    let mut v = [0.0; 3];
    v[axis] = by;
    v
}

/// Halfway from one spot to another, looking on along the way, and how long
/// it is. `up` is which way is up for the one at `from`, in its own terms.
pub fn between(space: &Volume, from: &Pose, to: V4, up: V3) -> Option<(Pose, f64)> {
    let way = space.way(from, to);
    let far = way.distance;
    if far < 1e-9 || way.way == super::kernel::Way::Every {
        return None;
    }
    let ahead = way.along.map(|v| v / far);
    let back = ahead.map(|v| -v);
    let dot = |a: V3, b: V3| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let cross = |a: V3, b: V3| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let unit = |v: V3| {
        let n = dot(v, v).sqrt();
        (n > 1e-6).then(|| v.map(|c| c / n))
    };
    let right = unit(cross(ahead, up))
        .or_else(|| unit(cross(ahead, [0.0, 0.0, 1.0])))
        .or_else(|| unit(cross(ahead, [1.0, 0.0, 0.0])))?;
    let over = cross(back, right);
    let turned = Pose([
        [right[0], right[1], right[2], 0.0],
        [over[0], over[1], over[2], 0.0],
        [back[0], back[1], back[2], 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]);
    let start = space.times(from, &turned);
    Some((space.travel(&start, [0.0, 0.0, -far * 0.5]), far))
}

/// A turn about one of a pose's own axes, in degrees.
pub fn turned(space: &Volume, pose: &Pose, axis: V3, degrees: f64) -> Pose {
    space.times(pose, &Pose::turned(about(axis, degrees.to_radians())))
}

/// The same, one axis after the other.
pub fn turn(degrees: V3) -> Pose {
    let [x, y, z] = degrees.map(f64::to_radians);
    let q = chain(
        about([0.0, 1.0, 0.0], y),
        chain(about([1.0, 0.0, 0.0], x), about([0.0, 0.0, 1.0], z)),
    );
    Pose::turned(q)
}

impl Room {
    /// A closed room.
    pub fn new(at: Pose, size: V3, thick: f64) -> Self {
        Self {
            at,
            size,
            thick,
            walls: [Wall::Closed; 6],
        }
    }

    pub fn with(mut self, side: usize, wall: Wall) -> Self {
        self.walls[side] = wall;
        self
    }

    /// The boxes its walls are made of.
    pub fn pieces(&self, space: &Volume) -> Result<Vec<Piece>, String> {
        let bad = |v: f64| !v.is_finite() || v <= 0.0;
        if self.size.iter().any(|v| bad(*v)) || bad(self.thick) {
            return Err(
                "A room needs a size and walls with some thickness: give numbers over 0".into(),
            );
        }
        let big = || {
            format!(
                "A room of {:.1} by {:.1} by {:.1} m has no corners here, because its walls never meet: make it smaller or the space's radius larger",
                self.size[0], self.size[1], self.size[2]
            )
        };
        let half = self.size.map(|v| v * 0.5);
        let mut all = Vec::new();
        for (side, wall) in self.walls.iter().enumerate() {
            let axis = side / 2;
            let out = if side % 2 == 0 { 1.0 } else { -1.0 };
            let name = SIDES[side];
            let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
            // Across and up as whoever reads the plan says it.
            let (u, v) = match axis {
                0 => (v, u),
                1 => (v, u),
                _ => (u, v),
            };
            let (from, to) = (half[axis], half[axis] + self.thick);
            let over = |a: usize| {
                let back = STEP * (a + 1) as f64 * 0.5;
                reach(space, half[a] + self.thick - back, from, to).ok_or_else(big)
            };
            let wide = [over(u)?, over(v)?];
            let middle = space.travel(&self.at, along(axis, out * (from + to) * 0.5));
            let mut put = |name: String, [ul, uh]: [f64; 2], [vl, vh]: [f64; 2], thick: f64| {
                if uh - ul < 0.02 || vh - vl < 0.02 {
                    return Ok(());
                }
                let way = space.travel(&middle, along(u, (ul + uh) * 0.5));
                let pose = space.travel(&way, along(v, (vl + vh) * 0.5));
                let mut size = [0.0; 3];
                (size[axis], size[u], size[v]) = (thick, uh - ul, vh - vl);
                if space.trouble(size.map(|s| s * 0.5)).is_some() {
                    return Err(big());
                }
                all.push(Piece { name, pose, size });
                Ok(())
            };
            match wall {
                Wall::Gone => {}
                Wall::Closed => put(
                    name.to_string(),
                    [-wide[0], wide[0]],
                    [-wide[1], wide[1]],
                    self.thick,
                )?,
                Wall::Opening { size, at } => {
                    if size.iter().any(|v| bad(*v)) || at.iter().any(|v| !v.is_finite()) {
                        return Err(format!(
                            "The opening in the {name} has no size: give it a width and a height over 0"
                        ));
                    }
                    let (a, b) = (size[0] * 0.5, size[1] * 0.5);
                    if at[0].abs() + a > half[u] + 1e-9 || at[1].abs() + b > half[v] + 1e-9 {
                        return Err(format!(
                            "The opening in the {name} doesn't fit the wall: make it smaller or move it in"
                        ));
                    }
                    put(
                        format!("{name} left"),
                        [-wide[0], at[0] - a],
                        [-wide[1], wide[1]],
                        self.thick,
                    )?;
                    put(
                        format!("{name} right"),
                        [at[0] + a, wide[0]],
                        [-wide[1], wide[1]],
                        self.thick,
                    )?;
                    for (part, lo, hi) in
                        [("over", at[1] + b, wide[1]), ("under", -wide[1], at[1] - b)]
                    {
                        let wide = reach(space, a, lo, hi).ok_or_else(big)? + LAP;
                        put(
                            format!("{name} {part}"),
                            [at[0] - wide, at[0] + wide],
                            [lo, hi],
                            (self.thick - 2.0 * STEP).max(self.thick * 0.5),
                        )?;
                    }
                }
            }
        }
        Ok(all)
    }
}

/// A hall from one spot to another: a room without ends, which stops short
/// of them by `trim`.
pub fn hall(
    space: &Volume,
    from: &Pose,
    to: V4,
    up: V3,
    inside: [f64; 2],
    trim: [f64; 2],
    thick: f64,
) -> Result<Room, String> {
    let (middle, far) = between(space, from, to, up).ok_or(
        "A hall needs two ends that aren't in the same place or at opposite ends of a sphere",
    )?;
    let long = far - trim[0] - trim[1];
    if long <= 0.0 {
        return Err("The hall's ends are closer than the rooms it joins: move them apart".into());
    }
    let at = space.travel(&middle, [0.0, 0.0, (trim[1] - trim[0]) * 0.5]);
    Ok(Room::new(at, [inside[0], inside[1], long], thick)
        .with(4, Wall::Gone)
        .with(5, Wall::Gone))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curved::kernel::volume::{Ray, Shape};

    fn spaces() -> [Volume; 3] {
        [
            Volume::flat(),
            Volume::sphere(12.0),
            Volume::hyperbolic(12.0),
        ]
    }

    /// How far a line from inside goes before a wall, and which.
    fn seen(space: &Volume, room: &[Piece], from: &Pose, along: V3) -> Option<(f64, String)> {
        let ray = Ray::of(from, along);
        room.iter()
            .filter_map(|p| {
                let look = Shape::block(p.size.map(|v| v * 0.5));
                let met = ray.meets(space, &look, &p.pose, 40.0);
                Some((met.first()?.distance, p.name.clone()))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
    }

    /// Many ways round, evenly spread.
    fn ways(n: usize) -> impl Iterator<Item = V3> {
        (0..n).map(move |i| {
            let y = 1.0 - 2.0 * (i as f64 + 0.5) / n as f64;
            let a = i as f64 * 2.399_963_229_728_653;
            let s = (1.0 - y * y).sqrt();
            [s * a.cos(), y, s * a.sin()]
        })
    }

    #[test]
    fn a_closed_room_has_no_gap_in_any_space() {
        for space in spaces() {
            let at = space.times(&space.go([3.0, -2.0, 4.0]), &turn([20.0, 50.0, -35.0]));
            let room = Room::new(at, [5.0, 4.0, 7.0], 0.3);
            let pieces = room.pieces(&space).unwrap();
            assert_eq!(pieces.len(), 6);
            for corner in [[0.0; 3], [2.3, 1.8, 3.2], [-2.3, -1.8, -3.2]] {
                let from = space.travel(&at, corner);
                for way in ways(4000) {
                    assert!(
                        seen(&space, &pieces, &from, way).is_some(),
                        "{space:?}: a gap toward {way:?}"
                    );
                }
            }
            // Inside, it is as big as asked.
            for (way, far) in [
                ([1.0, 0.0, 0.0], 2.5),
                ([0.0, -1.0, 0.0], 2.0),
                ([0.0, 0.0, 1.0], 3.5),
            ] {
                let (got, _) = seen(&space, &pieces, &at, way).unwrap();
                assert!((got - far).abs() < 1e-9, "{space:?}: {got} for {far}");
            }
        }
    }

    #[test]
    fn an_opening_is_where_and_as_big_as_asked() {
        for space in spaces() {
            for side in 0..6 {
                let (size, at) = ([1.2, 1.6], [0.5, -0.4]);
                let room =
                    Room::new(Pose::MIDDLE, [4.0; 3], 0.25).with(side, Wall::Opening { size, at });
                let pieces = room.pieces(&space).unwrap();
                let axis = side / 2;
                let (u, v) = [(2, 1), (0, 2), (0, 1)][axis];
                let out = if side % 2 == 0 { 1.0 } else { -1.0 };
                let wall = space.travel(&Pose::MIDDLE, along(axis, 2.0 * out));
                let through = |x: f64, y: f64| {
                    let spot = space.travel(&space.travel(&wall, along(u, x)), along(v, y));
                    let way = space.way(&Pose::MIDDLE, spot.at());
                    let along = way.along.map(|c| c / way.distance);
                    seen(&space, &pieces, &Pose::MIDDLE, along)
                        .is_none_or(|(d, _)| d > way.distance + 0.02)
                };
                for (x, y, free) in [
                    (0.5, -0.4, true),
                    (0.5 + 0.55, -0.4, true),
                    (0.5 - 0.55, -0.4 + 0.72, true),
                    (0.5 + 0.63, -0.4, false),
                    (0.5 - 0.63, -0.4, false),
                    (0.5, -0.4 + 0.83, false),
                    (0.5, -0.4 - 0.83, false),
                ] {
                    assert_eq!(through(x, y), free, "{space:?} {} at {x} {y}", SIDES[side]);
                }
            }
        }
    }

    #[test]
    fn a_hall_runs_from_one_spot_to_the_other() {
        for space in spaces() {
            let from = space.times(&space.go([2.0, 5.0, -3.0]), &turn([0.0, 30.0, 10.0]));
            let to = space.go([-4.0, -1.0, 5.0]).at();
            let far = space.distance(from.at(), to);
            let room = hall(
                &space,
                &from,
                to,
                [0.0, 1.0, 0.0],
                [2.0, 3.0],
                [0.5, 1.5],
                0.2,
            )
            .unwrap();
            assert!((room.size[2] - (far - 2.0)).abs() < 1e-9);
            let pieces = room.pieces(&space).unwrap();
            assert_eq!(pieces.len(), 4);
            // Straight through it, and nothing else, is free.
            let way = space.way(&from, to);
            let ahead = way.along.map(|c| c / way.distance);
            assert!(seen(&space, &pieces, &from, ahead).is_none());
            assert!(seen(&space, &pieces, &room.at, [1.0, 0.0, 0.0]).is_some());
        }
    }

    #[test]
    fn what_has_no_corners_is_refused() {
        let space = Volume::hyperbolic(4.0);
        let room = Room::new(Pose::MIDDLE, [8.0; 3], 0.2);
        assert!(room.pieces(&space).unwrap_err().contains("make it smaller"));
        assert!(
            Room::new(Pose::MIDDLE, [3.0; 3], 0.2)
                .pieces(&space)
                .is_ok()
        );
    }
}
