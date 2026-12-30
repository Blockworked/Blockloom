//! What the editor's Machines panel is told of a running machine. Nothing is
//! worked out while nobody looks, and LAN guests are never sent it.

use super::Machines;
use crate::engine::Engine;
use bevy::prelude::*;
use blockloom_core::machine::sense::Watched;
use blockloom_core::sense;

/// Fixed steps between looks.
const EVERY: u64 = 6;
/// The happenings that are kept to show.
const LINES: usize = 40;

#[derive(Resource, Default)]
pub(crate) struct MachineReport {
    pub report: Option<Box<Watched>>,
    /// Moves when `report` does.
    pub revision: u64,
    steps: u64,
}

impl MachineReport {
    pub fn set(&mut self, report: Option<Box<Watched>>) {
        if self.report != report {
            self.report = report;
            self.revision += 1;
        }
    }
}

pub(super) fn report(
    engine: NonSend<Engine>,
    machines: Res<Machines>,
    mut said: ResMut<MachineReport>,
) {
    let watched = engine.machine_watch.machine.as_ref();
    // A built game has nobody to show it to.
    let Some(id) = watched.filter(|_| engine.running && engine.link.is_none()) else {
        if said.report.is_some() {
            said.set(None);
        }
        return;
    };
    said.steps += 1;
    if !said.steps.is_multiple_of(EVERY) {
        return;
    }
    let view = sense::read(|s| s.machines.views.get(id).cloned());
    let log: Vec<String> = (machines.log.iter())
        .filter(|(machine, _)| machine == id)
        .map(|(_, event)| event.text.clone())
        .collect();
    said.set(view.map(|view| {
        Box::new(Watched {
            machine: id.clone(),
            view,
            log: log[log.len().saturating_sub(LINES)..].to_vec(),
        })
    }));
}
