//! What the editor shows of a star system and asks of it while it plays.

use super::kernel::run::{Change, Health, Run, What};
use super::sense::Pace;
use serde::{Deserialize, Serialize};

/// What the Star system panel wants to hear. Off, it costs nothing.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Watch {
    pub on: bool,
    /// Shows the sky this many seconds from the start while nothing plays.
    /// A forecast: it changes nothing and is never saved.
    pub ahead: f64,
}

/// What the panel asks of the system of a running game.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Ask {
    Pause(bool),
    Speed(u32),
    /// Lets this many seconds of it go by.
    Step(f64),
    StartOver,
    /// Refused when the system changed since `seen`.
    Change {
        seen: u64,
        change: Change,
    },
}

/// Whose time the numbers of a report are from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    /// What has happened in the running game.
    #[default]
    Played,
    /// Worked out ahead for the editor. Nobody is there yet.
    Forecast,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Row {
    pub id: String,
    pub name: String,
    /// Metres from the first body, in the system's axes.
    pub at: [f64; 3],
    /// Metres a second past it.
    pub speed: f64,
    pub mass: f64,
    pub radius: f64,
    pub power: Option<f64>,
    pub phase: String,
    /// Degrees Celsius over all its ground, and the share under ice.
    pub warm: Option<f64>,
    pub ice: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PostRow {
    pub id: String,
    pub name: String,
    /// Watts a square metre of level ground now, and with nothing before the
    /// stars. None while nobody knows.
    pub light: Option<[f64; 2]>,
    /// Joules a square metre in the last whole beat.
    pub beat: Option<[f64; 2]>,
    pub warm: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Report {
    pub kind: Kind,
    pub generation: u64,
    pub seconds: f64,
    pub pace: Pace,
    /// Seconds it still has to get through for a step somebody asked for.
    pub owed: f64,
    /// Share of its energy its books can't explain.
    pub amiss: f64,
    /// Kilograms metres a second of all bodies together.
    pub drift: f64,
    pub energy: f64,
    pub steps: u64,
    /// Pairs of bodies looked at in the last tick.
    pub work: u64,
    pub bodies: Vec<Row>,
    pub posts: Vec<PostRow>,
    /// Seconds from the start and what happened then, newest first.
    pub events: Vec<(f64, String)>,
    /// Why it isn't running at all, or was set aside.
    pub trouble: String,
    /// What became of the last thing that was asked, when that was not done,
    /// or of a save that no longer fits.
    pub answer: String,
}

/// An event in words.
pub fn say(run: &Run, what: &What) -> String {
    let name = |id: &str| (run.entry(id)).map_or_else(|| id.to_string(), |e| e.body.name.clone());
    match what {
        What::Merged(m) => {
            let gone: Vec<_> = m.gone.iter().map(|g| name(g)).collect();
            format!("{} went into {}", gone.join(" and "), name(&m.into))
        }
        What::Phase { star, phase } => format!("{} became {phase}", name(star)),
        What::Ice { body, bands } => {
            format!("Ice changed in {bands} bands of {}", name(body))
        }
        What::Changed { change, .. } => match change {
            Change::Mass { body, .. } => format!("{} got another mass", name(body)),
            Change::Power { body, .. } => format!("{} got another power", name(body)),
            Change::Push { body, .. } => format!("{} was pushed", name(body)),
            Change::Add { body } => format!("{} came in", body.name),
            Change::Remove { body } => format!("{} was taken out", name(body)),
        },
    }
}

/// Everything the panel shows, read from a run without moving it.
pub fn report(run: &Run, pace: Pace, kind: Kind) -> Report {
    use super::kernel::motion::Answer;
    let now = run.epoch();
    let samples: Vec<_> = (run.present().into_iter())
        .filter_map(|(entry, matter)| match run.sample(&entry.body.id, now) {
            Answer::Known(sample) => Some((entry, matter, sample)),
            _ => None,
        })
        .collect();
    let first = samples.first().map(|(_, _, s)| (s.at, s.velocity));
    let at = run.fine_now();
    let bodies = (samples.iter())
        .map(|(entry, matter, sample)| {
            let shine = entry.course.as_ref().and_then(|c| c.at(at));
            let climate = run.climate(&entry.body.id);
            let (from, past) = first.expect("there is one");
            Row {
                id: entry.body.id.clone(),
                name: entry.body.name.clone(),
                at: (sample.at.from(&from, f64::MAX)).map_or([0.0; 3], |v| v.to_array()),
                speed: (sample.velocity - past).length(),
                mass: matter.mass,
                radius: matter.radius,
                power: shine.map(|s| s.power),
                phase: (entry.course.as_ref()).map_or(String::new(), |c| c.name(at).into()),
                warm: climate.map(|c| c.mean()),
                ice: climate.map_or(0.0, |c| {
                    c.ice.iter().filter(|i| **i).count() as f64 / c.ice.len() as f64
                }),
            }
        })
        .collect();
    let last = run.beats().back();
    let posts = (run.system().posts.iter())
        .map(|post| PostRow {
            id: post.id.clone(),
            name: post.name.clone(),
            light: run.light_at(&post.body, post.at),
            beat: (last.and_then(|b| b.posts.get(&post.id))).map(|g| [g.light, g.clear]),
            warm: last.and_then(|b| b.warm.get(&post.id)).copied(),
        })
        .collect();
    let health: Option<Health> = run.health();
    Report {
        kind,
        generation: run.generation(),
        seconds: now.seconds(),
        pace,
        amiss: health.map_or(0.0, |h| h.amiss),
        drift: health.map_or(0.0, |h| h.drift.length()),
        energy: health.map_or(0.0, |h| h.energy.all()),
        steps: health.map_or(0, |h| h.steps),
        bodies,
        posts,
        events: (run.events().rev().take(20))
            .map(|e| (super::kernel::time::long(e.at), say(run, &e.what)))
            .collect(),
        ..Report::default()
    }
}
