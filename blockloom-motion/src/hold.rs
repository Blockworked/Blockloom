//! Holds what the game did against what was seen, in the scene's own units and
//! at the scene's own steps. What can't be compared is refused or said to be
//! unknown. It never counts as a match, and never as a miss either.

use crate::example::{Follows, Load, Made, Motion, Role, Touches, Track, Trial, Unit};
use crate::{HOP, Run};
use serde::{Deserialize, Serialize};

/// Pixels to a metre in a 2D scene.
const PIXELS: f64 = 100.0;
/// Steps a landing may be early or late.
pub const STEP_NEAR: f64 = 1.0;

/// The scene an example is held against.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    /// Steps a second.
    pub rate: f64,
    /// Metres, or pixels for a flat one.
    pub flat: bool,
}

/// One trial, ready to be held against.
#[derive(Debug, Clone, PartialEq)]
pub struct Case {
    pub trial: String,
    pub name: String,
    pub role: Role,
    pub follows: Follows,
    pub rate: f64,
    /// At which step, or between which two, and what was seen there.
    pub points: Vec<(f64, f64)>,
    pub near: f64,
    pub fuzz: f64,
    /// The last step there is anything to say of.
    pub last: u32,
    pub capped: bool,
    /// The steps it landed at, if anybody listened.
    pub landed: Option<Vec<f64>>,
    pub missed: Vec<[f64; 2]>,
    /// How many steps early or late a landing still counts.
    pub heed: f64,
    /// Hits that change its speed by less than this a second may be there or
    /// not: whoever watched couldn't tell.
    pub faint: f64,
    /// Where it is let go, and how fast.
    pub start: f64,
    pub speed: f64,
    pub load: Option<Load>,
    /// What to know about it that stops nothing.
    pub notes: Vec<String>,
}

/// How a run's landings compare.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "is")]
pub enum Heard {
    /// This kind of example has none.
    #[default]
    Apart,
    Same {
        landings: usize,
    },
    Differs {
        /// How many of them there were too few or too many.
        off: usize,
        why: String,
    },
    Unknown {
        why: String,
    },
}

/// How far a run is from a trial.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Against {
    pub trial: String,
    pub held: bool,
    /// How many spots were compared.
    pub spots: usize,
    /// The farthest off, and when that was, in seconds.
    pub worst: f64,
    pub when: f64,
    /// Root of the mean of the squares.
    pub usual: f64,
    pub near: f64,
    pub landings: Heard,
    /// In what way it is off. It decides nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub beat: Option<crate::beat::Beat>,
    /// Why there is nothing to compare.
    pub trouble: Option<String>,
}

impl Against {
    /// The path is near enough all along.
    pub fn path(&self) -> bool {
        self.trouble.is_none() && self.spots > 0 && self.worst <= self.near
    }

    /// Everything that was seen agrees, and nothing that matters is unknown.
    pub fn good(&self) -> bool {
        self.path() && matches!(self.landings, Heard::Same { .. } | Heard::Apart)
    }

    /// Nothing that was seen disagrees.
    pub fn bears(&self) -> bool {
        self.path() && !matches!(self.landings, Heard::Differs { .. })
    }

    /// How many landings it is off by.
    pub fn off(&self) -> usize {
        match &self.landings {
            Heard::Differs { off, .. } => *off,
            _ => 0,
        }
    }
}

fn whole(v: f64) -> bool {
    (v - v.round()).abs() < 1e-6
}

/// What one of the track's units is in the scene's.
fn scale(unit: Unit, follows: Follows, flat: bool) -> Result<f64, String> {
    Ok(match (follows, unit) {
        (_, Unit::Unsaid) => {
            return Err(
                "Nobody said what its numbers are in: say metres, centimetres, pixels, degrees or radians"
                    .into(),
            );
        }
        (Follows::Turn, Unit::Degree) => 1.0,
        (Follows::Turn, Unit::Radian) => 180.0 / std::f64::consts::PI,
        (Follows::Turn, _) => return Err("A turn isn't a length: say its unit again".into()),
        (_, Unit::Metre) => {
            if flat {
                PIXELS
            } else {
                1.0
            }
        }
        (_, Unit::Centimetre) => {
            if flat {
                PIXELS / 100.0
            } else {
                0.01
            }
        }
        (_, Unit::Pixel) if flat => 1.0,
        (_, Unit::Pixel) => {
            return Err(
                "It is in pixels and this scene is in metres: bring it in again in metres".into(),
            );
        }
        _ => return Err("A length isn't an angle: say its unit again".into()),
    })
}

