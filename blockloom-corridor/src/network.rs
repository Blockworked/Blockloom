//! Corridors that say where they join, as one graph to find a way through.
//! Only a stated join connects two: a bridge over a road is no junction.

use crate::profile::Flow;
use crate::track::Track;
use blockloom_schema_derive::Schema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BinaryHeap};

/// Which end of a corridor a [`Join`] is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, Schema)]
pub enum JoinEnd {
    #[default]
    End,
    Start,
}

/// Ties one end of a corridor to a place on another.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, Schema)]
#[serde(default)]
pub struct Join {
    /// The end of this corridor that joins.
    #[schema(label = "This end")]
    pub end: JoinEnd,
    /// The corridor it joins, by actor.
    #[schema(actor)]
    pub to: String,
    /// Metres along that corridor, as big as it stands. Past its end means
    /// its end.
    #[schema(label = "At", unit = "m", min = 0)]
    pub at: f32,
}

/// One corridor as a graph sees it.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub length: f64,
    pub closed: bool,
    /// Whether it may be travelled from its start, and back to it.
    pub forward: bool,
    pub backward: bool,
    pub joins: Vec<Join>,
}

impl Line {
    /// A corridor `scale` times its own size, going the ways its lanes do.
    /// One with no lanes goes both.
    pub fn of(track: &Track, joins: &[Join], scale: f64) -> Self {
        let goes = |way: Flow| {
            let lanes = track.lanes();
            lanes.is_empty() || lanes.iter().any(|l| l.flow == way || l.flow == Flow::Both)
        };
        Self {
            length: track.length() * scale,
            closed: track.is_closed(),
            forward: goes(Flow::Ahead),
            backward: goes(Flow::Back),
            joins: joins.to_vec(),
        }
    }
}

/// A stretch of one corridor on the way somewhere, in metres along it.
#[derive(Debug, Clone, PartialEq)]
pub struct Leg {
    pub corridor: String,
    pub from: f64,
    pub to: f64,
    /// Goes through the join of a closed corridor.
    pub round: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Network {
    lines: BTreeMap<String, Line>,
    /// Places on each corridor where something joins, in order.
    stops: BTreeMap<String, Vec<f64>>,
    /// Pairs of places that are the same place.
    ties: BTreeMap<(String, usize), Vec<(String, usize)>>,
}

const SAME: f64 = 1e-3;

impl Network {
    pub fn new(lines: BTreeMap<String, Line>) -> Self {
        let mut stops: BTreeMap<String, Vec<f64>> = lines
            .iter()
            .map(|(name, line)| (name.clone(), vec![0.0, line.length]))
            .collect();
        let joined = |name: &str, line: &Line, join: &Join| -> Option<(f64, String, f64)> {
            let there = lines.get(&join.to)?;
            if join.to == name || line.closed {
                return None;
            }
            let here = match join.end {
                JoinEnd::Start => 0.0,
                JoinEnd::End => line.length,
            };
            Some((
                here,
                join.to.clone(),
                f64::from(join.at).clamp(0.0, there.length),
            ))
        };
        let ways: Vec<(String, f64, String, f64)> = lines
            .iter()
            .flat_map(|(name, line)| {
                line.joins
                    .iter()
                    .filter_map(|join| joined(name, line, join))
                    .map(|(here, to, there)| (name.clone(), here, to, there))
                    .collect::<Vec<_>>()
            })
            .collect();
        for (_, _, to, there) in &ways {
            stops.get_mut(to).expect("a known corridor").push(*there);
        }
        for list in stops.values_mut() {
            list.sort_by(f64::total_cmp);
            list.dedup_by(|a, b| (*a - *b).abs() < SAME);
        }
        let find = |name: &str, at: f64| {
            stops[name]
                .iter()
                .position(|s| (s - at).abs() < SAME)
                .unwrap_or(0)
        };
        let mut ties: BTreeMap<(String, usize), Vec<(String, usize)>> = BTreeMap::new();
        for (name, here, to, there) in &ways {
            let a = (name.clone(), find(name, *here));
            let b = (to.clone(), find(to, *there));
            ties.entry(a.clone()).or_default().push(b.clone());
            ties.entry(b).or_default().push(a);
        }
        Self { lines, stops, ties }
    }

    pub fn line(&self, name: &str) -> Option<&Line> {
        self.lines.get(name)
    }

