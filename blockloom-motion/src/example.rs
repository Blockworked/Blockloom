//! The `.blockmotion` document and its tracks: an example of how a prop should
//! move, trial by trial, where each came from, and what its author decided.
//!
//! A track is what was seen and never changes. What nobody saw is said to be
//! unseen, and is never filled in.

use crate::{Quantity, Recipe};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const FORMAT: u32 = 1;
pub const EXTENSION: &str = "blockmotion";
pub const TRACK: &str = "blocktrack";
pub const MAX_TRIALS: usize = 24;
pub const MAX_SAMPLES: usize = 40_000;

/// What of a prop an example is about.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Follows {
    /// How high it is: something that falls and bounces.
    #[default]
    Height,
    /// How far it is turned about its hinge.
    Turn,
    /// How far along a line it is: something that slides over a floor and
    /// comes to rest.
    Slide,
    /// The same, for something a spring holds: how far out it is from where
    /// it stands in the scene.
    Spring,
}

impl Follows {
    /// It is a length and not an angle.
    pub fn length(self) -> bool {
        self != Self::Turn
    }

    /// A joint holds it, and pulls it back.
    pub fn held(self) -> bool {
        matches!(self, Self::Turn | Self::Spring)
    }

    /// What its numbers are in.
    pub fn unit(self, flat: bool) -> &'static str {
        match (self, flat) {
            (Self::Turn, _) => "degrees",
            (_, true) => "px",
            (_, false) => "m",
        }
    }

    /// The settings an example of this kind can say something of, and
    /// whether each is looked for unless its author says otherwise.
    pub fn quantities(self) -> &'static [(Quantity, bool)] {
        match self {
            Self::Height => &[
                (Quantity::Bounce, true),
                (Quantity::Drag, true),
                (Quantity::Gravity, false),
            ],
            Self::Turn => &[
                (Quantity::Stiffness, true),
                (Quantity::Damping, true),
                (Quantity::Bounce, false),
                (Quantity::Mass, false),
                (Quantity::Rest, false),
                (Quantity::SpinDrag, false),
            ],
            Self::Slide => &[(Quantity::Friction, true), (Quantity::Drag, false)],
            Self::Spring => &[
                (Quantity::Stiffness, true),
                (Quantity::Damping, true),
                (Quantity::Bounce, false),
                (Quantity::Mass, false),
                (Quantity::Rest, false),
                (Quantity::Drag, false),
            ],
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Unit {
    /// Nobody said, so nothing can be made of the numbers.
    #[default]
    Unsaid,
    Metre,
    Centimetre,
    Pixel,
    Degree,
    Radian,
}

/// By what right an example is used at all.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Basis {
    #[default]
    Unsaid,
    /// Its author's own game or their own hand.
    Own,
    /// Somebody else allowed it. The note says who and for what.
    Allowed,
    /// Made up by a program.
    Synthetic,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Leave {
    pub basis: Basis,
    pub note: String,
    /// Whether numbers that were worked out from it may be in a game that
    /// others get.
    pub share: bool,
}

/// How a track came to be.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "how")]
pub enum Made {
    /// A Blockloom game was watched, step by step.
    Recorded {
        engine: String,
        project: String,
        scene: String,
        actor: String,
    },
    /// Its author put down where it should be and when.
    #[default]
    Drawn,
    /// It came in as a file.
    Brought { file: String },
    /// It was followed from picture to picture in a clip, by nothing but what
    /// the pictures show. `film` is the hash of the clip and `marks` that of
    /// what its author marked in it.
    Filmed { film: String, marks: String },
}

impl Made {
    /// Its instants are moments in time and not steps of a game, so they may
    /// fall between two steps.
    pub fn timed(&self) -> bool {
        matches!(self, Self::Drawn | Self::Filmed { .. })
    }
}

/// The landings of a track.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "known")]
pub enum Touches {
    /// Nobody listened. That says nothing about whether it landed.
    #[default]
    No,
    /// Every landing between the first instant and the last, but for the
    /// stretches nobody was listening in.
    Yes {
        at: Vec<u32>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        missed: Vec<[u32; 2]>,
    },
}

/// What was seen in one trial. Instants are counted from 0.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Track {
    pub version: u32,
    pub follows: Follows,
    /// Instants a second. None if nobody knows.
    pub rate: Option<f64>,
    /// Steps a second of the game it was seen in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub steps: Option<f64>,
    pub unit: Unit,
    /// How far off a number may be for having been rounded or read off.
    pub fuzz: f64,
    /// An instant and the number then. One that is missing wasn't seen.
    pub samples: Vec<(u32, f64)>,
    /// The last instant anybody was watching.
    pub last: u32,
    /// It was cut off there by a limit, with more still to come.
    pub capped: bool,
    pub touches: Touches,
    /// How many instants early or late a landing may be written down.
    #[serde(skip_serializing_if = "nothing")]
    pub late: f64,
    /// A landing that changes its speed by less than this a second can't be
    /// told from none, by how it was watched.
    #[serde(skip_serializing_if = "nothing")]
    pub faint: f64,
    pub made: Made,
    pub note: String,
}

