//! What the editor's Living world panel is told. Nothing is worked out while
//! nobody looks, and LAN guests are never sent it.

use super::*;
use blockloom_core::living::view::Report;

/// Fixed steps between looks.
const EVERY: u64 = 12;

#[derive(Resource, Default)]
pub(crate) struct LivingReport {
    pub report: Option<Box<Report>>,
    /// Moves when `report` does.
    pub revision: u64,
    steps: u64,
}

impl LivingReport {
    pub fn set(&mut self, report: Option<Box<Report>>) {
        if self.report != report {
            self.report = report;
            self.revision += 1;
        }
    }
}

pub(super) fn report(engine: NonSend<Engine>, living: Res<Living>, mut said: ResMut<LivingReport>) {
    let watch = &engine.living_watch;
    // A built game has nobody to show it to.
    if !watch.on || !engine.running || engine.link.is_some() {
        if said.report.is_some() {
            said.set(None);
        }
        return;
    }
    said.steps += 1;
    if !said.steps.is_multiple_of(EVERY) {
        return;
    }
    let mut report = Report::default();
    if let Some(open) = &living.open {
        let mut world = lock(&open.world);
        report = world.report(&watch.focus);
        for region in &mut report.overview.regions {
            region.near = blockloom_core::living::Id::parse(&region.id)
                .ok()
                .and_then(|id| world.state().region(&id))
                .is_some_and(|at| open.near.is_near(at));
        }
        open.bodies.tell(&world, &mut report);
    }
    report.overview.trouble.clone_from(&living.trouble);
    report.overview.repaired.clone_from(&living.repaired);
    said.set(Some(Box::new(report)));
}