/// How far off passes when nobody says: 3 cm, or 2 degrees.
pub fn usual_near(follows: Follows, flat: bool) -> f64 {
    match follows {
        Follows::Turn => 2.0,
        _ if flat => 0.03 * PIXELS,
        _ => 0.03,
    }
}

/// Readies a trial for the scene, or says why it can't be used there.
pub fn ready(motion: &Motion, trial: &Trial, track: &Track, place: Place) -> Result<Case, String> {
    track.check()?;
    if track.follows != motion.follows {
        let says = |follows| match follows {
            Follows::Height => "how high something was",
            Follows::Turn => "how far something turned",
            Follows::Slide => "how far something slid",
            Follows::Spring => "how far out a spring let something",
        };
        return Err(format!(
            "It says {}, not {}",
            says(track.follows),
            says(motion.follows)
        ));
    }
    let by = scale(track.unit, track.follows, place.flat)?;
    let rate = track.rate.ok_or(
        "Nobody knows how long its instants are apart, so its speed could be anything: say how many there are a second",
    )?;
    let drawn = track.made.timed();
    let (up, down) = (place.rate / rate, rate / place.rate);
    if !drawn && !whole(up) && !whole(down) {
        return Err(format!(
            "It has {rate} instants a second and this scene takes {} steps, which hardly ever fall together: record it again at {}, or set the scene to {rate} steps",
            place.rate, place.rate
        ));
    }
    let mut notes = Vec::new();
    if let Some(steps) = track.steps.filter(|s| (s - place.rate).abs() > 1e-3) {
        notes.push(format!(
            "It was seen at {steps} steps a second and is played at {}, so how hard things hit may differ a little",
            place.rate
        ));
    }
    let step = |at: u32| f64::from(at) * up;
    let points: Vec<(f64, f64)> = track
        .samples
        .iter()
        .map(|(at, v)| (step(*at), v * by + trial.lift))
        .filter(|(at, _)| drawn || whole(*at))
        .collect();
    let first = points.first().ok_or("Nothing in it falls on a step")?;
    let start = match trial.start.at {
        Some(at) => at,
        None if first.0 == 0.0 => first.1,
        None => {
            return Err(
                "Nobody saw where it was let go: say how high or how far turned it starts".into(),
            );
        }
    };
    let gaps = track.samples.windows(2).filter(|w| w[1].0 > w[0].0 + 1);
    let gone: u32 = gaps.map(|w| w[1].0 - w[0].0 - 1).sum();
    if gone > 0 && !drawn {
        let of = track.last + 1;
        notes.push(format!("{gone} of its {of} instants weren't seen"));
    }
    if let Made::Filmed { .. } = track.made {
        let gaps = track.samples.windows(2).map(|w| f64::from(w[1].0 - w[0].0));
        let blind: f64 = gaps.filter(|g| *g > 1.5 * track.late.max(1.0)).sum();
        if blind > 0.0 {
            let (blind, of) = (blind / rate, f64::from(track.last) / rate);
            notes.push(format!("{blind:.2} s of its {of:.2} s weren't seen"));
        }
    }
    if track.capped {
        notes.push("It was cut off while it still moved, so nothing after that counts".into());
    }
    let (landed, missed) = match (&track.touches, motion.follows) {
        (Touches::Yes { at, missed }, follows) if follows != Follows::Slide => (
            Some(at.iter().map(|t| step(*t)).collect()),
            missed.iter().map(|[a, b]| [step(*a), step(*b)]).collect(),
        ),
        _ => (None, vec![]),
    };
    let missed: Vec<[f64; 2]> = missed;
    if !missed.is_empty() {
        notes.push("Nobody was listening for part of it, so landings in there don't count".into());
    }
    if track.faint > 0.0 && matches!(track.touches, Touches::Yes { .. }) {
        notes.push(format!(
            "A hit that changes its speed by less than {:.0} {} a second can't be told in the clip, so one more or less of those doesn't count",
            track.faint,
            motion.follows.unit(place.flat),
        ));
    }
    let last = step(track.last).floor();
    if last < 1.0 {
        return Err("It is over before the scene takes a step: record for longer".into());
    }
    // The last of it can be after the last whole step.
    let points: Vec<(f64, f64)> = points.into_iter().filter(|p| p.0 <= last).collect();
    Ok(Case {
        trial: trial.id.clone(),
        name: trial.name.clone(),
        role: trial.role,
        follows: motion.follows,
        rate: place.rate,
        points,
        near: motion
            .near
            .unwrap_or_else(|| usual_near(motion.follows, place.flat)),
        fuzz: track.fuzz * by,
        last: last as u32,
        capped: track.capped,
        landed,
        missed,
        heed: STEP_NEAR + track.late * up,
        faint: track.faint,
        start,
        speed: trial.start.speed,
        load: trial.load,
        notes,
    })
}

