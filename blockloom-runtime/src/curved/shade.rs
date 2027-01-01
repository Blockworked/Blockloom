//! Which solids can come between a lamp and a thing it lights, worked out for
//! whole things ahead of the shader, so that each point asks few of them.
//!
//! A straight way is every mix of its two ends, and so is a block of its
//! corners. So a side with the lamp and every corner of the lit thing beyond it
//! clears the whole block, however space curves.

use blockloom_core::curved::kernel::volume::{Core, Pose, Shape, V3, V4, Volume};
use std::collections::HashMap;

/// The most solids one lamp is stopped by, a bit for each.
pub(super) const MOST_SHADES: usize = 128;
/// One bit for each of a lamp's solids.
pub(super) type Bits = [u32; 4];
/// Seconds something has to stay put to count as still.
const REST: f64 = 0.5;

/// A box round something: where it is, and how far its sides are, drawn
/// straight.
#[derive(Clone, Copy)]
pub(super) struct Boxed {
    pose: Pose,
    back: Pose,
    half: V3,
    /// It is the thing itself and not just round it.
    whole: bool,
}

impl Boxed {
    pub(super) fn of(space: &Volume, look: &Shape, pose: Pose) -> Self {
        let r = space.radius();
        let (half, whole) = match look.core {
            Core::Block(h) => (h.map(|h| space.tn((h + look.skin) / r)), look.skin == 0.0),
            Core::Line(h) => {
                // On a sphere a pipe drawn straight is widest at its ends.
                let wide = space.tn(look.skin / r) / (h / r).cos().max(1e-3);
                ([wide, space.tn((h + look.skin) / r), wide], false)
            }
            Core::Point => ([space.tn(look.skin / r); 3], false),
        };
        Self {
            pose,
            back: space.back(&pose),
            half,
            whole,
        }
    }

    /// Every corner, `more` further out, as `to` has them.
    fn corners(&self, more: f64, to: &Pose) -> [V4; 8] {
        std::array::from_fn(|n| {
            let side = |a: usize| {
                let far = self.half[a] + more * (1.0 + self.half[a] * self.half[a]);
                if n >> a & 1 == 1 { far } else { -far }
            };
            to.of(self.pose.of([side(0), side(1), side(2), 1.0]))
        })
    }

    /// How far beyond one of its six sides a place in its own frame is.
    fn beyond(&self, side: usize, p: V4) -> f64 {
        let way = if side & 1 == 1 { 1.0 } else { -1.0 };
        way * p[side / 2] - self.half[side / 2] * p[3]
    }
}

/// Whether `solid` can lie on a way from `lamp` to a spot on `lit`, which may
/// be up to `lift` off it. `lit` and `solid` may be the same.
pub(super) fn can_stop(lamp: V4, lit: &Boxed, solid: &Boxed, lift: f64) -> bool {
    let from = solid.back.of(lamp);
    let corners = lit.corners(lift, &solid.back);
    if (0..6).any(|side| {
        solid.beyond(side, from) >= 0.0 && corners.iter().all(|c| solid.beyond(side, *c) >= 0.0)
    }) {
        return false;
    }
    if !lit.whole {
        return true;
    }
    // Only sides turned to the lamp are lit, and what lies behind them all is
    // in no one's way.
    let from = lit.back.of(lamp);
    let corners = solid.corners(0.0, &lit.back);
    (0..6)
        .filter(|side| lit.beyond(*side, from) > 0.0)
        .any(|side| corners.iter().any(|c| lit.beyond(side, *c) > 1e-6))
}

/// How long something has stayed put.
struct Stand {
    number: u32,
    at: (Pose, Option<Shape>),
    /// When it last moved, seconds.
    since: f64,
}

#[derive(Default)]
struct Lamp {
    at: V4,
    range: f64,
    solids: Vec<(u32, bool)>,
    lit: HashMap<u32, Bits>,
}

/// What was worked out before, and holds while nothing in it moves.
#[derive(Default)]
pub(super) struct Kept {
    stands: HashMap<String, Stand>,
    lamps: HashMap<u32, Lamp>,
    /// The time, seconds.
    pub(super) now: f64,
    /// Rows worked out anew in the last frame.
    pub(super) fresh: usize,
}

impl Kept {
    /// A number for `id` that lasts, and whether it is still.
    pub(super) fn stand(&mut self, id: &str, pose: &Pose, look: Option<Shape>) -> (u32, bool) {
        let next = self.stands.len() as u32 + 1;
        let now = (*pose, look);
        if let Some(stand) = self.stands.get_mut(id) {
            if stand.at != now {
                stand.at = now;
                stand.since = self.now;
            }
            return (stand.number, self.now - stand.since >= REST);
        }
        let stand = Stand {
            number: next,
            at: now,
            since: f64::NEG_INFINITY,
        };
        self.stands.insert(id.to_string(), stand);
        (next, true)
    }

    /// Takes a lamp and what may throw its shadows, by number and whether it
    /// is still. Keeps what it had if that is the same as last time.
    pub(super) fn lamp(&mut self, number: u32, at: V4, range: f64, solids: Vec<(u32, bool)>) {
        let lamp = self.lamps.entry(number).or_default();
        if lamp.at != at || lamp.range != range || lamp.solids != solids {
            *lamp = Lamp {
                at,
                range,
                solids,
                lit: HashMap::new(),
            };
        }
    }

