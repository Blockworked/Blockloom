//! Where something is at every beat, and when light leaves it or finds it.
//!
//! Places here are in light beats: how long a signal takes to cover the
//! distance. So a signal goes one place a beat, and anything else goes slower.

use crate::exact::{Ratio, Span, TooFine};
use std::cmp::Ordering;

/// A moment and a place on the rail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Event {
    pub t: Ratio,
    pub x: Ratio,
}

impl Event {
    pub fn new(t: Ratio, x: Ratio) -> Event {
        Event { t, x }
    }
}

/// How two events stand to each other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Between {
    Same,
    /// A clock can get from one to the other.
    Clock {
        later: bool,
    },
    /// Only a signal can.
    Signal {
        later: bool,
    },
    /// Nothing can, so which came first is up to the chart.
    Apart,
}

pub fn between(from: Event, to: Event) -> Result<Between, TooFine> {
    let (dt, dx) = (to.t.minus(from.t)?, to.x.minus(from.x)?);
    let later = dt.sign() > 0;
    Ok(match dt.abs().cmp(&dx.abs()) {
        Ordering::Equal if dt.sign() == 0 => Between::Same,
        Ordering::Equal => Between::Signal { later },
        Ordering::Greater => Between::Clock { later },
        Ordering::Less => Between::Apart,
    })
}

/// One straight stretch of a journey.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Leg {
    pub from: Event,
    pub to: Event,
    /// Light beats covered each beat, between -1 and 1.
    pub speed: Ratio,
    /// What a carried clock gains each beat.
    pub rate: Span,
}

/// A whole journey. Before the first leg and after the last one it stands
/// still, so it is somewhere at every beat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Path {
    start: Event,
    legs: Vec<Leg>,
}

/// Why a journey can't be made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BadPath {
    /// Leg `n` takes no time or less.
    NoTime(usize),
    /// Leg `n` keeps up with the signals, or beats them.
    TooFast(usize),
    TooFine,
}

impl From<TooFine> for BadPath {
    fn from(_: TooFine) -> BadPath {
        BadPath::TooFine
    }
}

impl Path {
    pub fn still(x: Ratio) -> Path {
        Path {
            start: Event::new(Ratio::ZERO, x),
            legs: Vec::new(),
        }
    }

    /// From `start`, each leg given as how long it takes and how far it goes.
    pub fn new(start: Event, legs: &[(Ratio, Ratio)]) -> Result<Path, BadPath> {
        let mut at = start;
        let mut made = Vec::with_capacity(legs.len());
        for (i, (beats, far)) in legs.iter().enumerate() {
            if beats.sign() <= 0 {
                return Err(BadPath::NoTime(i));
            }
            if far.abs() >= *beats {
                return Err(BadPath::TooFast(i));
            }
            let to = Event::new(at.t.plus(*beats)?, at.x.plus(*far)?);
            let speed = far.over(*beats)?;
            made.push(Leg {
                from: at,
                to,
                speed,
                rate: Span::root_of(Ratio::ONE.minus(speed.times(speed)?)?)?,
            });
            at = to;
        }
        Ok(Path { start, legs: made })
    }

    pub fn legs(&self) -> &[Leg] {
        &self.legs
    }

    pub fn is_still(&self) -> bool {
        self.legs.iter().all(|leg| leg.speed.sign() == 0)
    }

    pub fn end(&self) -> Event {
        self.legs.last().map_or(self.start, |leg| leg.to)
    }

    /// The leg under way at `t`. At a turn it is the one that starts there.
    pub fn leg_at(&self, t: Ratio) -> Option<&Leg> {
        self.legs.iter().find(|leg| leg.from.t <= t && t < leg.to.t)
    }

    pub fn speed_at(&self, t: Ratio) -> Ratio {
        self.leg_at(t).map_or(Ratio::ZERO, |leg| leg.speed)
    }

    pub fn place(&self, t: Ratio) -> Result<Ratio, TooFine> {
        if t <= self.start.t {
            return Ok(self.start.x);
        }
        match self.leg_at(t) {
            Some(leg) => leg.from.x.plus(leg.speed.times(t.minus(leg.from.t)?)?),
            None => Ok(self.end().x),
        }
    }

    pub fn event(&self, t: Ratio) -> Result<Event, TooFine> {
        Ok(Event::new(t, self.place(t)?))
    }

    /// What a clock carried along gains between two beats. Only the way it
    /// took counts: two clocks that part and meet again can differ.
    pub fn gained(&self, from: Ratio, to: Ratio) -> Result<Span, TooFine> {
        let mut sum = Span::ZERO;
        if to <= from {
            return Ok(sum);
        }
        let mut still = to.minus(from)?;
        for leg in &self.legs {
            let (a, b) = (leg.from.t.max(from), leg.to.t.min(to));
            if b > a {
                let took = b.minus(a)?;
                still = still.minus(took)?;
                sum = sum.plus(leg.rate.scale(took)?)?;
            }
        }
        sum.plus(Span::exact(still))
    }

