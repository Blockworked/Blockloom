//! What a camera is handed to draw: the observer, and every place with as
//! much of its past as its light still carries. Packed for
//! `package/kernels/space.wgsl`, which follows each pixel's light back.

use super::course::Way;
use super::process::{Kind, MOST_STAGES};
use super::river::Space;
use super::setup::{MOST_PLACES, MOST_SIGHTS, Moves, Setup, Shape};
use super::vector::V3;
use super::voyage::State;

pub const KERNEL: &str = "space";
pub const GROUP: u32 = 8;
const PLACE_ROWS: usize = 4;
const SIGHT_ROWS: usize = 21;
const SIGHTS: usize = 8 + MOST_PLACES * PLACE_ROWS;
const REST: usize = SIGHTS + MOST_SIGHTS * SIGHT_ROWS;
/// Pieces of each process's past that are drawn.
const MOST_PIECES: usize = 40;
/// Places on each track that are drawn.
const DRAWN_TRACK: usize = 60;
/// Rows the scene takes at most.
pub const ROWS: usize =
    REST + super::setup::MOST_PROCESSES * MOST_PIECES + MOST_PLACES * 2 * (DRAWN_TRACK + 2);

/// Who looks, and which way.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Eye {
    pub x: V3,
    /// Momentum for each unit of mass, as the river's own see it.
    pub p: V3,
    pub forward: V3,
    pub up: V3,
    /// Degrees from the bottom to the top.
    pub fov: f64,
    pub width: u32,
    pub height: u32,
}

/// What the kernel answers: the picture, or a number for a test.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Picture = 0,
    /// Which way the light came from, x and y.
    Way = 1,
    /// Its z, and what it hit: 0 the sky, 1 nothing, 2 and up a sight.
    WayAndHit = 2,
    /// The shift, and how long it took in hole sizes over the signal speed.
    ShiftAndTime = 3,
    /// The shift, and what the clock there read, next to now.
    ShiftAndClock = 4,
}

/// Lengths and seconds in the kernel's units.
pub fn units(space: &Space) -> (f64, f64) {
    let long = space.hole.map_or(1.0, |h| h.size);
    (long, long / space.c)
}

struct Rows(Vec<[f32; 4]>);

impl Rows {
    fn set(&mut self, row: usize, v: V3, w: f64) {
        self.0[row] = [v.0[0] as f32, v.0[1] as f32, v.0[2] as f32, w as f32];
    }

    fn put(&mut self, row: usize, v: [f64; 4]) {
        self.0[row] = v.map(|n| n as f32);
    }

    fn push(&mut self, v: V3, w: f64) {
        self.0.push([0.0; 4]);
        self.set(self.0.len() - 1, v, w);
    }
}

