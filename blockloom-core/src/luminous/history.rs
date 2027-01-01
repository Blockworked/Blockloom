//! What has started on each body, and when: the one record that every look,
//! light and block goes by, and that a save keeps.

use super::{GlowEvent, LuminousBody};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Starts of one event that are remembered.
const KEPT: usize = 16;

/// An event started on a body.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Start {
    /// The event's id.
    pub event: String,
    /// Seconds on the clock.
    pub at: f64,
}

/// The clock and everything that started on it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct History {
    /// Seconds.
    pub clock: f64,
    /// By body.
    pub started: BTreeMap<String, Vec<Start>>,
}

impl History {
    /// Writes down what the clock has reached on a body since it was last
    /// asked, however far it went. Says whether anything was new.
    pub fn reach(&mut self, id: &str, body: &LuminousBody) -> bool {
        let mut any = false;
        for event in &body.events {
            let at = f64::from(event.at);
            // One that was told already keeps the time it happened at, and
            // moving its time in the editor doesn't make it happen twice.
            if !event.on_cue && at <= self.clock && self.starts(id, &event.id).next().is_none() {
                self.write(id, event, at);
                any = true;
            }
        }
        any
    }

    /// Starts an event now, again if it did before.
    pub fn start(&mut self, id: &str, event: &GlowEvent) {
        self.write(id, event, self.clock);
    }

    fn write(&mut self, id: &str, event: &GlowEvent, at: f64) {
        let list = self.started.entry(id.to_string()).or_default();
        let same = |s: &Start| s.event == event.id;
        if list.iter().any(|s| same(s) && s.at == at) {
            return;
        }
        if list.iter().filter(|s| same(s)).count() >= KEPT
            && let Some(first) = list.iter().position(same)
        {
            list.remove(first);
        }
        list.push(Start {
            event: event.id.clone(),
            at,
        });
    }

    /// Forgets that an event ever started, or every event on the body. One
    /// that goes by the clock starts again once the clock is past its time.
    pub fn forget(&mut self, id: &str, event: Option<&str>) {
        if let Some(list) = self.started.get_mut(id) {
            list.retain(|s| event.is_some_and(|event| s.event != event));
            if list.is_empty() {
                self.started.remove(id);
            }
        }
    }

    fn starts<'a>(&'a self, id: &str, event: &'a str) -> impl Iterator<Item = f64> + 'a {
        let list = self.started.get(id).map(Vec::as_slice);
        list.unwrap_or_default()
            .iter()
            .filter(move |s| s.event == event)
            .map(|s| s.at)
    }

    /// The share of its hottest an event gives off now. Where it started more
    /// than once the hottest counts.
    pub fn heat(&self, id: &str, event: &GlowEvent) -> f64 {
        self.starts(id, &event.id)
            .map(|at| event.curve(self.clock - at))
            .fold(0.0, f64::max)
    }

    /// How much of its mark is there: all of it once it has been its hottest.
    pub fn marked(&self, id: &str, event: &GlowEvent) -> f64 {
        self.starts(id, &event.id)
            .filter(|at| *at <= self.clock)
            .map(|at| {
                let rise = f64::from(event.rise);
                if rise > 0.0 {
                    ((self.clock - at) / rise).min(1.0)
                } else {
                    1.0
                }
            })
            .fold(0.0, f64::max)
    }
}
