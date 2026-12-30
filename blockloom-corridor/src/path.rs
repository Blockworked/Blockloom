//! The authored line: knots with handles, joined by cubic Beziers.

use crate::compile::{Trouble, TroubleKind};
use crate::curve::Cubic;
use blockloom_schema_derive::Schema;
use glam::DVec3;
use serde::{Deserialize, Serialize};

/// Farthest a knot may be from the corridor's own origin. Past it a baked
/// position is coarser than a millimetre.
pub const REACH: f32 = 16_384.0;
pub const MAX_KNOTS: usize = 4096;

/// How a knot's handles are set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, Schema)]
pub enum KnotMode {
    /// Worked out from the knots either side, as close to an arc as it goes.
    #[default]
    Auto,
    /// Set by hand. The two stay in line, so the way through has no corner.
    Smooth,
}

/// What keeps a corridor the right way up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, Schema)]
pub enum Upright {
    /// Level from side to side except for its bank, as roads, rails and
    /// rivers are. It can't go straight up.
    #[default]
    Level,
    /// Carried along the path without twisting, as a pipe is. It may go any
    /// way, straight up too.
    Carried,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
#[serde(default)]
pub struct Knot {
    /// Its own number, kept for as long as the knot exists.
    #[schema(skip)]
    pub id: u32,
    /// Where it is, from the corridor's actor.
    #[schema(unit = "m")]
    pub at: [f32; 3],
    pub mode: KnotMode,
    /// The handle towards the knot before, from this one.
    #[schema(unit = "m", show_if = "mode = Smooth")]
    pub back: [f32; 3],
    /// The handle towards the next knot, from this one.
    #[schema(unit = "m", show_if = "mode = Smooth")]
    pub ahead: [f32; 3],
    /// How wide the profile is here: 1 as drawn, 2 twice as wide.
    #[schema(label = "Width ×", min = 0.01)]
    pub width: f32,
    /// Lean to the right, in degrees.
    #[schema(unit = "°")]
    pub bank: f32,
}

impl Default for Knot {
    fn default() -> Self {
        Self {
            id: 0,
            at: [0.0; 3],
            mode: KnotMode::Auto,
            back: [0.0; 3],
            ahead: [0.0; 3],
            width: 1.0,
            bank: 0.0,
        }
    }
}

impl Knot {
    pub fn at(at: [f32; 3]) -> Self {
        Self {
            at,
            ..Self::default()
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
#[serde(default)]
pub struct Path {
    pub knots: Vec<Knot>,
    /// Joins the last knot to the first.
    pub closed: bool,
    pub upright: Upright,
    /// Which way is up at the start of a carried path.
    #[schema(show_if = "upright = Carried")]
    pub up: [f32; 3],
}

impl Default for Path {
    fn default() -> Self {
        Self {
            knots: Vec::new(),
            closed: false,
            upright: Upright::Level,
            up: [0.0, 1.0, 0.0],
        }
    }
}

pub(crate) fn vec(v: [f32; 3]) -> DVec3 {
    DVec3::new(v[0] as f64, v[1] as f64, v[2] as f64)
}

pub(crate) fn arr(v: DVec3) -> [f32; 3] {
    [v.x as f32, v.y as f32, v.z as f32]
}

fn unit(v: DVec3) -> Option<DVec3> {
    let long = v.length();
    (long.is_finite() && long > 1e-9).then(|| v / long)
}

impl Path {
    /// A smooth path through places in order, as something that lays out
    /// roads or rivers by itself makes one.
    pub fn through(places: impl IntoIterator<Item = [f32; 3]>) -> Self {
        let mut path = Self::default();
        for at in places {
            path.push(Knot::at(at));
        }
        path
    }

    /// Adds a knot at the end under a number of its own.
    pub fn push(&mut self, knot: Knot) -> u32 {
        let id = self.fresh();
        self.knots.push(Knot { id, ..knot });
        id
    }

    fn fresh(&self) -> u32 {
        self.knots
            .iter()
            .map(|k| k.id)
            .max()
            .map_or(1, |id| id.saturating_add(1))
    }

    pub fn index(&self, id: u32) -> Option<usize> {
        self.knots.iter().position(|k| k.id == id)
    }

    /// Pieces between knots, the closing one too.
    pub fn segments(&self) -> usize {
        match self.knots.len() {
            0 | 1 => 0,
            n if self.closed => n,
            n => n - 1,
        }
    }

    /// Gives knots without a number of their own one, and brings numbers
    /// back into range.
    pub fn normalize(&mut self) {
        let mut seen = std::collections::BTreeSet::new();
        let mut next = self.fresh();
        for knot in &mut self.knots {
            if knot.id == 0 || !seen.insert(knot.id) {
                knot.id = next;
                seen.insert(next);
                next += 1;
            }
            for v in knot
                .at
                .iter_mut()
                .chain(&mut knot.back)
                .chain(&mut knot.ahead)
            {
                *v = if v.is_finite() {
                    v.clamp(-REACH, REACH)
                } else {
                    0.0
                };
            }
            knot.width = if knot.width.is_finite() {
                knot.width.clamp(0.01, 1000.0)
            } else {
                1.0
            };
            knot.bank = if knot.bank.is_finite() {
                knot.bank.clamp(-720.0, 720.0)
            } else {
                0.0
            };
        }
        if self.up.iter().any(|v| !v.is_finite()) || vec(self.up).length() < 1e-6 {
            self.up = [0.0, 1.0, 0.0];
        }
    }

    fn neighbours(&self, i: usize) -> (Option<usize>, Option<usize>) {
        let n = self.knots.len();
        let before = if i > 0 {
            Some(i - 1)
        } else {
            (self.closed && n > 2).then(|| n - 1)
        };
        let after = if i + 1 < n {
            Some(i + 1)
        } else {
            (self.closed && n > 2).then_some(0)
        };
        (before, after)
    }

    /// Which way the path goes through knot `i`, when its neighbours decide.
    fn through_direction(&self, i: usize) -> Option<DVec3> {
        let knot = &self.knots[i];
        if knot.mode == KnotMode::Smooth {
            return unit(vec(knot.ahead)).or_else(|| unit(-vec(knot.back)));
        }
        let (Some(before), Some(after)) = self.neighbours(i) else {
            return None;
        };
        let here = vec(knot.at);
        let (a, b) = (
            here - vec(self.knots[before].at),
            vec(self.knots[after].at) - here,
        );
        let (la, lb) = (a.length(), b.length());
        // The way a circle through the three goes.
        unit(a / la * (lb / (la + lb)) + b / lb * (la / (la + lb)))
    }

    /// Both handles of a knot as they stand, worked out where they are Auto.
    pub fn handles(&self, i: usize) -> ([f32; 3], [f32; 3]) {
        let (back, ahead) = self.handles64(i);
        (arr(back), arr(ahead))
    }

    fn handles64(&self, i: usize) -> (DVec3, DVec3) {
        let knot = &self.knots[i];
        if knot.mode == KnotMode::Smooth {
            return (vec(knot.back), vec(knot.ahead));
        }
        let here = vec(knot.at);
        let (before, after) = self.neighbours(i);
        // At a loose end the way in mirrors the way out of the next knot,
        // which is what an arc does.
        let end = |other: usize, out: f64| -> Option<DVec3> {
            let chord = unit(vec(self.knots[other].at) - here)? * out;
            let there = self.through_direction(other).unwrap_or(chord);
            unit(chord * (2.0 * there.dot(chord)) - there)
        };
        let way = match (before, after) {
            (Some(_), Some(_)) => self.through_direction(i),
            (None, Some(next)) => end(next, 1.0),
            (Some(last), None) => end(last, -1.0),
            (None, None) => None,
        }
        .unwrap_or(DVec3::ZERO);
        // The handle that makes an arc of a circle, for the angle it leaves at.
        let reach = |other: Option<usize>, out: f64| -> DVec3 {
            let Some(other) = other else {
                return DVec3::ZERO;
            };
            let chord = vec(self.knots[other].at) - here;
            let long = chord.length();
            if long <= 1e-9 {
                return DVec3::ZERO;
            }
            let cos = (way * out).dot(chord / long);
            way * (out * long * 2.0 / (3.0 * (1.0 + cos).max(0.5)))
        };
        (reach(before, -1.0), reach(after, 1.0))
    }

    /// The path as Beziers, one for each pair of knots.
    pub fn cubics(&self) -> Result<Vec<Cubic>, Trouble> {
        let knots = &self.knots;
        if knots.len() < 2 {
            return Err(Trouble::new(
                TroubleKind::Path,
                "The path has fewer than two knots: add another one",
            ));
        }
        if self.closed && knots.len() < 3 {
            return Err(Trouble::new(
                TroubleKind::Path,
                "A closed path needs three knots: add one, or open the path",
            ));
        }
        if knots.len() > MAX_KNOTS {
            return Err(Trouble::new(
                TroubleKind::Path,
                format!(
                    "The path has {} knots: keep it to {MAX_KNOTS}, or split it into several corridors",
                    knots.len()
                ),
            ));
        }
        for knot in knots {
            let numbers = knot.at.iter().chain(&knot.back).chain(&knot.ahead);
            if numbers.clone().any(|v| !v.is_finite() || v.abs() > REACH)
                || !knot.width.is_finite()
                || knot.width <= 0.0
                || !knot.bank.is_finite()
            {
                return Err(Trouble::new(
                    TroubleKind::Path,
                    format!(
                        "Knot {} has a number that can't be used: keep places within {REACH} m of the actor and the width above 0",
                        knot.id
                    ),
                )
                .knot(knot.id));
            }
            if knot.mode == KnotMode::Smooth {
                let (back, ahead) = (vec(knot.back), vec(knot.ahead));
                if let (Some(b), Some(a)) = (unit(back), unit(ahead))
                    && b.dot(a) > -0.9999
                {
                    return Err(Trouble::new(
                        TroubleKind::Corner,
                        format!("Knot {} makes a corner: line its two handles up, or end the corridor there and start another", knot.id),
                    )
                    .knot(knot.id));
                }
            }
        }
        let n = knots.len();
        let handles: Vec<_> = (0..n).map(|i| self.handles64(i)).collect();
        Ok((0..self.segments())
            .map(|i| {
                let j = (i + 1) % n;
                let (a, d) = (vec(knots[i].at), vec(knots[j].at));
                Cubic([a, a + handles[i].1, d + handles[j].0, d])
            })
            .collect())
    }

    /// Width and bank `t` of the way along a piece. Even in `t`, so a knot put
    /// in between changes neither.
    pub fn between(&self, segment: usize, t: f64) -> (f64, f64) {
        let (a, b) = (
            &self.knots[segment],
            &self.knots[(segment + 1) % self.knots.len()],
        );
        let mix = |p: f32, q: f32| p as f64 * (1.0 - t) + q as f64 * t;
        (mix(a.width, b.width), mix(a.bank, b.bank))
    }

    /// Puts a knot into a piece without moving the path: the knots either
    /// side keep the handles they had, now set by hand.
    pub fn insert(&mut self, segment: usize, t: f32) -> Option<u32> {
        let cubic = *self.cubics().ok()?.get(segment)?;
        let t = f64::from(t.clamp(0.001, 0.999));
        let (width, bank) = self.between(segment, t);
        let n = self.knots.len();
        let (i, j) = (segment, (segment + 1) % n);
        for k in [i, j] {
            let (back, ahead) = self.handles64(k);
            let knot = &mut self.knots[k];
            if knot.mode == KnotMode::Auto {
                // A loose end has no handle on its far side; mirror the one it has.
                let fill = |own: DVec3, other: DVec3| if own == DVec3::ZERO { -other } else { own };
                knot.back = arr(fill(back, ahead));
                knot.ahead = arr(fill(ahead, back));
                knot.mode = KnotMode::Smooth;
            }
        }
        let (near, far) = cubic.split(t);
        self.knots[i].ahead = arr(near.0[1] - near.0[0]);
        self.knots[j].back = arr(far.0[2] - far.0[3]);
        let at = near.0[3];
        let id = self.fresh();
        self.knots.insert(
            segment + 1,
            Knot {
                id,
                at: arr(at),
                mode: KnotMode::Smooth,
                back: arr(near.0[2] - at),
                ahead: arr(far.0[1] - at),
                width: width as f32,
                bank: bank as f32,
            },
        );
        Some(id)
    }

    /// The other way along the same line.
    pub fn reverse(&mut self) {
        self.knots.reverse();
        for knot in &mut self.knots {
            std::mem::swap(&mut knot.back, &mut knot.ahead);
            knot.bank = -knot.bank;
        }
    }

    /// Sets every knot `clearance` above the ground under it, where there is
    /// any. `ground` answers a height for a place in the path's own frame.
    pub fn drape(&mut self, clearance: f32, ground: impl Fn(f32, f32) -> Option<f32>) {
        for knot in &mut self.knots {
            if let Some(height) = ground(knot.at[0], knot.at[2]) {
                knot.at[1] = height + clearance;
            }
        }
    }
}