/// The kernel's `scene`. `near` says of each place whether its things are
/// there as actors, so they aren't drawn twice.
pub fn pack(setup: &Setup, state: &State, eye: &Eye, near: &[bool], answer: Answer) -> Vec<f32> {
    let space = &setup.space;
    let (long, second) = units(space);
    // Round the hole's middle, or round the eye, so small numbers stay exact.
    let origin = space.hole.map_or(eye.x, |h| h.at);
    let at = |x: V3| (x - origin) * (1.0 / long);
    let forward = eye.forward.unit().unwrap_or(V3([0.0, 0.0, -1.0]));
    let right = forward.cross(eye.up).unit();
    let right = right.unwrap_or_else(|| forward.square());
    let up = right.cross(forward);
    let high = (eye.fov.to_radians() / 2.0).tan();
    let wide = high * f64::from(eye.width) / f64::from(eye.height);
    let count = setup.places.len();

    let mut rows = Rows(vec![[0.0; 4]; REST]);
    rows.set(0, at(eye.x), 0.0);
    rows.set(1, right * wide, answer as u32 as f64);
    rows.set(2, up * high, 0.0);
    rows.set(3, forward, 0.0);
    rows.set(4, eye.p * (1.0 / space.c), space.stretch(eye.p));
    let mut farthest = 0.0f64;

    let mut bounds = vec![0.0f64; count];
    for sight in &setup.sights {
        let spots = sight.spots.iter().map(|s| s.length()).fold(0.0, f64::max);
        let reach = sight.offset.length() + spots + sight.size.length() / 2.0;
        bounds[sight.on] = bounds[sight.on].max(reach);
    }
    for (i, place) in setup.places.iter().enumerate() {
        let base = 8 + i * PLACE_ROWS;
        let bound = bounds[i] / long;
        let known = (state.t + place.known) / second;
        match place.moves {
            Moves::Set(course) => {
                match course.way {
                    Way::Still => rows.set(base, at(course.from), 0.0),
                    Way::Round {
                        middle,
                        axle,
                        period,
                    } => {
                        rows.set(base, at(middle), 1.0);
                        let quick = std::f64::consts::TAU / period * second;
                        rows.set(base + 1, axle, quick);
                    }
                }
                let arm = match course.way {
                    Way::Round { middle, .. } => (course.place(state.t) - middle) * (1.0 / long),
                    Way::Still => V3::ZERO,
                };
                rows.set(base + 2, arm, bound);
                rows.put(base + 3, [course.rate * second, known, 0.0, 0.0]);
                farthest = farthest.max(at(course.from).length() + bound);
            }
            Moves::Falls(_) => {
                let track = &state.tracks[i];
                let Some(last) = track.last() else { continue };
                let first = rows.0.len();
                // The newest in full, and evenly fewer of the older ones.
                let every = track.len().div_ceil(DRAWN_TRACK).max(1);
                let skip = (track.len() - 1) % every;
                let mut drawn = 0;
                for k in track.iter().skip(skip).step_by(every) {
                    rows.push(at(k.x), (k.t - state.t) / second);
                    rows.push(k.v * (1.0 / space.c), k.own - last.own);
                    drawn += 1;
                    farthest = farthest.max(at(k.x).length() + bound);
                }
                if drawn == 1 {
                    // Two of the one there is, so there is a piece to be on.
                    rows.push(at(last.x), (last.t - state.t) / second + 1e-3);
                    rows.push(V3::ZERO, 0.0);
                    drawn += 1;
                }
                let held = track[0].t == 0.0;
                let oldest = if held {
                    known
                } else {
                    (state.t - track[skip].t) / second
                };
                let rate = space.rate(place.at, V3::ZERO).unwrap_or(1.0);
                rows.set(base, V3::ZERO, 2.0);
                rows.set(base + 2, V3::ZERO, bound);
                rows.put(
                    base + 3,
                    [rate * second, oldest, first as f64, f64::from(drawn)],
                );
            }
        }
    }

    // Each process's past, once, for all that follow it.
    let mut pieces = Vec::with_capacity(setup.processes.len());
    for (i, process) in setup.processes.iter().enumerate() {
        let first = rows.0.len();
        if process.on > 0
            && setup.sights.iter().any(|s| s.follows == Some(i))
            && let Some(now) = state.own(setup, process.on)
        {
            // At its start, and before it, it stood as it started.
            let starts = &state.starts[i];
            let whole = starts[0].at == 0.0;
            let past = setup.edge * 4.0 / space.c + setup.places[process.on - 1].known;
            let from = (now - past).max(starts[0].at);
            let list = process.pieces(starts, from, now, MOST_PIECES - 1);
            if whole && list.first().is_some_and(|p| p.from <= 0.0) {
                rows.push(V3([-1e9, list[0].value, 0.0]), list[0].share);
            }
            for piece in list {
                rows.push(
                    V3([piece.from - now, piece.value, piece.slope]),
                    piece.share,
                );
            }
        }
        pieces.push((first, rows.0.len() - first));
    }

    for (n, sight) in setup.sights.iter().enumerate() {
        let base = SIGHTS + n * SIGHT_ROWS;
        rows.set(base, sight.offset * (1.0 / long), sight.on as f64);
        let shape = match sight.shape {
            Shape::Ball => 0,
            Shape::Box => 1,
            Shape::Ring => 2,
        };
        let kind = shape + 4 * sight.axis + 16 * usize::from(sight.stripes);
        rows.set(base + 1, sight.size * (0.5 / long), kind as f64);
        let [r, g, b] = sight.color.map(f64::from);
        rows.put(base + 2, [r, g, b, sight.glow]);
        let own = state.own(setup, sight.on + 1).unwrap_or(0.0);
        let phase = if sight.blink > 0.0 {
            own.rem_euclid(sight.blink)
        } else {
            0.0
        };
        let here = sight.swaps && near.get(sight.on) == Some(&true);
        rows.put(
            base + 3,
            [sight.blink, sight.lit, phase, f64::from(u8::from(here))],
        );
        if let Some(process) = sight.follows {
            let (first, count) = pieces[process];
            let stages = setup.processes[process].stage_count();
            // 1 to grow with the value, 2 to go by each piece's own share.
            let steps = matches!(setup.processes[process].kind, Kind::Drains | Kind::Makes);
            let grows = f64::from(u8::from(sight.grows)) * if steps { 2.0 } else { 1.0 };
            rows.put(base + 4, [first as f64, count as f64, grows, stages as f64]);
        }
        for i in 0..MOST_STAGES {
            if let Some([r, g, b]) = sight.colors.get(i).map(|c| c.map(f64::from)) {
                rows.put(base + 5 + i, [r, g, b, 1.0]);
            }
            if let Some(spot) = sight.spots.get(i) {
                rows.set(base + 13 + i, *spot * (1.0 / long), 1.0);
            }
        }
    }

    let size = if space.hole.is_some() { 1.0 } else { 0.0 };
    let look = &setup.look;
    rows.put(
        5,
        [size, farthest, look.stars, f64::from(u8::from(look.grid))],
    );
    rows.put(
        6,
        [
            f64::from(eye.width),
            f64::from(eye.height),
            count as f64,
            setup.sights.len() as f64,
        ],
    );
    let even = f64::from(u8::from(look.even));
    rows.put(7, [f64::from(look.seed), even, second, 0.0]);
    debug_assert!(rows.0.len() <= ROWS, "{}", rows.0.len());
    rows.0.into_iter().flatten().collect()
}