/// How far apart two turns are the short way round, or two heights.
pub fn apart(follows: Follows, a: f64, b: f64) -> f64 {
    match follows {
        Follows::Turn => (a - b + 180.0).rem_euclid(360.0) - 180.0,
        _ => a - b,
    }
}

impl Case {
    /// What the run was at a step, or between two.
    pub fn at(&self, run: &Run, step: f64) -> Option<f64> {
        let low = step.floor() as usize;
        let a = f64::from(*run.values.get(low)?);
        let part = step - step.floor();
        if part < 1e-6 {
            return Some(a);
        }
        let b = f64::from(*run.values.get(low + 1)?);
        Some(a - apart(self.follows, a, b) * part)
    }

    /// What was seen at a step, or between two that were.
    pub fn seen(&self, step: f64) -> Option<f64> {
        let n = self.points.partition_point(|p| p.0 <= step + 1e-6);
        let (at, a) = *self.points.get(n.checked_sub(1)?)?;
        if (step - at).abs() < 1e-6 {
            return Some(a);
        }
        let (to, b) = *self.points.get(n)?;
        Some(a - apart(self.follows, a, b) * (step - at) / (to - at))
    }

    /// Pairs landings up in order. Gives the pairs, those only the example
    /// has, and those only the run has. One right beside a stretch nobody
    /// listened in, the end, or the line between landing and settling may be
    /// there or not.
    fn pair(&self, run: &Run, landed: &[f64]) -> (Vec<(f64, f64)>, Vec<f64>, Vec<f64>) {
        let least = (HOP * self.rate).round();
        let own: Vec<(f64, bool)> = run
            .landings
            .iter()
            .map(|(at, air)| (f64::from(*at), f64::from(*air) >= least + 2.0))
            .collect();
        let close = |at: f64| {
            at > f64::from(self.last) - self.heed
                || self
                    .missed
                    .iter()
                    .any(|[a, b]| at >= a - self.heed && at <= b + self.heed)
        };
        // Something that is held may only just reach what it hits. Whether it
        // does then changes nothing anybody can see.
        let soft = |at: f64, value: &dyn Fn(f64) -> Option<f64>| {
            let speed = value(at - 3.0)
                .zip(value(at - 1.0))
                .map(|(a, b)| apart(self.follows, b, a).abs() / 2.0 * self.rate);
            self.follows.held() && speed.is_some_and(|v| v * HOP < self.near)
        };
        let faint = |at: f64| {
            let speed = |a: f64, b: f64| {
                let (a, b) = (self.at(run, a)?, self.at(run, b)?);
                Some(apart(self.follows, b, a) / 2.0 * self.rate)
            };
            let both = speed(at - 3.0, at - 1.0).zip(speed(at + 1.0, at + 3.0));
            both.is_some_and(|(a, b)| (b - a).abs() < self.faint)
        };
        let (mut pairs, mut few, mut many) = (vec![], vec![], vec![]);
        let mut n = 0;
        for &at in landed {
            while let Some(&(mine, sure)) = own.get(n).filter(|o| o.0 < at - self.heed - 1e-6) {
                if sure && !close(mine) && !faint(mine) && !soft(mine, &|t| self.at(run, t)) {
                    many.push(mine);
                }
                n += 1;
            }
            match own.get(n).filter(|o| o.0 <= at + self.heed + 1e-6) {
                Some(&(mine, _)) => {
                    pairs.push((at, mine));
                    n += 1;
                }
                None if !close(at) && !soft(at, &|t| self.seen(t)) => few.push(at),
                None => {}
            }
        }
        for &(mine, sure) in &own[n.min(own.len())..] {
            if sure && !close(mine) && !faint(mine) && !soft(mine, &|t| self.at(run, t)) {
                many.push(mine);
            }
        }
        (pairs, few, many)
    }

