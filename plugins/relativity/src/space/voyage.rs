//! A trip under way: who is where, what each clock counts, what has reached
//! whom, and what was settled at each return.
//!
//! [`State`] is the record. It moves on by steps of the ship's own clock and
//! by [`Act`]s, and nothing about cameras, pictures or frames gets in. The
//! acts are kept with the step they came on, so a trip can be played again.

use super::body::Body;
use super::light::{path, strength};
use super::process::{Found, MOST_STARTS, Start};
use super::setup::{Moves, SHIP, Setup, Shape, Sight, Who};
use super::vector::{V3, v3};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const FORMAT: u32 = 1;
/// Acts kept for a replay.
pub const MOST_ACTS: usize = 20_000;
pub const MOST_FLIGHTS: usize = 32;
pub const MOST_LETTERS: usize = 32;
pub const MOST_MEETINGS: usize = 32;
const MOST_PULSES: i64 = 120;
/// The longest part of a step the ship goes without steering anew.
const LONGEST: f64 = 0.05;
/// Places on a falling body's track.
pub const MOST_TRACK: usize = 240;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Act {
    /// The length of the game's steps from here on.
    Step(f64),
    /// Burn along the ship's own ahead, right and up, each -1 to 1.
    Burn {
        push: [f64; 3],
        yaw: f64,
        pitch: f64,
    },
    /// Let go: no engine.
    Coast,
    /// Keep still here, or keep with the place it is at.
    Hold,
    /// Seconds of the ship's clock for each second of the game.
    Pace(f64),
    Take(usize),
    Send {
        from: Who,
        to: Who,
        text: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Drive {
    Coast,
    Hold,
    /// The direction and share of its thrust, on the map's axes.
    Burn(V3),
}

/// The ship's image of a place: what light that gets there now left with.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Seen {
    /// The shared time it left at.
    pub left: f64,
    /// What the place's clock read as it left.
    pub own: f64,
    /// How much quicker its color and its beat come than they left.
    pub shift: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub t: f64,
    pub x: V3,
    pub v: V3,
    pub own: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Flight {
    pub from: Who,
    pub to: Who,
    pub text: String,
    pub left: f64,
    pub at: V3,
    pub own: f64,
    /// Seconds of shared time it still had to go, at the last step.
    pub to_go: f64,
}

/// A message that came.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Letter {
    pub from: Who,
    pub to: Who,
    pub text: String,
    /// What the sender's clock read, and the receiver's as it came.
    pub sent: f64,
    pub came: f64,
}

/// What a trip has added up to since the ship left a place.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Trip {
    pub ship_from: f64,
    pub place_from: f64,
    /// What the ship's clock missed by being deep, and by moving, next to
    /// what the place's own missed in the same time.
    pub depth: f64,
    pub speed: f64,
    /// Own seconds spent holding, burning and falling, and what the clock
    /// missed during each.
    pub spent: [f64; 3],
    pub missed: [f64; 3],
    /// The nearest it came to the hole, and its top speed over a signal's.
    pub nearest: f64,
    pub fastest: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Meeting {
    pub place: usize,
    pub ship: f64,
    pub place_own: f64,
    pub trip: Trip,
}

impl Meeting {
    pub fn ship_counted(&self) -> f64 {
        self.ship - self.trip.ship_from
    }

    pub fn place_counted(&self) -> f64 {
        self.place_own - self.trip.place_from
    }

    /// How much more the place's clock counted.
    pub fn gap(&self) -> f64 {
        self.place_counted() - self.ship_counted()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Over {
    Horizon,
    Edge,
}

impl Over {
    pub fn word(self) -> &'static str {
        match self {
            Over::Horizon => "horizon",
            Over::Edge => "edge",
        }
    }
}

/// What just happened, for the hats.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Left(usize),
    Met(usize),
    /// A process is at this stage: told while the ship is with it, and once
    /// for all it went through while the ship was away.
    Stage(usize, usize),
    Took(usize, f64),
    Came(Letter),
    Pulse(usize),
    Ended(Over),
    Refused(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct State {
    pub step: u64,
    pub t: f64,
    pub pace: f64,
    pub ship: Option<Body>,
    pub drive: Drive,
    /// Whether the engine is too weak for what Hold asks of it.
    pub weak: bool,
    /// How hard the crew is pressed.
    pub felt: f64,
    /// For places that fall, in the places' order.
    pub falls: Vec<Option<Body>>,
    pub tracks: Vec<Vec<Track>>,
    pub starts: Vec<Vec<Start>>,
    pub taken: Vec<f64>,
    /// The stage last told of each process.
    pub told: Vec<Option<usize>>,
    pub flights: Vec<Flight>,
    pub letters: Vec<Letter>,
    pub seen: Vec<Option<Seen>>,
    pub pulses: Vec<i64>,
    /// The trip since it left each place. `None` while it is there, or was
    /// never there.
    pub trips: Vec<Option<Trip>>,
    pub with: Vec<bool>,
    pub meetings: Vec<Meeting>,
    pub over: Option<Over>,
}

/// Where something is, how it goes and what its clock reads.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spot {
    pub x: V3,
    pub v: V3,
    pub own: f64,
}

/// The ship's ahead, right and up for a heading in degrees.
pub fn heading(yaw: f64, pitch: f64) -> [V3; 3] {
    let (sy, cy) = yaw.to_radians().sin_cos();
    let (sp, cp) = pitch.to_radians().sin_cos();
    let ahead = v3(-sy * cp, sp, -cy * cp);
    let right = v3(cy, 0.0, -sy);
    [ahead, right, right.cross(ahead)]
}

impl State {
    pub fn new(setup: &Setup) -> State {
        let ship = setup.ship.as_ref().map(|ship| Body {
            t: 0.0,
            x: ship.at,
            p: setup.launch(ship.at, ship.going),
            own: 0.0,
            lost_to_depth: 0.0,
            lost_to_speed: 0.0,
        });
        let falls: Vec<Option<Body>> = (setup.places.iter())
            .map(|place| match place.moves {
                Moves::Falls(going) => Some(Body {
                    t: 0.0,
                    x: place.at,
                    p: setup.launch(place.at, going),
                    own: 0.0,
                    lost_to_depth: 0.0,
                    lost_to_speed: 0.0,
                }),
                Moves::Set(_) => None,
            })
            .collect();
        let count = setup.places.len();
        let mut state = State {
            step: 0,
            t: 0.0,
            pace: setup.pace,
            ship,
            drive: Drive::Hold,
            weak: false,
            felt: 0.0,
            tracks: (falls.iter())
                .map(|f| f.iter().map(|b| track(setup, b)).collect())
                .collect(),
            falls,
            starts: vec![vec![Start { at: 0.0, from: 0.0 }]; setup.processes.len()],
            taken: vec![0.0; setup.processes.len()],
            told: vec![None; setup.processes.len()],
            flights: vec![],
            letters: vec![],
            seen: vec![None; count],
            pulses: vec![0; count],
            trips: vec![None; count],
            with: vec![false; count],
            meetings: vec![],
            over: None,
        };
        for place in 0..count {
            state.with[place] = state.is_with(setup, place);
            state.seen[place] = state.look(setup, place, None);
            state.pulses[place] = state.pulse(setup, place);
        }
        state
    }

    /// A ship that starts away from everything counts from the start.
    fn spot_of(&self, setup: &Setup, who: Who) -> Option<Spot> {
        if who == SHIP {
            let body = self.ship?;
            return Some(Spot {
                x: body.x,
                v: body.velocity(&setup.space),
                own: body.own,
            });
        }
        if let Some(body) = self.falls[who - 1] {
            // One that reached the horizon stays where its part of this ended.
            return Some(Spot {
                x: body.x,
                v: body.velocity(&setup.space),
                own: body.own,
            });
        }
        self.spot_at(setup, who - 1, self.t)
    }

    pub fn spot(&self, setup: &Setup, who: Who) -> Option<Spot> {
        self.spot_of(setup, who)
    }

    /// Where a place was at a shared time, as far as the record goes.
    pub fn spot_at(&self, setup: &Setup, place: usize, t: f64) -> Option<Spot> {
        let p = &setup.places[place];
        if t < -p.known {
            return None;
        }
        match p.moves {
            Moves::Set(course) => Some(Spot {
                x: course.place(t),
                v: course.velocity(t),
                own: course.own(t),
            }),
            Moves::Falls(_) => {
                let track = &self.tracks[place];
                if t < 0.0 {
                    // Held in place until the start.
                    let whole = track.first().is_some_and(|first| first.t == 0.0);
                    let rate = setup.space.rate(p.at, V3::ZERO)?;
                    return whole.then_some(Spot {
                        x: p.at,
                        v: V3::ZERO,
                        own: rate * t,
                    });
                }
                let after = track.partition_point(|k| k.t <= t);
                let before = track.get(after.checked_sub(1)?)?;
                let Some(next) = track.get(after) else {
                    return (t <= before.t + 1e-9).then_some(Spot {
                        x: before.x,
                        v: before.v,
                        own: before.own,
                    });
                };
                Some(between(before, next, t))
            }
        }
    }

    /// The oldest shared time a place is known at.
    fn oldest(&self, setup: &Setup, place: usize) -> f64 {
        match (setup.places[place].moves, self.tracks[place].first()) {
            (Moves::Falls(_), Some(first)) if first.t > 0.0 => first.t,
            _ => -setup.places[place].known,
        }
    }

    /// The light of a place that reaches `to` at `t`: `None` where the
    /// record doesn't go back to it, or none gets there.
    pub fn light_at(
        &self,
        setup: &Setup,
        place: usize,
        to: V3,
        t: f64,
        guess: Option<f64>,
    ) -> Option<(f64, Spot, super::light::Path)> {
        let space = &setup.space;
        let newest = match setup.places[place].moves {
            Moves::Falls(_) => self.tracks[place].last()?.t.min(t),
            Moves::Set(_) => t,
        };
        // How late light that left at `left` is; it rises with `left`.
        let late = |left: f64| {
            let spot = self.spot_at(setup, place, left)?;
            let way = path(space, spot.x, to)?;
            Some((left + way.takes - t, spot, way))
        };
        if let Moves::Set(course) = setup.places[place].moves
            && course.way == super::course::Way::Still
        {
            let way = path(space, course.from, to)?;
            let left = t - way.takes;
            return Some((left, self.spot_at(setup, place, left)?, way));
        }
        let (mut low, mut high) = (self.oldest(setup, place), newest);
        let (mut low_off, _, _) = late(low)?;
        if low_off > 0.0 {
            return None;
        }
        let mut high_off = late(high).map_or(f64::INFINITY, |(off, ..)| off);
        if high_off < 0.0 {
            // Older light than its last known moment is all there is.
            let (_, spot, way) = late(high)?;
            return Some((high, spot, way));
        }
        let mut at = guess.filter(|g| *g > low && *g < high).unwrap_or(high);
        for i in 0..80 {
            let Some((off, spot, way)) = late(at) else {
                (high, high_off) = (at, f64::INFINITY);
                at = (low + high) / 2.0;
                continue;
            };
            if off.abs() < 1e-9 || high - low < 1e-12 {
                return Some((at, spot, way));
            }
            if off < 0.0 {
                (low, low_off) = (at, off);
            } else {
                (high, high_off) = (at, off);
            }
            let line = low - low_off * (high - low) / (high_off - low_off);
            at = if high_off.is_finite() && i % 4 != 3 && line > low && line < high {
                line
            } else {
                (low + high) / 2.0
            };
        }
        late(at).map(|(_, spot, way)| (at, spot, way))
    }

    fn look(&self, setup: &Setup, place: usize, guess: Option<f64>) -> Option<Seen> {
        let ship = self.ship?;
        let (left, spot, way) = self.light_at(setup, place, ship.x, self.t, guess)?;
        let theirs = setup.space.momentum(spot.x, spot.v)?;
        Some(Seen {
            left,
            own: spot.own,
            shift: strength(&setup.space, ship.p, way.comes)
                / strength(&setup.space, theirs, way.leaves),
        })
    }

    /// Whether anything solid at another place stood in the way of this light,
    /// following it back from where it came.
    pub fn is_hidden(
        &self,
        setup: &Setup,
        place: usize,
        to: V3,
        way: &super::light::Path,
        takes: f64,
    ) -> bool {
        let space = &setup.space;
        let (mut x, mut p, mut ago) = (to, way.comes, 0.0);
        let rates = |x: V3, p: V3| {
            let along = p.unit().unwrap_or(V3::ZERO);
            (along * space.c + space.river(x), space.tide(x, p))
        };
        while ago < takes {
            let r = space.radius(x).min(takes * space.c);
            let h = (0.04 * r / space.c).clamp(takes * 1e-4, takes / 50.0);
            let h = h.min(takes - ago);
            let (k1, l1) = rates(x, p);
            let (k2, l2) = rates(x - k1 * (h / 2.0), p - l1 * (h / 2.0));
            let next = x - k2 * h;
            for sight in &setup.sights {
                if sight.on == place {
                    continue;
                }
                let Some(spot) = self.spot_at(setup, sight.on, self.t - ago - h / 2.0) else {
                    continue;
                };
                let at = spot.x + sight.offset;
                if blocks(sight, x - at, next - at) {
                    return true;
                }
            }
            (x, p) = (next, p - l2 * h);
            ago += h;
        }
        false
    }

    fn pulse(&self, setup: &Setup, place: usize) -> i64 {
        let every = setup.places[place].pulse;
        match self.seen[place] {
            Some(seen) if every > 0.0 => (seen.own / every).floor() as i64,
            _ => i64::MIN,
        }
    }

    /// How fast the ship goes past a place, as either measures it, over a
    /// signal's speed. Only means something where they are close.
    pub fn past(&self, setup: &Setup, place: usize) -> Option<f64> {
        let (ship, spot) = (self.ship?, self.spot_of(setup, place + 1)?);
        let (space, p) = (&setup.space, ship.p);
        let q = space.momentum(spot.x, spot.v)?;
        let stretch =
            (space.stretch(p) * space.stretch(q) - p.dot(q) / (space.c * space.c)).max(1.0);
        Some(((stretch - 1.0) * (stretch + 1.0)).sqrt() / stretch)
    }

    fn is_with(&self, setup: &Setup, place: usize) -> bool {
        let (Some(ship), Some(spot)) = (self.ship, self.spot_of(setup, place + 1)) else {
            return false;
        };
        if self.end_of(place + 1).is_some() {
            return false;
        }
        // A little more leave to drift off than to come.
        let give = if self.with[place] { 1.25 } else { 1.0 };
        (ship.x - spot.x).length() <= setup.reach * give
            && self
                .past(setup, place)
                .is_some_and(|v| v <= setup.slow * give)
    }

    /// When a place fell to the horizon, if it did.
    pub fn end_of(&self, who: Who) -> Option<f64> {
        let body = self.falls.get(who.checked_sub(1)?)?.as_ref()?;
        (body.t < self.t - 1e-6).then_some(body.t)
    }

    pub fn own(&self, setup: &Setup, who: Who) -> Option<f64> {
        self.spot_of(setup, who).map(|s| s.own)
    }

    pub fn found(&self, setup: &Setup, process: usize) -> Option<Found> {
        let p = &setup.processes[process];
        p.at(&self.starts[process], self.own(setup, p.on)?)
    }

    /// What a process had come to when the light the ship sees now left it.
    pub fn found_seen(&self, setup: &Setup, process: usize) -> Option<Found> {
        let p = &setup.processes[process];
        if p.on == SHIP {
            return self.found(setup, process);
        }
        let seen = self.seen[p.on - 1]?;
        let first = self.starts[process].first()?;
        // It stood at its start before the start.
        if seen.own < 0.0 && first.at == 0.0 {
            return Some(p.after(0.0));
        }
        p.at(&self.starts[process], seen.own)
    }

    fn is_here(&self, who: Who) -> bool {
        who == SHIP || self.with[who - 1]
    }

    fn burn(&self, setup: &Setup) -> (V3, bool) {
        let (Some(ship), Some(part)) = (self.ship, &setup.ship) else {
            return (V3::ZERO, false);
        };
        match self.drive {
            Drive::Coast => (V3::ZERO, false),
            Drive::Burn(push) => (push * part.thrust, false),
            Drive::Hold => {
                let space = &setup.space;
                // What it takes to go on as `like` does, from right here.
                let like = |t: f64| {
                    let near = (0..setup.places.len()).find(|p| self.with[*p]);
                    let v = near
                        .and_then(|p| self.spot_at(setup, p, t))
                        .map_or(V3::ZERO, |s| s.v);
                    space.momentum(ship.x, v)
                };
                let Some(aim) = like(self.t) else {
                    return (V3::ZERO, true);
                };
                let ahead = like(self.t + 1e-3).unwrap_or(aim);
                let force = (ahead - aim) * 1e3 - space.tide(ship.x, aim);
                let keep = match aim.unit() {
                    Some(along) => {
                        let lengthwise = along * force.dot(along);
                        lengthwise + (force - lengthwise) * space.stretch(aim)
                    }
                    None => force,
                };
                let spare = part.thrust - keep.length();
                if spare <= 0.0 {
                    let push = keep.unit().unwrap_or(V3::ZERO) * part.thrust;
                    return (push, true);
                }
                let mut mend = (aim - ship.p) * 6.0;
                if mend.length() > spare {
                    mend = mend * (spare / mend.length());
                }
                (keep + mend, false)
            }
        }
    }

    /// One step of the game.
    pub fn advance(&mut self, setup: &Setup, dt: f64, events: &mut Vec<Event>) {
        if self.over.is_some() {
            return;
        }
        self.step += 1;
        // A quick pace goes in parts, or Hold would steer too coarsely.
        let parts = (dt * self.pace / LONGEST - 1e-9).ceil().max(1.0);
        for _ in 0..parts as usize {
            self.go_on(setup, dt * self.pace / parts, events);
        }
    }

    fn go_on(&mut self, setup: &Setup, seconds: f64, events: &mut Vec<Event>) {
        if self.over.is_some() {
            return;
        }
        if seconds <= 0.0 {
            return;
        }
        let (burn, weak) = self.burn(setup);
        (self.weak, self.felt) = (weak, burn.length());
        let (before, was) = (self.ship, self.t);
        if let Some(ship) = &mut self.ship {
            let counted = ship.fly(&setup.space, seconds, burn);
            self.t = ship.t;
            if counted < seconds {
                self.over = Some(Over::Horizon);
            } else if (ship.x - setup.middle).length() > setup.edge {
                self.over = Some(Over::Edge);
            }
        } else {
            self.t += seconds;
        }
        for (place, fall) in self.falls.iter_mut().enumerate() {
            let Some(body) = fall else { continue };
            body.fall_to(&setup.space, self.t);
            let track = &mut self.tracks[place];
            let now = self::track(setup, body);
            let every = setup.keeps / MOST_TRACK as f64;
            // The newest is always there; the one before it only stays once
            // it is far enough from the one before that.
            let n = track.len();
            if n >= 2 && track[n - 1].t - track[n - 2].t < every {
                track.pop();
            }
            if track.last().is_none_or(|last| now.t > last.t) {
                track.push(now);
            }
            let old = self.t - setup.keeps;
            while track.len() > MOST_TRACK || track.get(1).is_some_and(|k| k.t < old) {
                track.remove(0);
            }
        }
        self.add_up(setup, before);
        for place in 0..setup.places.len() {
            let guess = self.seen[place].map(|s| s.left + seconds * s.shift);
            self.seen[place] = self.look(setup, place, guess);
            let pulse = self.pulse(setup, place);
            if pulse > self.pulses[place] {
                // More than one can come in a step, but never this many
                // unless it has just come into view.
                let new = pulse.saturating_sub(self.pulses[place]);
                if (1..=MOST_PULSES).contains(&new) {
                    events.extend((0..new).map(|_| Event::Pulse(place)));
                }
                self.pulses[place] = pulse;
            }
        }
        self.deliver(setup, was, events);
        self.meet(setup, events);
        self.tell_stages(setup, events);
        if let Some(over) = self.over {
            events.push(Event::Ended(over));
        }
    }

    /// Adds this step to every trip under way.
    fn add_up(&mut self, setup: &Setup, before: Option<Body>) {
        let (Some(was), Some(now)) = (before, self.ship) else {
            return;
        };
        let space = &setup.space;
        let (depth, speed) = (
            now.lost_to_depth - was.lost_to_depth,
            now.lost_to_speed - was.lost_to_speed,
        );
        let kind = match self.drive {
            Drive::Hold => 0,
            Drive::Burn(_) => 1,
            Drive::Coast => 2,
        };
        let fastest = now.speed(space) / space.c;
        let nearest = space.radius(now.x);
        for (place, trip) in self.trips.iter_mut().enumerate() {
            let Some(trip) = trip else { continue };
            // The place's clock misses some too.
            let (deep, quick) = match setup.places[place].moves {
                Moves::Set(course) => {
                    let still = space.still_rate(space.radius(course.from));
                    let long = now.t - was.t;
                    (long * (1.0 - still), long * (still - course.rate))
                }
                Moves::Falls(_) => (0.0, 0.0),
            };
            trip.depth += depth - deep;
            trip.speed += speed - quick;
            trip.spent[kind] += now.own - was.own;
            trip.missed[kind] += depth + speed;
            trip.fastest = trip.fastest.max(fastest);
            trip.nearest = trip.nearest.min(nearest);
        }
    }

    fn deliver(&mut self, setup: &Setup, was: f64, events: &mut Vec<Event>) {
        let mut left = Vec::new();
        for mut flight in std::mem::take(&mut self.flights) {
            let Some(to) = self.spot_of(setup, flight.to) else {
                left.push(flight);
                continue;
            };
            let way = path(&setup.space, flight.at, to.x);
            let came = way.map(|way| flight.left + way.takes);
            if self
                .end_of(flight.to)
                .is_some_and(|end| came.is_none_or(|came| came > end))
            {
                // It went in before this could reach it.
                continue;
            }
            let Some(came) = came else {
                left.push(flight);
                continue;
            };
            let to_go = came - self.t;
            if to_go > 0.0 {
                flight.to_go = to_go;
                left.push(flight);
                continue;
            }
            // Within this step: where between its two ends.
            let over = -to_go / (flight.to_go - to_go).max(1e-300);
            let rate = setup.space.rate(to.x, to.v).unwrap_or(1.0);
            let letter = Letter {
                from: flight.from,
                to: flight.to,
                text: flight.text,
                sent: flight.own,
                came: to.own - over.min(1.0) * (self.t - was) * rate,
            };
            self.letters.push(letter.clone());
            if self.letters.len() > MOST_LETTERS {
                self.letters.remove(0);
            }
            events.push(Event::Came(letter));
        }
        self.flights = left;
    }

    fn meet(&mut self, setup: &Setup, events: &mut Vec<Event>) {
        for place in 0..setup.places.len() {
            let here = self.over.is_none() && self.is_with(setup, place);
            if here == self.with[place] {
                continue;
            }
            self.with[place] = here;
            let (Some(ship), Some(own)) = (self.ship, self.own(setup, place + 1)) else {
                continue;
            };
            if here {
                // Somewhere it never left from has nothing to compare.
                if let Some(trip) = self.trips[place].take() {
                    self.meetings.push(Meeting {
                        place,
                        ship: ship.own,
                        place_own: own,
                        trip,
                    });
                    if self.meetings.len() > MOST_MEETINGS {
                        self.meetings.remove(0);
                    }
                }
                events.push(Event::Met(place));
            } else {
                self.trips[place] = Some(Trip {
                    ship_from: ship.own,
                    place_from: own,
                    nearest: setup.space.radius(ship.x).min(1e300),
                    ..Trip::default()
                });
                events.push(Event::Left(place));
            }
        }
    }

    pub fn tell_stages(&mut self, setup: &Setup, events: &mut Vec<Event>) {
        for (i, process) in setup.processes.iter().enumerate() {
            if !self.is_here(process.on) {
                continue;
            }
            let Some(found) = self.found(setup, i) else {
                continue;
            };
            if self.told[i] != Some(found.stage) {
                self.told[i] = Some(found.stage);
                events.push(Event::Stage(i, found.stage));
            }
        }
    }

    pub fn act(&mut self, setup: &Setup, act: &Act, events: &mut Vec<Event>) {
        if self.over.is_some() {
            events.push(Event::Refused(
                "The trip has ended: start it again or open a save".into(),
            ));
            return;
        }
        match act {
            Act::Step(_) => {}
            Act::Pace(pace) => self.pace = *pace,
            Act::Coast => self.drive = Drive::Coast,
            Act::Hold => self.drive = Drive::Hold,
            Act::Burn { push, yaw, pitch } => {
                let [ahead, right, up] = heading(*yaw, *pitch);
                let mut way = ahead * push[0] + right * push[1] + up * push[2];
                if way.length() > 1.0 {
                    way = way.unit().unwrap_or(V3::ZERO);
                }
                self.drive = if way == V3::ZERO {
                    Drive::Coast
                } else {
                    Drive::Burn(way)
                };
            }
            Act::Take(process) => self.take(setup, *process, events),
            Act::Send { from, to, text } => self.send(setup, *from, *to, text, events),
        }
    }

    fn take(&mut self, setup: &Setup, i: usize, events: &mut Vec<Event>) {
        let process = &setup.processes[i];
        if !self.is_here(process.on) {
            events.push(Event::Refused(format!(
                "{} is at {}: go there first, seeing it from here isn't being there",
                process.name,
                setup.who(process.on)
            )));
            return;
        }
        let Some(own) = self.own(setup, process.on) else {
            return;
        };
        match process.take(&self.starts[i], own) {
            Ok((got, start)) => {
                let starts = &mut self.starts[i];
                starts.push(start);
                if starts.len() > MOST_STARTS {
                    starts.remove(0);
                }
                self.taken[i] += got;
                events.push(Event::Took(i, got));
                self.tell_stages(setup, events);
            }
            Err(why) => events.push(Event::Refused(format!("{} {why}", process.name))),
        }
    }

    fn send(&mut self, setup: &Setup, from: Who, to: Who, text: &str, events: &mut Vec<Event>) {
        if self.flights.len() >= MOST_FLIGHTS {
            events.push(Event::Refused(format!(
                "{MOST_FLIGHTS} messages are on their way already: wait for one to come"
            )));
            return;
        }
        let Some(spot) = self.spot_of(setup, from) else {
            return;
        };
        if self.end_of(from).is_some() {
            events.push(Event::Refused(format!(
                "{} is past the horizon, and nothing it sends comes out: send from somewhere else",
                setup.who(from)
            )));
            return;
        }
        self.flights.push(Flight {
            from,
            to,
            text: text.chars().take(200).collect(),
            left: self.t,
            at: spot.x,
            own: spot.own,
            to_go: self
                .spot_of(setup, to)
                .and_then(|s| path(&setup.space, spot.x, s.x))
                .map_or(0.0, |way| way.takes),
        });
    }

    /// A short mark of every number the trip rests on.
    pub fn mark(&self) -> String {
        let text = serde_json::to_string(self).unwrap_or_default();
        let digest = Sha256::digest(text.as_bytes());
        digest[..8].iter().map(|b| format!("{b:02x}")).collect()
    }
}

/// Whether the line from `a` to `b`, from the middle of a thing, runs into it.
/// A ring is mostly hole and lets light by.
fn blocks(sight: &Sight, a: V3, b: V3) -> bool {
    let part = |i: usize| 2.0 / sight.size.0[i];
    let scaled = |v: V3| v3(v.0[0] * part(0), v.0[1] * part(1), v.0[2] * part(2));
    let (a, b) = (scaled(a), scaled(b));
    let way = b - a;
    match sight.shape {
        Shape::Ring => false,
        Shape::Ball => {
            let s = (-a.dot(way) / way.dot(way).max(1e-300)).clamp(0.0, 1.0);
            (a + way * s).length() < 1.0
        }
        Shape::Box => {
            let (mut low, mut high) = (0.0f64, 1.0f64);
            for i in 0..3 {
                let (from, go) = (a.0[i], way.0[i]);
                if go.abs() < 1e-12 {
                    if from.abs() >= 1.0 {
                        return false;
                    }
                    continue;
                }
                let (p, q) = ((-1.0 - from) / go, (1.0 - from) / go);
                low = low.max(p.min(q));
                high = high.min(p.max(q));
            }
            low < high
        }
    }
}

fn track(setup: &Setup, body: &Body) -> Track {
    Track {
        t: body.t,
        x: body.x,
        v: body.velocity(&setup.space),
        own: body.own,
    }
}

/// Between two places on a track, along the curve that fits both speeds.
fn between(a: &Track, b: &Track, t: f64) -> Spot {
    let long = b.t - a.t;
    let s = ((t - a.t) / long).clamp(0.0, 1.0);
    let (s2, s3) = (s * s, s * s * s);
    let x = a.x * (2.0 * s3 - 3.0 * s2 + 1.0)
        + a.v * ((s3 - 2.0 * s2 + s) * long)
        + b.x * (3.0 * s2 - 2.0 * s3)
        + b.v * ((s3 - s2) * long);
    Spot {
        x,
        v: a.v * (1.0 - s) + b.v * s,
        own: a.own * (1.0 - s) + b.own * s,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Save {
    pub format: u32,
    pub setup: String,
    pub state: State,
    /// What was done and on which step, for a replay. `None` once there was
    /// too much of it.
    pub acts: Option<Vec<(u64, Act)>>,
    pub step: f64,
    pub mark: String,
}

/// A trip with what was done on it.
#[derive(Debug, Clone, PartialEq)]
pub struct Voyage {
    pub state: State,
    pub acts: Option<Vec<(u64, Act)>>,
    step: f64,
}

impl Voyage {
    pub fn new(setup: &Setup) -> Voyage {
        Voyage {
            state: State::new(setup),
            acts: Some(vec![]),
            step: 0.0,
        }
    }

    fn keep(&mut self, act: Act) {
        if let Some(acts) = &mut self.acts {
            if acts.len() >= MOST_ACTS {
                self.acts = None;
            } else {
                acts.push((self.state.step, act));
            }
        }
    }

    pub fn act(&mut self, setup: &Setup, act: Act, events: &mut Vec<Event>) {
        // Holding one direction is one act, however many steps say so.
        let before = self.state.drive;
        self.state.act(setup, &act, events);
        let steers = matches!(act, Act::Coast | Act::Hold | Act::Burn { .. });
        if !(steers && self.state.drive == before) && self.state.over.is_none() {
            self.keep(act);
        }
    }

    pub fn advance(&mut self, setup: &Setup, dt: f64, events: &mut Vec<Event>) {
        if !(dt.is_finite() && dt > 0.0) || self.state.over.is_some() {
            return;
        }
        let dt = dt.min(0.25);
        if dt != self.step {
            self.step = dt;
            self.keep(Act::Step(dt));
        }
        self.state.advance(setup, dt, events);
    }

    pub fn save(&self, setup: &Setup) -> Save {
        Save {
            format: FORMAT,
            setup: setup.digest.clone(),
            state: self.state.clone(),
            acts: self.acts.clone(),
            step: self.step,
            mark: self.state.mark(),
        }
    }

    pub fn open(setup: &Setup, save: Save) -> Result<Voyage, String> {
        if save.format != FORMAT || save.setup != setup.digest {
            return Err("This save is of another setup: start again".into());
        }
        let state = &save.state;
        let (places, processes) = (setup.places.len(), setup.processes.len());
        let fits = state.ship.is_some() == setup.ship.is_some()
            && [
                state.falls.len(),
                state.tracks.len(),
                state.seen.len(),
                state.pulses.len(),
                state.trips.len(),
                state.with.len(),
            ] == [places; 6]
            && [state.starts.len(), state.taken.len(), state.told.len()] == [processes; 3]
            && state.starts.iter().all(|s| !s.is_empty())
            && (state.flights.iter()).all(|f| f.from <= places && f.to <= places)
            && (state.letters.iter()).all(|l| l.from <= places && l.to <= places)
            && state.meetings.iter().all(|m| m.place < places);
        if !fits || state.mark() != save.mark {
            return Err("This save is damaged: start again".into());
        }
        Ok(Voyage {
            state: save.state,
            acts: save.acts,
            step: save.step,
        })
    }
}

/// A trip played again from its acts. It changes nothing of the trip.
#[derive(Debug, Clone, PartialEq)]
pub struct Replay {
    pub state: State,
    next: usize,
    step: f64,
    pub end: u64,
}

impl Replay {
    pub fn new(setup: &Setup, voyage: &Voyage) -> Option<Replay> {
        voyage.acts.as_ref()?;
        Some(Replay {
            state: State::new(setup),
            next: 0,
            step: 0.0,
            end: voyage.state.step,
        })
    }

    pub fn is_over(&self) -> bool {
        self.state.step >= self.end
    }

    /// Goes on by one of the trip's own steps, silently.
    pub fn advance(&mut self, setup: &Setup, voyage: &Voyage) {
        let Some(acts) = &voyage.acts else { return };
        let mut unheard = Vec::new();
        while let Some((_, act)) = acts.get(self.next).filter(|(s, _)| *s <= self.state.step) {
            if let Act::Step(dt) = act {
                self.step = *dt;
            }
            self.state.act(setup, act, &mut unheard);
            self.next += 1;
        }
        if !self.is_over() {
            self.state.advance(setup, self.step, &mut unheard);
        }
    }
}

/// Why two clocks that parted disagree, from the way that was flown.
pub fn explain(setup: &Setup, meeting: &Meeting) -> String {
    let (ship, place) = (setup.who(SHIP), setup.who(meeting.place + 1));
    let trip = &meeting.trip;
    let one = |n: f64| format!("{:.1}", if n.abs() < 0.05 { 0.0 } else { n });
    let gap = meeting.gap();
    let mut text = format!(
        "{ship} counted {} s. {place} counted {} s.",
        one(meeting.ship_counted()),
        one(meeting.place_counted())
    );
    if gap.abs() < 0.05 {
        text.push_str(" They agree.");
        return text;
    }
    let (ahead, behind) = if gap > 0.0 {
        (place, ship)
    } else {
        (ship, place)
    };
    text.push_str(&format!(
        " {behind} missed {} s next to {ahead}.",
        one(gap.abs())
    ));
    if setup.space.hole.is_some() {
        text.push_str(&format!(
            " Being deeper made {} s of it, moving faster {} s.",
            one(trip.depth * gap.signum()),
            one(trip.speed * gap.signum())
        ));
    } else {
        text.push_str(" All of it came from moving.");
    }
    let names = ["holding still", "burning", "falling free"];
    let most = (0..3)
        .max_by(|a, b| trip.missed[*a].total_cmp(&trip.missed[*b]))
        .unwrap_or(0);
    text.push_str(&format!(
        " Most was missed while {}, {} s of the ship's own.",
        names[most],
        one(trip.spent[most])
    ));
    if let Some(h) = setup.space.hole {
        text.push_str(&format!(
            " The deepest point was {:.2} times the hole's size",
            trip.nearest / h.size
        ));
        text.push_str(&format!(
            " and the top speed {:.0}% of a signal's.",
            trip.fastest * 100.0
        ));
    } else {
        text.push_str(&format!(
            " The top speed was {:.0}% of a signal's.",
            trip.fastest * 100.0
        ));
    }
    text
}