    /// The solids that can come between a still thing and a lamp. What moves
    /// always counts.
    pub(super) fn between(
        &mut self,
        space: &Volume,
        lamp: u32,
        lit: (u32, &Boxed),
        solids: &HashMap<u32, Boxed>,
        lift: f64,
    ) -> Bits {
        let Some(lamp) = self.lamps.get_mut(&lamp) else {
            return [0; 4];
        };
        if let Some(bits) = lamp.lit.get(&lit.0) {
            return *bits;
        }
        self.fresh += 1;
        let mut bits = [0; 4];
        let near = lamp.range.is_infinite() || {
            let out = Boxed {
                half: lit.1.half.map(|h| h + lift * (1.0 + h * h)),
                ..*lit.1
            };
            nearest(space, lamp.at, &out) <= lamp.range
        };
        if near {
            for (n, (number, still)) in lamp.solids.iter().enumerate() {
                if !still || (solids.get(number)).is_none_or(|s| can_stop(lamp.at, lit.1, s, lift))
                {
                    bits[n / 32] |= 1 << (n % 32);
                }
            }
        }
        lamp.lit.insert(lit.0, bits);
        bits
    }

    pub(super) fn every(count: usize) -> Bits {
        std::array::from_fn(|n| match count.saturating_sub(n * 32) {
            0 => 0,
            left if left >= 32 => u32::MAX,
            left => (1 << left) - 1,
        })
    }
}

/// No more than how far the nearest of a box is from a place.
fn nearest(space: &Volume, at: V4, it: &Boxed) -> f64 {
    let size = (it.corners(0.0, &Pose::MIDDLE).iter())
        .map(|c| space.distance(it.pose.at(), space.settle(*c)))
        .fold(0.0, f64::max);
    space.distance(it.pose.at(), at) - size
}

#[cfg(test)]
mod tests {
    use super::*;
    use blockloom_core::curved::kernel::volume::{Ray, about, chain};

    /// Every solid a ray finds on the way from a lit spot to a lamp has its
    /// bit, and most that lie elsewhere have none.
    #[test]
    fn nothing_in_the_way_is_ever_left_out() {
        let mut seed = 7u64;
        let mut roll = move || {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) as f64 / (1u64 << 31) as f64
        };
        for space in [Volume::flat(), Volume::hyperbolic(6.0), Volume::sphere(9.0)] {
            let (mut kept, mut all, mut stops) = (0, 0, 0);
            for _ in 0..30_000 {
                let put = |roll: &mut dyn FnMut() -> f64| {
                    let spread = |r: f64| (r - 0.5) * 12.0;
                    let turn = chain(
                        about([0.0, 1.0, 0.0], roll() * 6.0),
                        about([1.0, 0.0, 0.0], roll() * 6.0),
                    );
                    let pose = space.typed([spread(roll()), spread(roll()), spread(roll())], turn);
                    let look = match (roll() * 4.0) as u32 {
                        0 => Shape::ball(0.2 + roll()),
                        1 => Shape::capsule(0.1 + 0.4 * roll(), 1.2 + 2.0 * roll()),
                        _ => Shape::block([0.1 + 2.0 * roll(), 0.1 + roll(), 0.1 + 2.0 * roll()]),
                    };
                    (look, pose)
                };
                let (one, other, lamp) = (put(&mut roll), put(&mut roll), put(&mut roll).1.at());
                // The spot of `one` that the lamp sees.
                let aim = space.settle(one.1.of([roll() * 0.1, roll() * 0.1, roll() * 0.1, 1.0]));
                let Some(to) = space.carry([0.0, 0.0, 0.0, 1.0], lamp) else {
                    continue;
                };
                let way = space.log(space.back(&to).of(aim));
                let ray = Ray::of(&to, way.along.map(|v| v / way.distance.max(1e-9)));
                let met = |it: &(Shape, Pose)| {
                    (ray.meets(&space, &it.0, &it.1, way.distance).first()).map(|m| m.distance)
                };
                let Some(spot) = met(&one).filter(|d| *d > 0.0) else {
                    continue;
                };
                let stopped = met(&other).is_some_and(|d| d < spot - 1e-6);
                let can = can_stop(
                    lamp,
                    &Boxed::of(&space, &one.0, one.1),
                    &Boxed::of(&space, &other.0, other.1),
                    1e-3,
                );
                assert!(can || !stopped, "{space:?} {one:?} {other:?} {lamp:?}");
                all += 1;
                kept += usize::from(can);
                stops += usize::from(stopped);
            }
            println!("{space:?}: {stops} stop, {kept} kept, of {all}");
            assert!(stops > 50 && kept < all * 2 / 3, "{stops} {kept} {all}");
        }
    }

    #[test]
    fn rows_last_until_something_moves() {
        let space = Volume::hyperbolic(8.0);
        let look = Shape::block([1.0, 0.1, 1.0]);
        let at = |y: f64| space.go([0.0, y, 0.0]);
        let mut kept = Kept::default();
        let lamp = at(4.0).at();
        let frame = |kept: &mut Kept, high: f64| {
            kept.fresh = 0;
            let (a, _) = kept.stand("floor", &at(0.0), Some(look));
            let (b, still) = kept.stand("lid", &at(high), Some(look));
            let solids = HashMap::from([
                (a, Boxed::of(&space, &look, at(0.0))),
                (b, Boxed::of(&space, &look, at(high))),
            ]);
            kept.lamp(9, lamp, 10.0, vec![(b, still), (a, true)]);
            let row = kept.between(&space, 9, (a, &solids[&a]), &solids, 1e-3);
            (row[0], kept.fresh)
        };
        assert_eq!(frame(&mut kept, 2.0), (0b01, 1), "the lid, not the floor");
        assert_eq!(frame(&mut kept, 2.0), (0b01, 0));
        // Gone under the floor: counts while it may still be moving.
        assert_eq!(frame(&mut kept, -2.0), (0b01, 1));
        kept.now = REST;
        assert_eq!(frame(&mut kept, -2.0).0, 0);
        assert_eq!(Kept::every(33), [u32::MAX, 1, 0, 0]);
    }
}