    /// The shortest way from one place to another, both a corridor and metres
    /// along it. `None` when no join leads there.
    pub fn route(&self, from: (&str, f64), to: (&str, f64)) -> Option<Vec<Leg>> {
        let (start, goal) = (self.lines.get(from.0)?, self.lines.get(to.0)?);
        let (at, end) = (
            from.1.clamp(0.0, start.length),
            to.1.clamp(0.0, goal.length),
        );
        // Straight there on the same corridor, if that is allowed.
        let direct = (from.0 == to.0)
            .then(|| self.span(from.0, at, end))
            .flatten();
        let mut best: BTreeMap<(String, usize), f64> = BTreeMap::new();
        let mut came: BTreeMap<(String, usize), Option<(String, usize)>> = BTreeMap::new();
        let mut open: BinaryHeap<Open> = BinaryHeap::new();
        for i in 0..self.stops[from.0].len() {
            if let Some((cost, _)) = self.span(from.0, at, self.stops[from.0][i]) {
                let key = (from.0.to_owned(), i);
                best.insert(key.clone(), cost);
                came.insert(key.clone(), None);
                open.push(Open(cost, key));
            }
        }
        let mut found = direct.map(|(cost, _)| (cost, None));
        while let Some(Open(cost, key)) = open.pop() {
            if best.get(&key).is_some_and(|b| cost > *b) {
                continue;
            }
            if found.as_ref().is_some_and(|(b, _)| cost >= *b) {
                break;
            }
            if key.0 == to.0
                && let Some((more, _)) = self.span(to.0, self.stops[to.0][key.1], end)
                && found.as_ref().is_none_or(|(b, _)| cost + more < *b)
            {
                found = Some((cost + more, Some(key.clone())));
            }
            let here = self.stops[&key.0][key.1];
            let ties = self.ties.get(&key).into_iter().flatten();
            let next: Vec<((String, usize), f64)> = ties
                .map(|tie| (tie.clone(), 0.0))
                .chain((0..self.stops[&key.0].len()).filter_map(|i| {
                    let (more, _) = self.span(&key.0, here, self.stops[&key.0][i])?;
                    Some(((key.0.clone(), i), more))
                }))
                .collect();
            for (to, more) in next {
                let cost = cost + more;
                if best.get(&to).is_none_or(|b| cost < *b) {
                    best.insert(to.clone(), cost);
                    came.insert(to.clone(), Some(key.clone()));
                    open.push(Open(cost, to));
                }
            }
        }
        let (_, last) = found?;
        let mut points = vec![(to.0.to_owned(), end)];
        let mut key = last;
        while let Some(k) = key {
            points.push((k.0.clone(), self.stops[&k.0][k.1]));
            key = came.get(&k).cloned().flatten();
        }
        points.push((from.0.to_owned(), at));
        points.reverse();
        let mut legs: Vec<Leg> = Vec::new();
        for pair in points.windows(2) {
            let ((a, from), (b, to)) = (&pair[0], &pair[1]);
            if a != b || (from - to).abs() < SAME {
                continue;
            }
            let round = self.span(a, *from, *to)?.1;
            match legs.last_mut() {
                Some(leg)
                    if leg.corridor == *a
                        && !leg.round
                        && !round
                        && (leg.to >= leg.from) == (to >= from) =>
                {
                    leg.to = *to;
                }
                _ => legs.push(Leg {
                    corridor: a.clone(),
                    from: *from,
                    to: *to,
                    round,
                }),
            }
        }
        Some(legs)
    }

    /// How far it is between two places of one corridor, and whether the way
    /// goes round through its join.
    fn span(&self, name: &str, from: f64, to: f64) -> Option<(f64, bool)> {
        let line = &self.lines[name];
        let ahead = to - from;
        if ahead.abs() < SAME {
            return Some((0.0, false));
        }
        let mut ways = Vec::new();
        if line.forward {
            if ahead > 0.0 {
                ways.push((ahead, false));
            } else if line.closed {
                ways.push((ahead + line.length, true));
            }
        }
        if line.backward {
            if ahead < 0.0 {
                ways.push((-ahead, false));
            } else if line.closed {
                ways.push((line.length - ahead, true));
            }
        }
        ways.into_iter().min_by(|a, b| a.0.total_cmp(&b.0))
    }
}

struct Open(f64, (String, usize));

impl PartialEq for Open {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for Open {}

impl PartialOrd for Open {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Open {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        other
            .0
            .total_cmp(&self.0)
            .then_with(|| other.1.cmp(&self.1))
    }
}