    /// The beats spent at each speed between two beats, squared so a way out
    /// and the same way back count alike.
    fn paces(&self, from: Ratio, to: Ratio) -> Result<Vec<(Ratio, Ratio)>, TooFine> {
        let mut still = to.minus(from)?;
        let mut all: Vec<(Ratio, Ratio)> = Vec::new();
        for leg in &self.legs {
            let (a, b) = (leg.from.t.max(from), leg.to.t.min(to));
            if b <= a || leg.speed.sign() == 0 {
                continue;
            }
            let (took, pace) = (b.minus(a)?, leg.speed.times(leg.speed)?);
            still = still.minus(took)?;
            match all.iter_mut().find(|(p, _)| *p == pace) {
                Some((_, beats)) => *beats = beats.plus(took)?,
                None => all.push((pace, took)),
            }
        }
        if still.sign() > 0 {
            all.push((Ratio::ZERO, still));
        }
        all.sort();
        Ok(all)
    }

    /// Whose clock gains more between two beats, or `None` when the two end
    /// too close to tell.
    pub fn gains_on(
        &self,
        other: &Path,
        from: Ratio,
        to: Ratio,
    ) -> Result<Option<Ordering>, TooFine> {
        // The same beats at the same speeds come to the same, root and all.
        if self.paces(from, to)? == other.paces(from, to)? {
            return Ok(Some(Ordering::Equal));
        }
        Ok(self.gained(from, to)?.compare(other.gained(from, to)?))
    }

    /// When a signal that leaves at `sent` gets here. It always does, and
    /// only once, since nothing on a path outruns it.
    pub fn reached_by(&self, sent: Event) -> Result<Event, TooFine> {
        for (from, until, speed) in self.stretches() {
            let begin = from.t.max(sent.t);
            if until.is_some_and(|until| until < begin) {
                continue;
            }
            // Where it would be at the start of this stretch, and the gap left.
            let here = from.x.plus(speed.times(begin.minus(from.t)?)?)?;
            let gap = here.minus(sent.x)?;
            let wait = begin.minus(sent.t)?;
            let left = gap.abs().minus(wait)?;
            if left.sign() < 0 {
                // Only past the end of an earlier stretch, which caught it.
                continue;
            }
            // Going away it takes longer, coming closer less long.
            let away = if gap.sign() >= 0 {
                speed
            } else {
                speed.negated()
            };
            let t = begin.plus(left.over(Ratio::ONE.minus(away)?)?)?;
            if until.is_none_or(|until| t <= until) {
                let x = from.x.plus(speed.times(t.minus(from.t)?)?)?;
                return Ok(Event::new(t, x));
            }
        }
        Err(TooFine)
    }

    /// The moment here whose light is just getting to `eye`.
    pub fn seen_from(&self, eye: Event) -> Result<Event, TooFine> {
        for (from, until, speed) in self.stretches().into_iter().rev() {
            let last = until.map_or(eye.t, |until| until.min(eye.t));
            if last < from.t {
                continue;
            }
            let there = from.x.plus(speed.times(last.minus(from.t)?)?)?;
            let gap = eye.x.minus(there)?;
            let left = gap.abs().minus(eye.t.minus(last)?)?;
            if left.sign() < 0 {
                continue;
            }
            // Back in time, whatever was coming closer was further off.
            let away = if gap.sign() >= 0 {
                speed
            } else {
                speed.negated()
            };
            let t = last.minus(left.over(Ratio::ONE.minus(away)?)?)?;
            if t >= from.t {
                return self.event(t);
            }
        }
        // Before the start it was standing where it starts.
        let t = eye.t.minus(eye.x.minus(self.start.x)?.abs())?;
        Ok(Event::new(t, self.start.x))
    }

    /// Every stretch in order: where it starts, when it stops, its speed.
    fn stretches(&self) -> Vec<(Event, Option<Ratio>, Ratio)> {
        let mut all = vec![];
        if !self.legs.is_empty() {
            // It waits at its start from beat 0, when the first signal can leave.
            let wait = Event::new(self.start.t.min(Ratio::ZERO), self.start.x);
            all.push((wait, Some(self.start.t), Ratio::ZERO));
        }
        for leg in &self.legs {
            all.push((leg.from, Some(leg.to.t), leg.speed));
        }
        all.push((self.end(), None, Ratio::ZERO));
        all
    }
}