fn nothing(v: &f64) -> bool {
    *v == 0.0
}

impl Track {
    pub fn parse(text: &str) -> Result<Self, String> {
        let track: Self =
            serde_json::from_str(text).map_err(|e| format!("This isn't a track: {e}"))?;
        track.check()?;
        Ok(track)
    }

    pub fn write(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    pub fn check(&self) -> Result<(), String> {
        if self.version != FORMAT {
            return Err(format!(
                "This track is of version {} and version {FORMAT} is read: update Blockloom",
                self.version
            ));
        }
        if self.samples.is_empty() {
            return Err("There is nothing in this track: record it again".into());
        }
        if self.samples.len() > MAX_SAMPLES {
            return Err(format!(
                "That is more than {MAX_SAMPLES} numbers: use a shorter stretch"
            ));
        }
        if !self.samples.windows(2).all(|w| w[0].0 < w[1].0) {
            return Err("The instants of a track go up, each once: sort them".into());
        }
        if !self.samples.iter().all(|(_, v)| v.is_finite()) {
            return Err("A number in this track isn't one: leave that instant out".into());
        }
        if self.samples.last().is_some_and(|(at, _)| *at > self.last) {
            return Err("This track has numbers from after it ended".into());
        }
        if !(self.fuzz.is_finite() && self.fuzz >= 0.0) {
            return Err("How far off a number may be is 0 or more".into());
        }
        if !(self.faint.is_finite() && self.faint >= 0.0) {
            return Err("How faint a landing may be is 0 or more a second".into());
        }
        if !(self.late.is_finite() && (0.0..=100.0).contains(&self.late)) {
            return Err("How late a landing may be written down is 0 or more instants".into());
        }
        if [self.rate, self.steps]
            .iter()
            .flatten()
            .any(|r| !(r.is_finite() && (1.0..=1000.0).contains(r)))
        {
            return Err("A rate is from 1 to 1000 a second".into());
        }
        if let Touches::Yes { at, missed } = &self.touches {
            let fits = at.windows(2).all(|w| w[0] < w[1])
                && at.iter().all(|t| *t <= self.last)
                && missed.iter().all(|[a, b]| a <= b && *b <= self.last);
            if !fits {
                return Err("The landings of this track don't fit its length".into());
            }
        }
        Ok(())
    }
}

/// A file beside the document, by what is in it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Source {
    pub file: String,
    pub sha256: String,
}

/// What a trial is for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Role {
    /// Values are worked out from it.
    #[default]
    Learn,
    /// Kept away from that, to see whether they hold.
    Check,
}

/// How the prop is let go in a trial.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Start {
    /// Its height or its turn. None begins where the track does.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<f64>,
    /// Up, a second, or degrees a second.
    pub speed: f64,
}

/// A weight of known mass that hangs on it in a trial.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Load {
    pub mass: f64,
    pub at: [f64; 3],
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Trial {
    pub id: String,
    pub name: String,
    pub role: Role,
    pub off: bool,
    pub track: Source,
    /// Goes on top of every number, when the example's ground or rest place
    /// isn't the scene's.
    pub lift: f64,
    pub start: Start,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub load: Option<Load>,
    /// Which matches it was held against already. A trial that was looked at
    /// before something was changed can't be a surprise any more.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub looked: Vec<String>,
}

