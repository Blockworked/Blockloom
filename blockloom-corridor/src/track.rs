//! The distance table: where the corridor is at so many metres along it, and
//! how far along it a place is. Everything that measures a corridor asks this,
//! so a cart, a lamp post, a texture and a route all mean the same metre.

use crate::check::Reach;
use crate::compile::Ring;
use crate::frame::Frame;
use crate::profile::{Flow, Lane};
use glam::DVec3;
use std::io::Read;

/// What a distance past either end means.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Ends {
    /// The end itself, or on round if the corridor is closed.
    #[default]
    Usual,
    /// Always the nearest end.
    Clamp,
    /// Nowhere, unless the corridor is closed.
    Open,
}

/// A place on a corridor, in the corridor's own frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    pub along: f64,
    pub place: DVec3,
    pub forward: DVec3,
    pub right: DVec3,
    pub up: DVec3,
    /// How many times as wide as drawn the profile is here.
    pub width: f64,
}

impl Pose {
    /// Moved `right` and `up` across the profile.
    pub fn beside(&self, right: f64, up: f64) -> DVec3 {
        self.place + self.right * right + self.up * up
    }

    /// The turn that faces -Z along the corridor with +Y up, as
    /// `[x, y, z, w]`.
    pub fn turn(&self) -> [f64; 4] {
        let axes = glam::DMat3::from_cols(self.right, self.up, -self.forward);
        glam::DQuat::from_mat3(&axes).normalize().to_array()
    }

    /// Degrees about up, 0 facing -Z, as an actor's turn is.
    pub fn heading(&self) -> f64 {
        libm::atan2(-self.forward.x, -self.forward.z).to_degrees()
    }

    /// Degrees above level.
    pub fn slope(&self) -> f64 {
        libm::asin(self.forward.y.clamp(-1.0, 1.0)).to_degrees()
    }
}

/// The place on a corridor nearest to somewhere.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Near {
    pub along: f64,
    /// Metres to the right of the path, and above it.
    pub right: f64,
    pub above: f64,
    /// Straight to the path.
    pub distance: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Stop {
    along: f64,
    place: DVec3,
    frame: Frame,
    width: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    stops: Vec<Stop>,
    closed: bool,
    lanes: Vec<Lane>,
    /// The profile's box at its own width: right and up.
    lo: [f64; 2],
    hi: [f64; 2],
    /// Boxes over runs of pieces, for finding the nearest one fast.
    tree: Vec<(DVec3, DVec3)>,
}

const MAGIC: &[u8; 8] = b"BLTRACK1";

impl Track {
    pub(crate) fn new(rings: &[Ring], closed: bool, lanes: Vec<Lane>, reach: Reach) -> Self {
        let stops = rings
            .iter()
            .map(|r| Stop {
                along: r.along,
                place: r.place,
                frame: r.frame,
                width: r.width,
            })
            .collect();
        Self::built(stops, closed, lanes, reach.lo, reach.hi)
    }

    fn built(stops: Vec<Stop>, closed: bool, lanes: Vec<Lane>, lo: [f64; 2], hi: [f64; 2]) -> Self {
        let mut track = Self {
            stops,
            closed,
            lanes,
            lo,
            hi,
            tree: Vec::new(),
        };
        let pieces = track.pieces();
        let size = pieces.next_power_of_two();
        track.tree = vec![(DVec3::INFINITY, DVec3::NEG_INFINITY); size * 2];
        for i in 0..pieces {
            let (a, b) = (track.stops[i].place, track.stops[i + 1].place);
            track.tree[size + i] = (a.min(b), a.max(b));
        }
        for i in (1..size).rev() {
            let (a, b) = (track.tree[i * 2], track.tree[i * 2 + 1]);
            track.tree[i] = (a.0.min(b.0), a.1.max(b.1));
        }
        track
    }

    /// Metres from start to end.
    pub fn length(&self) -> f64 {
        self.stops[self.stops.len() - 1].along
    }

    pub fn is_closed(&self) -> bool {
        self.closed
    }

    pub fn lanes(&self) -> &[Lane] {
        &self.lanes
    }

    pub fn lane(&self, name: &str) -> Option<&Lane> {
        self.lanes
            .iter()
            .find(|l| l.name.eq_ignore_ascii_case(name))
    }

    /// The profile's box at its own width: `(right, up)` corners.
    pub fn section(&self) -> ([f64; 2], [f64; 2]) {
        (self.lo, self.hi)
    }

    pub fn pieces(&self) -> usize {
        self.stops.len() - 1
    }

    /// The widest the profile gets.
    pub fn widest(&self) -> f64 {
        self.stops.iter().map(|s| s.width).fold(0.0, f64::max)
    }