/// The stretches of time two paths are in the same place, up to `until`.
pub fn together(a: &Path, b: &Path, until: Ratio) -> Result<Vec<(Ratio, Ratio)>, TooFine> {
    let mut knots = vec![Ratio::ZERO, until];
    for path in [a, b] {
        for leg in path.legs() {
            knots.extend([leg.from.t, leg.to.t]);
        }
    }
    knots.retain(|t| *t >= Ratio::ZERO && *t <= until);
    knots.sort();
    knots.dedup();
    let gap = |t: Ratio| a.place(t)?.minus(b.place(t)?);
    let mut met: Vec<(Ratio, Ratio)> = Vec::new();
    let mut add = |from: Ratio, to: Ratio| match met.last_mut() {
        Some(last) if last.1 >= from => last.1 = last.1.max(to),
        _ => met.push((from, to)),
    };
    for pair in knots.windows(2) {
        let (from, to) = (pair[0], pair[1]);
        let (g0, g1) = (gap(from)?, gap(to)?);
        match (g0.sign(), g1.sign()) {
            (0, 0) => add(from, to),
            (0, _) => add(from, from),
            (_, 0) => add(to, to),
            (s0, s1) if s0 != s1 => {
                let share = g0.over(g0.minus(g1)?)?;
                let t = from.plus(to.minus(from)?.times(share)?)?;
                add(t, t);
            }
            _ => {}
        }
    }
    Ok(met)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(v: i64) -> Ratio {
        Ratio::whole(v)
    }

    fn at(t: i64, x: i64) -> Event {
        Event::new(n(t), n(x))
    }

    fn trip(legs: &[(i64, i64)]) -> Path {
        let legs: Vec<_> = legs.iter().map(|(t, x)| (n(*t), n(*x))).collect();
        Path::new(at(0, 0), &legs).unwrap()
    }

    /// The three paths of the study's clock bench read 10, 8 and 6.
    #[test]
    fn clocks_that_part_and_meet_read_what_their_way_took() {
        for (far, reads) in [(0, 10), (3, 8), (4, 6)] {
            let path = trip(&[(5, far), (5, -far)]);
            assert_eq!(path.place(n(10)).unwrap(), n(0));
            assert_eq!(path.gained(n(0), n(10)).unwrap(), Span::exact(n(reads)));
        }
        // Five beats on the 8-beat clock fall at 6.25, between two whole beats.
        let path = trip(&[(5, 3), (5, -3)]);
        let quarter = Ratio::new(25, 4).unwrap();
        assert_eq!(path.gained(n(0), quarter).unwrap(), Span::exact(n(5)));
    }

    #[test]
    fn a_path_keeps_to_less_than_signal_speed() {
        let new = |legs: &[(i64, i64)]| {
            let legs: Vec<_> = legs.iter().map(|(t, x)| (n(*t), n(*x))).collect();
            Path::new(at(0, 0), &legs)
        };
        assert_eq!(new(&[(1, 1)]), Err(BadPath::TooFast(0)));
        assert_eq!(new(&[(2, 1), (1, -2)]), Err(BadPath::TooFast(1)));
        assert_eq!(new(&[(0, 0)]), Err(BadPath::NoTime(0)));
        assert_eq!(new(&[(-5, 3)]), Err(BadPath::NoTime(0)));
    }

    #[test]
    fn a_signal_finds_a_mover_and_looking_back_finds_the_signal() {
        let paths = [
            trip(&[]),
            trip(&[(5, 3), (5, -3)]),
            trip(&[(5, -4), (2, 0), (5, 4)]),
            Path::new(at(3, 2), &[(n(4), n(-3)), (n(7), n(6))]).unwrap(),
        ];
        for path in &paths {
            for t in 0..16 {
                for x in -7..8 {
                    let sent = at(t, x);
                    let got = path.reached_by(sent).unwrap();
                    assert_eq!(got.x, path.place(got.t).unwrap());
                    assert!(got.t >= sent.t);
                    // It took exactly as long as the distance.
                    let (dt, dx) = (got.t.minus(sent.t).unwrap(), got.x.minus(sent.x).unwrap());
                    assert_eq!(dt, dx.abs());
                }
                for x in -7..8 {
                    let eye = at(t, x);
                    let was = path.seen_from(eye).unwrap();
                    assert_eq!(was.x, path.place(was.t).unwrap());
                    let (dt, dx) = (eye.t.minus(was.t).unwrap(), eye.x.minus(was.x).unwrap());
                    assert_eq!(dt, dx.abs(), "{eye:?} saw {was:?}");
                }
            }
        }
    }

    #[test]
    fn meetings_are_found_between_whole_beats() {
        let (a, b) = (trip(&[]), trip(&[(5, 3), (5, -3)]));
        assert_eq!(
            together(&a, &b, n(12)).unwrap(),
            [(n(0), n(0)), (n(10), n(12))]
        );
        assert_eq!(together(&a, &b, n(9)).unwrap(), [(n(0), n(0))]);
        let crossing = Path::new(at(0, 1), &[(n(5), n(-3))]).unwrap();
        let t = Ratio::new(5, 3).unwrap();
        assert_eq!(together(&a, &crossing, n(4)).unwrap(), [(t, t)]);
    }
}
