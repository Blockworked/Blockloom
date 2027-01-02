//! What would happen if nobody did anything. Worked out on a copy that
//! nobody else sees: the run it was made from doesn't move, and what comes
//! out says which generation it was true for.

use crate::climate::way;
use crate::light;
use crate::run::{Run, What};
use crate::solve::Work;
use crate::time::{self, Fine, PARTS, long};
use blockloom_planet::motion::Answer;
use glam::DVec3;
use serde::{Deserialize, Serialize};

/// Where bodies would go.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Ahead {
    pub generation: u64,
    /// The clock's step it starts from, and seconds it looks ahead.
    pub from: i64,
    pub seconds: f64,
    /// It was asked for more, and this is why it ends.
    pub ends: Option<String>,
    pub lines: Vec<Line>,
    /// Moments from now, and what happens then.
    pub happens: Vec<(f64, String)>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Line {
    pub body: String,
    /// Metres from the body it was asked about, or from the origin.
    pub points: Vec<[f64; 3]>,
}

impl Ahead {
    /// Whether it still says anything about a run.
    pub fn holds(&self, run: &Run) -> bool {
        self.generation == run.generation() && self.from <= run.epoch().step
    }
}

/// Follows everybody for some time, seen from `around`.
pub fn ahead(run: &Run, around: Option<&str>, seconds: f64, points: usize, cap: Work) -> Ahead {
    let mut copy = run.imagine();
    copy.pause(false);
    let from = run.epoch().step;
    let ids: Vec<String> = (run.present().iter())
        .map(|(e, _)| e.body.id.clone())
        .collect();
    let mut out = Ahead {
        generation: run.generation(),
        from,
        lines: (ids.iter())
            .map(|id| Line {
                body: id.clone(),
                points: Vec::new(),
            })
            .collect(),
        ..Ahead::default()
    };
    let Some(whole) = time::step(seconds).filter(|s| *s > 0) else {
        return out;
    };
    let points = points.clamp(2, 4096) as i64;
    let cap_each = (cap / points as u64).max(1);
    for k in 0..points {
        let target = from + (i128::from(whole) * i128::from(k) / i128::from(points - 1)) as i64;
        let want = target - copy.epoch().step;
        let went = copy.go(want, cap_each);
        if went.steps < want {
            out.ends = Some(match copy.halted() {
                Some(halt) => halt.why.clone(),
                None => "looking further takes too long: look less far ahead".into(),
            });
            break;
        }
        let epoch = copy.epoch();
        let at = |id: &str| match copy.sample(id, epoch) {
            Answer::Known(s) => Some(s.at),
            _ => None,
        };
        let middle = match around {
            Some(id) => at(id),
            None => Some(blockloom_planet::place::Place::ZERO),
        };
        let Some(middle) = middle else { break };
        for line in &mut out.lines {
            if let Some(way) = at(&line.body).and_then(|p| p.from(&middle, f64::MAX)) {
                line.points.push(way.to_array());
            }
        }
    }
    out.seconds = time::seconds(copy.epoch().step - from);
    for event in copy.events().filter(|e| e.at > from * PARTS) {
        let say = match &event.what {
            What::Merged(m) => format!("{} goes into {}", m.gone.join(" and "), m.into),
            What::Phase { star, phase } => format!("{star} becomes {phase}"),
            What::Ice { body, bands } => format!("Ice changes in {bands} bands of {body}"),
            What::Changed { .. } => continue,
        };
        out.happens.push((long(event.at - from * PARTS), say));
    }
    if let Some(halt) = copy.halted() {
        out.happens
            .push((long(halt.at - from * PARTS), halt.why.clone()));
    }
    out
}

/// A time in which something stands before a star.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Eclipse {
    /// Seconds from now.
    pub begins: f64,
    pub ends: f64,
    /// When least of the light is left, and how much, 0 to 1.
    pub deepest: f64,
    pub left: f64,
}

/// Less than this much of the light kept off is a speck that nobody sees.
const SPECK: f64 = 0.001;

/// The next eclipse a place on the ground sees while its sun is up. None
/// within `seconds` when there is none, and an error when that can't be
/// told.
pub fn next_eclipse(
    run: &Run,
    body: &str,
    at: [f64; 2],
    seconds: f64,
    cap: Work,
) -> Result<Option<Eclipse>, String> {
    Ok(eclipses(run, body, at, seconds, 1, cap)?.pop())
}

