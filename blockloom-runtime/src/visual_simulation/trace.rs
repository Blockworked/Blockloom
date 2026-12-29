//! Local player profile only. No timings or other owners' work reach a graph.

use super::Chain;
use bevy::prelude::Resource;
use blockloom_core::simulation::Budget;
use serde_json::{Value, json};
use std::collections::VecDeque;
use web_time::Instant;

#[derive(Resource, Default)]
pub(crate) struct Trace(Option<Run>);

#[derive(Default)]
struct Run {
    plan: Option<(String, Budget)>,
    hidden: bool,
    requested: Option<Instant>,
    gpu_steps: u64,
    cpu_steps: u64,
    longest_wait: u32,
    latency: VecDeque<f64>,
    work: VecDeque<f64>,
}

fn record(series: &mut VecDeque<f64>, start: Instant) {
    if series.len() == 256 {
        series.pop_front();
    }
    series.push_back(start.elapsed().as_secs_f64() * 1000.);
}

impl Trace {
    pub(super) fn reset(&mut self, attached: bool, chain: Option<&Chain>) {
        self.0 = attached.then(|| Run {
            plan: chain.map(|c| (c.plan.revision.clone(), c.plan.budget)),
            hidden: chain.is_none(),
            ..Run::default()
        });
    }

    pub(super) fn requested(&mut self, start: Instant) {
        if let Some(run) = &mut self.0 {
            run.requested = Some(start);
        }
    }

    pub(super) fn hide(&mut self) {
        if let Some(run) = &mut self.0 {
            run.hidden = true;
            run.requested = None;
        }
    }

    pub(super) fn published(&mut self, gpu: bool, age: u32, start: Instant) {
        let Some(run) = &mut self.0 else { return };
        let requested = run.requested.take();
        record(&mut run.work, start);
        if gpu {
            run.gpu_steps += 1;
            run.longest_wait = run.longest_wait.max(age);
            if let Some(when) = requested {
                record(&mut run.latency, when);
            }
        } else {
            run.cpu_steps += 1;
        }
    }

    pub(crate) fn summary(&self) -> Option<Value> {
        let run = self.0.as_ref()?;
        let stats =
            |v: &VecDeque<f64>| crate::profile::stats(&v.iter().copied().collect::<Vec<_>>());
        Some(json!({
            "revision": run.plan.as_ref().map(|(revision, _)| revision),
            "budget": run.plan.as_ref().map(|(_, budget)| budget),
            "hidden": run.hidden,
            "pending": run.requested.is_some(),
            "gpu_checked_steps": run.gpu_steps,
            "cpu_steps": run.cpu_steps,
            "max_gpu_wait_updates": run.longest_wait,
            "gpu_request_to_publish_ms": stats(&run.latency),
            "publish_work_ms": stats(&run.work),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn traces_are_bounded_and_only_count_committed_gpu_answers() {
        let mut trace = Trace(Some(Run::default()));
        for step in 0..300 {
            trace.requested(Instant::now());
            trace.published(step != 299, 4, Instant::now());
        }
        assert_eq!(trace.0.as_ref().unwrap().latency.len(), 256);
        assert_eq!(trace.0.as_ref().unwrap().work.len(), 256);
        trace.requested(Instant::now());
        assert_eq!(trace.summary().unwrap()["pending"], true);
        trace.hide();
        let row = trace.summary().unwrap();
        assert_eq!(row["pending"], false);
        assert_eq!(row["hidden"], true);
        assert_eq!(row["gpu_checked_steps"], 299);
        assert_eq!(row["cpu_steps"], 1);
        trace.reset(true, None);
        assert_eq!(trace.summary().unwrap()["gpu_checked_steps"], 0);
        trace.reset(false, None);
        assert!(trace.summary().is_none());
    }
}