/// A clip somebody brought in, with what they marked in it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Clip {
    pub id: String,
    pub film: crate::film::Film,
    /// Where the mark was last followed to, and the trial that came of it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seen: Option<Source>,
    pub trial: String,
}

/// Whether a setting is looked for, and where.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Range {
    pub on: bool,
    pub lo: f64,
    pub hi: f64,
}

/// A field that was set, and what it was before.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Put {
    /// The component, and the id it goes by where an actor can have several.
    pub component: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    /// The field, as a path into it.
    pub field: String,
    pub before: serde_json::Value,
    pub after: serde_json::Value,
}

/// What was put in the project, and on what grounds.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Applied {
    pub scene: String,
    pub actor: String,
    /// The match it is from.
    pub key: String,
    /// Which of its recipes.
    pub recipe: String,
    pub values: Recipe,
    /// How it stood then.
    pub standing: crate::report::Standing,
    /// It was chosen by hand though the trials don't settle it.
    pub chosen: bool,
    pub puts: Vec<Put>,
}

/// The prop an example is for.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prop {
    pub scene: String,
    pub actor: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Motion {
    pub version: u32,
    pub id: String,
    pub name: String,
    /// Goes up with every change somebody makes.
    pub revision: u64,
    pub leave: Leave,
    pub prop: Prop,
    pub follows: Follows,
    /// Which way counts as out for something that slides, in the scene.
    /// None is the way of its joint, or to the right.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub way: Option<[f64; 3]>,
    /// How far off still passes, in the scene's units or degrees. None is
    /// the usual.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub near: Option<f64>,
    pub ranges: BTreeMap<Quantity, Range>,
    /// Values somebody tries by hand.
    pub hand: Recipe,
    pub trials: Vec<Trial>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub clips: Vec<Clip>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub applied: Option<Applied>,
}

impl Motion {
    pub fn new(id: &str, name: &str, prop: Prop, follows: Follows) -> Self {
        Self {
            version: FORMAT,
            id: id.into(),
            name: name.into(),
            prop,
            follows,
            ..Self::default()
        }
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let motion: Self =
            serde_json::from_str(text).map_err(|e| format!("This isn't an example: {e}"))?;
        motion.check()?;
        Ok(motion)
    }