/// The next eclipses there, at most so many. Something so small before the
/// star that it takes less than a thousandth of the light is left out.
pub fn eclipses(
    run: &Run,
    body: &str,
    at: [f64; 2],
    seconds: f64,
    most: usize,
    cap: Work,
) -> Result<Vec<Eclipse>, String> {
    let mut all = Vec::new();
    let mut copy = run.imagine();
    copy.pause(false);
    let start = copy.epoch().step * PARTS;
    let end = start + time::floor(seconds).ok_or("that is too far ahead")?;
    let way = way(at);
    let mut spent = 0;
    let mut now = start;
    let mut open: Option<(Fine, Fine, f64)> = None;
    let eclipse = |o: &(Fine, Fine, f64), ends: Fine| Eclipse {
        begins: long(o.0 - start),
        ends: long(ends - start),
        deepest: long(o.1 - start),
        left: o.2,
    };
    while now < end {
        // A little at a time, so that what is kept of the past reaches back.
        let want = ((end - now) / PARTS).clamp(1, i64::from(time::RATE));
        let went = copy.go(want, cap);
        spent += went.work;
        if went.steps == 0 {
            return Err(match copy.halted() {
                Some(halt) => halt.why.clone(),
                None => "looking further takes too long: look less far ahead".into(),
            });
        }
        let mut from = now;
        now = copy.epoch().step * PARTS;
        while from < now {
            let gone = || "its light can't be worked out".to_string();
            let view =
                crate::run::View::new(&copy.paths, &copy.entries, from, now).ok_or_else(gone)?;
            let to = now.min(view.end);
            let Some(k) = view.index(body) else {
                return Err("it isn't in the star system any more".into());
            };
            let breaks = (light::Look::new(&view, k, from, to))
                .and_then(|look| look.touches(way))
                .ok_or_else(gone)?;
            for pair in breaks.windows(2) {
                let (a, b) = (pair[0], pair[1]);
                let looks = 8;
                let mut least = (a, 1.0f64);
                for n in 0..looks {
                    let t = a + (b - a) * (2 * n + 1) / (2 * looks);
                    let [light, clear] = light::now(&view, k, way, t).ok_or_else(gone)?;
                    let share = if clear > 0.0 { light / clear } else { 1.0 };
                    if share < least.1 {
                        least = (t, share);
                    }
                }
                let covered = least.1 < 1.0 - 1e-9;
                match (&mut open, covered) {
                    (None, true) => open = Some((a, least.0, least.1)),
                    (Some(o), true) if least.1 < o.2 => (o.1, o.2) = (least.0, least.1),
                    (Some(o), false) => {
                        if o.2 < 1.0 - SPECK {
                            all.push(eclipse(o, a));
                        }
                        open = None;
                        if all.len() >= most {
                            return Ok(all);
                        }
                    }
                    _ => {}
                }
            }
            from = to;
        }
        if spent > cap {
            // What was found so far is still so.
            if !all.is_empty() {
                return Ok(all);
            }
            return Err("looking further takes too long: look less far ahead".into());
        }
    }
    all.extend(open.filter(|o| o.2 < 1.0 - SPECK).map(|o| eclipse(&o, end)));
    Ok(all)
}

/// Seconds from noon to noon for a body that goes round another, its turning
/// and its round taken together. None where the sun never moves on.
pub fn noon_to_noon(day: f64, round: f64) -> Option<f64> {
    let pace = (if day == 0.0 { 0.0 } else { 1.0 / day }) - 1.0 / round;
    (pace.abs() > 1e-15).then(|| 1.0 / pace.abs())
}

/// The middle of mass of some bodies, for a picture of a system.
pub fn middle(run: &Run) -> DVec3 {
    let Some((front, matter, _)) = run.front_now() else {
        return DVec3::ZERO;
    };
    let mass: f64 = matter.iter().map(|m| m.mass).sum();
    (front.places.iter().zip(matter.iter()))
        .map(|(p, m)| p.rounded() * (m.mass / mass))
        .sum()
}