    fn heard(&self, run: &Run) -> Heard {
        // Something that is held need never touch anything, and then there is
        // nothing to hear. Once it does in the game, silence isn't enough.
        let quiet = self.landed.as_ref().is_none_or(Vec::is_empty);
        if self.follows == Follows::Slide
            || self.follows.held() && quiet && run.landings.is_empty() && !run.lost
        {
            return Heard::Apart;
        }
        let Some(landed) = &self.landed else {
            return Heard::Unknown {
                why: "Nobody wrote down when it landed, so whether it lands at the same times isn't known"
                    .into(),
            };
        };
        if run.lost {
            return Heard::Unknown {
                why: "The game touched something nobody could name, so its landings may not be all"
                    .into(),
            };
        }
        let (pairs, few, many) = self.pair(run, landed);
        if few.is_empty() && many.is_empty() {
            return Heard::Same {
                landings: pairs.len(),
            };
        }
        let time = |step: f64| format!("{:.2} s", step / self.rate);
        let (land, lands) = if self.follows.held() {
            ("hit something", "hits something")
        } else {
            ("land", "lands")
        };
        let why = match (few.first(), many.first()) {
            (Some(a), Some(b)) => {
                format!(
                    "it should {land} at {} and {lands} at {}",
                    time(*a),
                    time(*b)
                )
            }
            (Some(a), None) => format!("it should {land} at {} and doesn't", time(*a)),
            (None, Some(b)) => format!("it {lands} at {} and shouldn't", time(*b)),
            (None, None) => String::new(),
        };
        Heard::Differs {
            off: few.len().max(many.len()),
            why,
        }
    }

    /// How far a run is from what was seen.
    pub fn hold(&self, run: &Run) -> Against {
        let mut out = Against {
            trial: self.trial.clone(),
            held: self.role == Role::Check,
            near: self.near,
            trouble: run.trouble.clone(),
            ..Against::default()
        };
        if out.trouble.is_some() {
            return out;
        }
        let mut sum = 0.0;
        for &(step, seen) in &self.points {
            let Some(mine) = self.at(run, step).filter(|v| v.is_finite()) else {
                out.trouble = Some("It left the scene or its hinge broke before the end".into());
                return out;
            };
            let off = apart(self.follows, mine, seen).abs();
            let off = (off - self.fuzz).max(0.0);
            sum += off * off;
            out.spots += 1;
            if off > out.worst {
                (out.worst, out.when) = (off, step / self.rate);
            }
        }
        out.usual = (sum / out.spots.max(1) as f64).sqrt();
        out.landings = self.heard(run);
        out.beat = crate::beat::beat(self, run);
        out
    }