    pub fn write(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    /// Where a setting is looked for, said or not.
    pub fn range(&self, quantity: Quantity) -> Range {
        let usual = || {
            let mut reach = quantity.usual();
            if quantity == Quantity::Rest && self.follows.length() {
                (reach.lo, reach.hi) = (-0.5, 0.5);
            }
            let all = self.follows.quantities().iter();
            let on = all.filter(|(q, _)| *q == quantity).any(|(_, on)| *on);
            Range {
                on,
                lo: reach.lo,
                hi: reach.hi,
            }
        };
        self.ranges.get(&quantity).copied().unwrap_or_else(usual)
    }

    /// The settings that are looked for.
    pub fn sought(&self) -> Vec<Quantity> {
        let all = self.follows.quantities().iter().map(|(q, _)| *q);
        all.filter(|q| self.range(*q).on).collect()
    }

    pub fn clip(&self, id: &str) -> Option<&Clip> {
        self.clips.iter().find(|c| c.id == id)
    }

    pub fn trial(&self, id: &str) -> Option<&Trial> {
        self.trials.iter().find(|t| t.id == id)
    }

    pub fn check(&self) -> Result<(), String> {
        if self.version != FORMAT {
            return Err(format!(
                "This example is of version {} and version {FORMAT} is read: update Blockloom",
                self.version
            ));
        }
        if self.trials.len() > MAX_TRIALS {
            return Err(format!(
                "An example holds {MAX_TRIALS} trials: take one out"
            ));
        }
        let mut ids: Vec<&str> = self.trials.iter().map(|t| t.id.as_str()).collect();
        ids.sort_unstable();
        if ids.iter().any(|id| id.is_empty()) || ids.windows(2).any(|w| w[0] == w[1]) {
            return Err("Every trial has an id of its own".into());
        }
        if self
            .way
            .is_some_and(|w| w.iter().all(|v| v.abs() <= 1e-3) || w.iter().any(|v| !v.is_finite()))
        {
            return Err("The way it slides points nowhere: give it a direction".into());
        }
        if self.near.is_some_and(|n| !(n.is_finite() && n > 0.0)) {
            return Err("How far off still passes is more than 0".into());
        }
        let mine: Vec<Quantity> = self.follows.quantities().iter().map(|(q, _)| *q).collect();
        for (quantity, range) in &self.ranges {
            let name = quantity.name();
            let (least, most) = quantity.limits();
            if !mine.contains(quantity) {
                return Err(format!("{name} isn't something this example shows"));
            }
            if !(range.lo >= least && range.hi <= most && range.lo < range.hi) {
                return Err(format!(
                    "{name} goes from {least} to {most}: give it a from below its to, in there"
                ));
            }
        }
        for (quantity, value) in &self.hand {
            let (least, most) = quantity.limits();
            if !mine.contains(quantity) || !(least..=most).contains(value) {
                let name = quantity.name();
                return Err(format!(
                    "{name} goes from {least} to {most}: try one in there"
                ));
            }
        }
        for trial in &self.trials {
            let start = [trial.start.at.unwrap_or_default(), trial.start.speed];
            let whole = start.iter().chain([&trial.lift]).all(|v| v.is_finite());
            if !whole {
                return Err(format!("{}: how it is let go isn't a number", trial.name));
            }
            if let Some(load) = &trial.load
                && !(load.mass.is_finite()
                    && load.mass > 0.0
                    && load.at.iter().all(|v| v.is_finite()))
            {
                return Err(format!(
                    "{}: a weight has a mass over 0 and a place on the prop",
                    trial.name
                ));
            }
        }
        Ok(())
    }

    /// Whether anything may be worked out from it.
    pub fn allowed(&self) -> Result<(), String> {
        match self.leave.basis {
            Basis::Unsaid => Err(
                "Nobody said whose example this is yet: say that it is your own, made up, or that somebody allowed it"
                    .into(),
            ),
            Basis::Allowed if self.leave.note.trim().is_empty() => {
                Err("Write down who allowed it and for what".into())
            }
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track() -> Track {
        Track {
            version: FORMAT,
            rate: Some(60.0),
            unit: Unit::Metre,
            samples: vec![(0, 2.0), (1, 1.99)],
            last: 1,
            ..Track::default()
        }
    }

    #[test]
    fn a_track_is_read_back_as_it_was() {
        let mut one = track();
        one.touches = Touches::Yes {
            at: vec![1],
            missed: vec![],
        };
        assert_eq!(Track::parse(&one.write()).unwrap(), one);
        for (spoil, word) in [
            (
                (|t: &mut Track| t.samples = vec![(1, 0.0), (1, 0.0)]) as fn(&mut Track),
                "go up",
            ),
            (|t| t.last = 0, "after it ended"),
            (|t| t.samples[0].1 = f64::NAN, "isn't one"),
            (|t| t.rate = Some(0.0), "1 to 1000"),
            (|t| t.version = 9, "update Blockloom"),
            (|t| t.samples.clear(), "nothing in this"),
            (
                |t| {
                    t.touches = Touches::Yes {
                        at: vec![7],
                        missed: vec![],
                    }
                },
                "don't fit",
            ),
        ] {
            let mut one = track();
            spoil(&mut one);
            let why = one.check().unwrap_err();
            assert!(why.contains(word), "{why}");
        }
    }

    #[test]
    fn an_example_says_what_is_wrong_with_it() {
        let prop = Prop::default();
        let mut one = Motion::new("a", "A", prop, Follows::Height);
        assert_eq!(one.sought(), [Quantity::Bounce, Quantity::Drag]);
        assert!(one.allowed().is_err() && one.check().is_ok());
        assert_eq!(Motion::parse(&one.write()).unwrap(), one);
        one.ranges.insert(
            Quantity::Bounce,
            Range {
                on: true,
                lo: 0.5,
                hi: 1.5,
            },
        );
        assert!(one.check().unwrap_err().contains("Bounciness"));
        one.ranges.clear();
        one.hand.insert(Quantity::Stiffness, 2.0);
        assert!(one.check().is_err());
    }
}
