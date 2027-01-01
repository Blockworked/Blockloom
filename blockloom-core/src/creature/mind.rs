//! What a creature does, as a short list of moods and what makes it change
//! between them. The game's own motor does the walking. What a cue can't
//! tell is nothing, never "no".

use super::recipe::Role;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const MOST_MOODS: usize = 16;
pub const MOST_CUES: usize = 8;

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct MindSpec {
    /// The first is how it begins. Empty stands still.
    pub moods: Vec<Mood>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mood {
    pub id: String,
    pub does: Does,
    /// Percent of the speed its parts give it.
    pub speed: u32,
    /// The first that holds is taken.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub until: Vec<Until>,
}

impl Default for Mood {
    fn default() -> Self {
        Self {
            id: String::new(),
            does: Does::default(),
            speed: 100,
            until: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Does {
    #[default]
    Rest,
    /// Walks about, up to this many metres from its region's middle.
    Wander { reach: u32 },
    /// Goes to the nearest actor with this name or tag.
    Go { to: String },
    /// Goes away from the nearest actor with this name or tag.
    Flee { from: String },
    /// Goes to the nearest other member of its family.
    Gather,
    /// Goes back to its region's middle.
    Home,
}

impl Does {
    /// Whether it needs to be able to walk.
    pub fn walks(&self) -> bool {
        !matches!(self, Does::Rest)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Until {
    pub cue: Cue,
    pub then: String,
    /// A signal its region of the living world hears about it, when this is
    /// taken. What it eats or lays is settled there.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub tell: String,
}

impl Default for Until {
    fn default() -> Self {
        Self {
            cue: Cue::After { seconds: 5 },
            then: String::new(),
            tell: String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "on", rename_all = "snake_case")]
pub enum Cue {
    After {
        seconds: u32,
    },
    /// It stands where it was going, by where it is measured to be.
    Arrived,
    /// It wants to walk and hasn't got anywhere for so long.
    Stuck {
        seconds: u32,
    },
    /// Somebody with this name or tag is this near, in metres.
    Near {
        who: String,
        within: u32,
    },
    /// Nobody with it is this near.
    Clear {
        who: String,
        within: u32,
    },
    /// It holds less than this of a resource.
    Short {
        resource: String,
        below: i64,
    },
    /// It holds at least this much.
    Full {
        resource: String,
        amount: i64,
    },
    /// It lost a part since this mood began.
    Hurt,
    /// It has no working part of this role.
    Without {
        role: Role,
    },
}

/// What a mind can tell right now. `None` is not knowing.
pub trait Seen {
    fn seconds(&self) -> f32;
    fn arrived(&self) -> Option<bool>;
    /// Seconds it has been trying to walk and getting nowhere.
    fn stuck(&self) -> Option<f32>;
    /// Metres to the nearest with this name or tag; infinite when there is
    /// surely nobody.
    fn nearest(&self, who: &str) -> Option<f32>;
    fn holds(&self, resource: &str) -> Option<i64>;
    fn hurt(&self) -> Option<bool>;
    fn has(&self, role: Role) -> Option<bool>;
}

impl Cue {
    pub fn holds(&self, seen: &dyn Seen) -> Option<bool> {
        Some(match self {
            Cue::After { seconds } => seen.seconds() >= *seconds as f32,
            Cue::Arrived => seen.arrived()?,
            Cue::Stuck { seconds } => seen.stuck()? >= *seconds as f32,
            Cue::Near { who, within } => seen.nearest(who)? <= *within as f32,
            Cue::Clear { who, within } => seen.nearest(who)? > *within as f32,
            Cue::Short { resource, below } => seen.holds(resource)? < *below,
            Cue::Full { resource, amount } => seen.holds(resource)? >= *amount,
            Cue::Hurt => seen.hurt()?,
            Cue::Without { role } => !seen.has(*role)?,
        })
    }

    pub fn tell(&self) -> String {
        match self {
            Cue::After { seconds } => format!("after {seconds} s"),
            Cue::Arrived => "when it gets there".into(),
            Cue::Stuck { seconds } => format!("when it is stuck for {seconds} s"),
            Cue::Near { who, within } => format!("when {who} is within {within} m"),
            Cue::Clear { who, within } => format!("when no {who} is within {within} m"),
            Cue::Short { resource, below } => format!("when it holds less than {below} {resource}"),
            Cue::Full { resource, amount } => format!("when it holds {amount} {resource}"),
            Cue::Hurt => "when it is hurt".into(),
            Cue::Without { role } => format!("when it has no {} left", role.word()),
        }
    }
}

impl MindSpec {
    /// Which way a mood goes from here, if any: the place of the line in
    /// `until` and the mood it leads to.
    pub fn turn(&self, mood: usize, seen: &dyn Seen) -> Option<(usize, usize)> {
        let now = self.moods.get(mood)?;
        now.until.iter().enumerate().find_map(|(at, until)| {
            if until.cue.holds(seen) != Some(true) {
                return None;
            }
            let next = self.moods.iter().position(|m| m.id == until.then)?;
            Some((at, next))
        })
    }

    pub fn check(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        if self.moods.len() > MOST_MOODS {
            out.push((
                "mind".to_string(),
                format!("It has more than {MOST_MOODS} moods: take some out"),
            ));
        }
        let mut seen = BTreeSet::new();
        for mood in &self.moods {
            let place = format!("mood {}", mood.id);
            let mut bad = |why: String| out.push((place.clone(), why));
            if !super::recipe::is_name(&mood.id) {
                bad(format!(
                    "\"{}\" can't be an id: use small letters, digits and _",
                    mood.id
                ));
            } else if !seen.insert(mood.id.as_str()) {
                bad("Two moods have this id: rename one".into());
            }
            if mood.until.len() > MOST_CUES {
                bad(format!(
                    "It has more than {MOST_CUES} ways out: take some out"
                ));
            }
            if mood.speed > 400 {
                bad("It goes at more than 400 percent: lower its speed".into());
            }
            for until in &mood.until {
                if !self.moods.iter().any(|m| m.id == until.then) {
                    bad(format!(
                        "It turns to \"{}\", which is no mood of its own: pick one that is",
                        until.then
                    ));
                }
                if let Cue::Near { who, .. } | Cue::Clear { who, .. } = &until.cue
                    && who.trim().is_empty()
                {
                    bad("It looks out for nobody: type a name or a tag".into());
                }
                if let Cue::Short { resource, .. } | Cue::Full { resource, .. } = &until.cue
                    && let Err(why) = crate::living::Id::parse(resource)
                {
                    bad(why);
                }
                if !until.tell.is_empty()
                    && let Err(why) = crate::living::Id::parse(&until.tell)
                {
                    bad(why);
                }
            }
            if let Does::Go { to: who } | Does::Flee { from: who } = &mood.does
                && who.trim().is_empty()
            {
                bad("It goes to or from nobody: type a name or a tag".into());
            }
        }
        out
    }
}