    /// The differences a search goes by, each in how far off still passes.
    /// It always has the same length for the same case.
    pub fn misses(&self, run: &Run) -> Vec<f64> {
        let much = 1.0 / (self.points.len().max(1) as f64).sqrt();
        let mut out: Vec<f64> = self
            .points
            .iter()
            .map(|&(step, seen)| match self.at(run, step) {
                Some(mine) if mine.is_finite() => {
                    apart(self.follows, mine, seen) / self.near * much
                }
                _ => 100.0 * much,
            })
            .collect();
        if let Some(landed) = &self.landed {
            // By their place in line, so that one that comes late still pulls.
            let much = 1.0 / (landed.len().max(1) as f64).sqrt();
            out.extend(landed.iter().enumerate().map(|(n, at)| {
                let mine = run.landings.get(n).map(|(mine, _)| f64::from(*mine));
                let off = mine.map_or(20.0, |mine| (mine - at).clamp(-20.0, 20.0));
                off / 4.0 * much
            }));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::example::{FORMAT, Prop};

    const PLACE: Place = Place {
        rate: 60.0,
        flat: false,
    };

    fn motion(follows: Follows) -> Motion {
        Motion::new("a", "A", Prop::default(), follows)
    }

    fn trial() -> Trial {
        Trial {
            id: "t".into(),
            name: "First".into(),
            ..Trial::default()
        }
    }

    fn track(values: &[f64]) -> Track {
        Track {
            version: FORMAT,
            rate: Some(60.0),
            steps: Some(60.0),
            unit: Unit::Metre,
            samples: values
                .iter()
                .enumerate()
                .map(|(n, v)| (n as u32, *v))
                .collect(),
            last: values.len() as u32 - 1,
            made: Made::Brought { file: "a".into() },
            touches: Touches::Yes {
                at: vec![20, 50],
                missed: vec![],
            },
            ..Track::default()
        }
    }

    fn run(values: &[f64], landings: &[(u32, u32)]) -> Run {
        Run {
            values: values.iter().map(|v| *v as f32).collect(),
            landings: landings.to_vec(),
            ..Run::default()
        }
    }

    #[test]
    fn a_landing_that_is_missing_isnt_one_that_is_late() {
        let still = [1.0; 61];
        let case = ready(&motion(Follows::Height), &trial(), &track(&still), PLACE).unwrap();
        let heard = |landings: &[(u32, u32)]| case.hold(&run(&still, landings));
        assert!(heard(&[(20, 20), (51, 28)]).good());
        let late = heard(&[(20, 20), (53, 28)]);
        assert!(late.path() && !late.good() && late.off() == 1, "{late:?}");
        let few = heard(&[(20, 20)]);
        assert!(!few.bears(), "{few:?}");
        // One more, and one that only settled.
        assert!(!heard(&[(20, 20), (35, 14), (50, 14)]).bears());
        assert!(heard(&[(20, 20), (27, 6), (50, 22)]).good());
        // After it ended, nobody knows.
        assert!(heard(&[(20, 20), (50, 28), (60, 9)]).good());

        // Nobody listened at all: it isn't the same and it doesn't differ.
        let mut deaf = track(&still);
        deaf.touches = Touches::No;
        let case = ready(&motion(Follows::Height), &trial(), &deaf, PLACE).unwrap();
        let none = case.hold(&run(&still, &[]));
        assert!(none.bears() && !none.good(), "{none:?}");

        // Nobody listened for a while.
        let mut gap = track(&still);
        gap.touches = Touches::Yes {
            at: vec![20],
            missed: vec![[40, 58]],
        };
        let case = ready(&motion(Follows::Height), &trial(), &gap, PLACE).unwrap();
        assert!(case.hold(&run(&still, &[(20, 20), (50, 28)])).good());
        assert!(!case.hold(&run(&still, &[(20, 20), (33, 12)])).bears());
    }

    #[test]
    fn a_hit_too_faint_for_who_watched_may_be_there() {
        // It comes at 60 degrees a second and goes back at 40.
        let values: Vec<f64> = (0..61)
            .map(|n| f64::from(if n < 30 { 30 - n } else { 0 }) + f64::from((n - 30).max(0)) / 1.5)
            .collect();
        let mut track = track(&values);
        (track.follows, track.unit) = (Follows::Turn, crate::example::Unit::Degree);
        track.touches = Touches::Yes {
            at: vec![],
            missed: vec![],
        };
        let hit = run(&values, &[(30, 30)]);
        let held = |faint: f64| {
            let track = Track {
                faint,
                ..track.clone()
            };
            let case = ready(&motion(Follows::Turn), &trial(), &track, PLACE).unwrap();
            case.hold(&hit)
        };
        assert!(!held(0.0).bears(), "{:?}", held(0.0));
        assert!(!held(80.0).bears() && held(120.0).bears());
    }

    #[test]
    fn rates_that_never_meet_are_refused() {
        let at = |rate: Option<f64>, steps: Option<f64>| {
            let mut track = track(&[1.0; 61]);
            (track.rate, track.steps) = (rate, steps);
            ready(&motion(Follows::Height), &trial(), &track, PLACE)
        };
        assert!(at(Some(50.0), Some(50.0)).unwrap_err().contains("50 steps"));
        assert!(at(None, None).unwrap_err().contains("how many"));
        let fast = at(Some(120.0), Some(120.0)).unwrap();
        assert_eq!((fast.points.len(), fast.last), (31, 30));
        assert_eq!(fast.landed, Some(vec![10.0, 25.0]));
        assert!(fast.notes[0].contains("120"), "{:?}", fast.notes);
        let slow = at(Some(30.0), Some(60.0)).unwrap();
        assert_eq!((slow.points[1].0, slow.last), (2.0, 120));
        // In thousandths, as out of a clip, its end falls between two steps.
        let mut track = track(&[1.0; 991]);
        (track.rate, track.touches) = (Some(1000.0), Touches::No);
        track.made = Made::Filmed {
            film: String::new(),
            marks: String::new(),
        };
        let odd = ready(&motion(Follows::Height), &trial(), &track, PLACE).unwrap();
        assert!(odd.last == 59 && odd.points.iter().all(|p| p.0 <= 59.0));
    }

    #[test]
    fn units_have_to_be_said_and_to_fit() {
        let with = |unit: Unit, follows: Follows, flat: bool| {
            let mut track = track(&[1.0; 61]);
            (track.unit, track.follows) = (unit, follows);
            let place = Place { flat, ..PLACE };
            ready(&motion(follows), &trial(), &track, place).map(|c| c.points[0].1)
        };
        assert!(with(Unit::Unsaid, Follows::Height, false).is_err());
        assert!(with(Unit::Pixel, Follows::Height, false).is_err());
        assert!(with(Unit::Metre, Follows::Turn, false).is_err());
        assert_eq!(with(Unit::Metre, Follows::Height, true), Ok(100.0));
        assert_eq!(with(Unit::Centimetre, Follows::Height, false), Ok(0.01));
        let turn = with(Unit::Radian, Follows::Turn, false).unwrap();
        assert!((turn - 57.29578).abs() < 1e-4);
    }

    #[test]
    fn what_was_cut_off_or_never_seen_doesnt_count() {
        let mut cut = track(&[1.0; 61]);
        cut.capped = true;
        cut.samples.retain(|(at, _)| !(10..20).contains(at));
        let case = ready(&motion(Follows::Height), &trial(), &cut, PLACE).unwrap();
        assert_eq!(case.points.len(), 51);
        assert!(case.notes.iter().any(|n| n.contains("10 of its 61")));
        assert!(case.notes.iter().any(|n| n.contains("cut off")));
        // It does something else where nobody looked, and after the end.
        let mut other = [1.0; 80];
        other[10..20].fill(5.0);
        other[61..].fill(5.0);
        assert!(case.hold(&run(&other, &[(20, 20), (50, 28)])).good());
        // A start nobody saw has to be said.
        cut.samples.remove(0);
        let unsaid = ready(&motion(Follows::Height), &trial(), &cut, PLACE);
        assert!(unsaid.unwrap_err().contains("let go"));
    }

    #[test]
    fn turns_are_held_the_short_way_round() {
        let mut turn = track(&[179.0; 3]);
        (turn.unit, turn.follows) = (Unit::Degree, Follows::Turn);
        turn.touches = Touches::No;
        let case = ready(&motion(Follows::Turn), &trial(), &turn, PLACE).unwrap();
        let held = case.hold(&run(&[-180.0; 3], &[]));
        assert!((held.worst - 1.0).abs() < 1e-9 && held.good(), "{held:?}");
    }
}