    /// Where each ring is, in metres along.
    pub fn rings(&self) -> impl Iterator<Item = f64> + '_ {
        self.stops.iter().map(|s| s.along)
    }

    /// Brings a distance onto the corridor.
    pub fn on(&self, along: f64, ends: Ends) -> Option<f64> {
        if !along.is_finite() {
            return None;
        }
        let long = self.length();
        if (0.0..=long).contains(&along) {
            return Some(along);
        }
        match ends {
            Ends::Usual | Ends::Open if self.closed => Some(along.rem_euclid(long)),
            Ends::Open => None,
            _ => Some(along.clamp(0.0, long)),
        }
    }

    /// The piece a distance is on. A ring belongs to the piece before it.
    fn piece(&self, along: f64) -> usize {
        self.stops[1..self.stops.len() - 1].partition_point(|s| s.along < along)
    }

    /// Where the corridor is `along` metres from its start.
    pub fn at(&self, along: f64, ends: Ends) -> Option<Pose> {
        let along = self.on(along, ends)?;
        let i = self.piece(along);
        let (a, b) = (&self.stops[i], &self.stops[i + 1]);
        let t = (along - a.along) / (b.along - a.along);
        let frame = Frame::between(&a.frame, &b.frame, t);
        Some(Pose {
            along,
            place: a.place * (1.0 - t) + b.place * t,
            forward: frame.forward,
            right: frame.right,
            up: frame.up,
            width: a.width * (1.0 - t) + b.width * t,
        })
    }

    fn beside(&self, i: usize, p: DVec3) -> (f64, f64) {
        let (a, b) = (&self.stops[i], &self.stops[i + 1]);
        let d = b.place - a.place;
        let t = ((p - a.place).dot(d) / d.length_squared()).clamp(0.0, 1.0);
        let gap = (p - (a.place + d * t)).length();
        (a.along + (b.along - a.along) * t, gap)
    }

    /// The nearest place on the path to `p`. Of two as near, the one that
    /// comes first.
    pub fn nearest(&self, p: DVec3) -> Near {
        self.search(p, &|_, _| true)
            .unwrap_or_else(|| self.near(0.0, f64::INFINITY, p))
    }

    /// The nearest place no more than `within` metres along from `around`,
    /// for something that already knows about where it is.
    pub fn nearest_around(&self, p: DVec3, around: f64, within: f64) -> Near {
        let long = self.length();
        let around = self.on(around, Ends::Usual).unwrap_or(0.0);
        let near = |a: f64, b: f64| {
            let reaches = |c: f64| a <= c + within && b >= c - within;
            reaches(around) || self.closed && (reaches(around - long) || reaches(around + long))
        };
        self.search(p, &near).unwrap_or_else(|| self.nearest(p))
    }

    fn near(&self, along: f64, distance: f64, p: DVec3) -> Near {
        let pose = self.at(along, Ends::Clamp).expect("a finite distance");
        let off = p - pose.place;
        Near {
            along,
            right: off.dot(pose.right),
            above: off.dot(pose.up),
            distance,
        }
    }

    fn search(&self, p: DVec3, want: &dyn Fn(f64, f64) -> bool) -> Option<Near> {
        if !p.is_finite() {
            return None;
        }
        let size = self.tree.len() / 2;
        let gap = |i: usize| {
            let (lo, hi) = self.tree[i];
            (lo - p).max(p - hi).max(DVec3::ZERO).length_squared()
        };
        let mut best: Option<(f64, f64)> = None;
        let mut stack = vec![(gap(1), 1usize)];
        while let Some((far, i)) = stack.pop() {
            if !far.is_finite() || best.is_some_and(|(b, _)| far > b * b) {
                continue;
            }
            if i >= size {
                let piece = i - size;
                if !want(self.stops[piece].along, self.stops[piece + 1].along) {
                    continue;
                }
                let (along, distance) = self.beside(piece, p);
                if best.is_none_or(|(b, s)| distance < b || distance == b && along < s) {
                    best = Some((distance, along));
                }
                continue;
            }
            let (l, r) = ((gap(i * 2), i * 2), (gap(i * 2 + 1), i * 2 + 1));
            // The nearer half is looked at first.
            if l.0 <= r.0 {
                stack.extend([r, l]);
            } else {
                stack.extend([l, r]);
            }
        }
        best.map(|(distance, along)| self.near(along, distance, p))
    }

    /// Where a straight look from `from` first meets the corridor: how far
    /// off, and how far along. Close enough to point at it with a mouse, as
    /// it goes by the box around the profile.
    pub fn hit(&self, from: DVec3, look: DVec3) -> Option<(f64, f64)> {
        let look = look.try_normalize()?;
        let mut best: Option<(f64, f64)> = None;
        for w in self.stops.windows(2) {
            let (a, b) = (&w[0], &w[1]);
            let long = b.along - a.along;
            let forward = (b.place - a.place) / long;
            let wide = a.width.max(b.width);
            let axes = [
                (a.frame.right, self.lo[0] * wide, self.hi[0] * wide),
                (a.frame.up, self.lo[1] - 0.01, self.hi[1] + 0.01),
                (forward, 0.0, long),
            ];
            let off = from - a.place;
            let (mut near, mut far) = (0.0f64, f64::INFINITY);
            for (axis, lo, hi) in axes {
                let (at, speed) = (off.dot(axis), look.dot(axis));
                if speed.abs() < 1e-12 {
                    if at < lo || at > hi {
                        far = -1.0;
                    }
                    continue;
                }
                let (s, t) = ((lo - at) / speed, (hi - at) / speed);
                near = near.max(s.min(t));
                far = far.min(s.max(t));
            }
            if near <= far && best.is_none_or(|(b, _)| near < b) {
                let along = (off + look * near).dot(forward).clamp(0.0, long);
                best = Some((near, a.along + along));
            }
        }
        best
    }

    /// Places along a lane, `every` metres at most and at both ends.
    pub fn along_lane(&self, lane: &Lane, every: f64) -> Vec<Pose> {
        let long = self.length();
        let count = ((long / every.max(0.05)).ceil() as usize).clamp(1, 1 << 20);
        let mut out: Vec<Pose> = (0..=count)
            .filter_map(|i| self.at(long * i as f64 / count as f64, Ends::Clamp))
            .map(|mut pose| {
                let [x, y] = lane.offset;
                pose.place = pose.beside(x as f64 * pose.width, y as f64);
                pose
            })
            .collect();
        if lane.flow == Flow::Back {
            out.reverse();
            for pose in &mut out {
                pose.forward = -pose.forward;
                pose.right = -pose.right;
            }
        }
        out
    }

    /// Straight pieces with their ends: place, right, up and width at each.
    pub(crate) fn each_piece(&self) -> impl Iterator<Item = (Pose, Pose)> + '_ {
        let pose = |s: &Stop| Pose {
            along: s.along,
            place: s.place,
            forward: s.frame.forward,
            right: s.frame.right,
            up: s.frame.up,
            width: s.width,
        };
        self.stops
            .windows(2)
            .map(move |w| (pose(&w[0]), pose(&w[1])))
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let lanes = serde_json::to_vec(&self.lanes).unwrap_or_default();
        let mut out = MAGIC.to_vec();
        out.extend(crate::METRIC_VERSION.to_le_bytes());
        out.extend((self.stops.len() as u32).to_le_bytes());
        out.extend(u32::from(self.closed).to_le_bytes());
        out.extend((lanes.len() as u32).to_le_bytes());
        out.extend(lanes);
        let mut put = |v: f64| out.extend(v.to_le_bytes());
        self.lo.iter().chain(&self.hi).for_each(|v| put(*v));
        for s in &self.stops {
            put(s.along);
            for v in [s.place, s.frame.forward, s.frame.right, s.frame.up] {
                v.to_array().into_iter().for_each(&mut put);
            }
            put(s.width);
        }
        out
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Track, String> {
        let damaged = || "the distance table is damaged".to_string();
        let mut at = bytes;
        let mut magic = [0u8; 8];
        at.read_exact(&mut magic).map_err(|_| damaged())?;
        if &magic != MAGIC {
            return Err("this is not a distance table".into());
        }
        let mut word = || -> Result<u32, String> {
            let mut b = [0u8; 4];
            at.read_exact(&mut b).map_err(|_| damaged())?;
            Ok(u32::from_le_bytes(b))
        };
        let (metric, count, closed, lanes) = (word()?, word()? as usize, word()?, word()? as usize);
        if metric != crate::METRIC_VERSION {
            return Err("the distance table is from another version of Blockloom".into());
        }
        if lanes > at.len() || !(2..=crate::compile::MAX_RINGS + 1).contains(&count) {
            return Err(damaged());
        }
        let (text, mut at) = at.split_at(lanes);
        let lanes: Vec<Lane> = serde_json::from_slice(text).map_err(|_| damaged())?;
        if at.len() != 32 + count * 14 * 8 {
            return Err(damaged());
        }
        let mut next = || {
            let (head, rest) = at.split_at(8);
            at = rest;
            f64::from_le_bytes(head.try_into().unwrap())
        };
        let mut four = [0.0; 4];
        four.iter_mut().for_each(|v| *v = next());
        let three = |next: &mut dyn FnMut() -> f64| DVec3::new(next(), next(), next());
        let stops: Vec<Stop> = (0..count)
            .map(|_| {
                let along = next();
                let (place, forward) = (three(&mut next), three(&mut next));
                let (right, up) = (three(&mut next), three(&mut next));
                Stop {
                    along,
                    place,
                    frame: Frame { forward, right, up },
                    width: next(),
                }
            })
            .collect();
        let sound = stops.windows(2).all(|w| w[1].along > w[0].along)
            && stops
                .iter()
                .all(|s| s.place.is_finite() && s.along.is_finite());
        if !sound {
            return Err(damaged());
        }
        let [a, b, c, d] = four;
        Ok(Self::built(stops, closed != 0, lanes, [a, b], [c, d]))
    }
}
