//! Low-frequency, session-local readings from XR_META_performance_metrics.

use bevy::prelude::*;
use bevy_mod_openxr::session::OxrSession;
use blockloom_core::quality::VrPerformance;
use openxr::sys::{
    Path, PerformanceMetricsCounterFlagsMETA as Flags, PerformanceMetricsCounterMETA as Counter,
    PerformanceMetricsCounterUnitMETA as Unit, PerformanceMetricsStateMETA as State,
    Result as XrResult,
};

#[derive(Default)]
pub(super) struct Counters {
    probed: bool,
    cpu: Option<Path>,
    gpu: Option<Path>,
    drops: Option<Path>,
}

impl Counters {
    // Missing extensions can use FPS alone. Wait for any advertised timings to be valid.
    pub(super) fn fits(&self, sample: &VrPerformance, budget_ms: f32) -> bool {
        let fits = |ms: f32, path: Option<Path>| {
            (ms == 0.0 && path.is_none()) || (ms > 0.0 && ms <= budget_ms)
        };
        fits(sample.cpu_ms, self.cpu) && fits(sample.gpu_ms, self.gpu)
    }

    fn probe(&mut self, session: &OxrSession) {
        self.probed = true;
        let instance = session.instance();
        let Some(api) = &instance.exts().meta_performance_metrics else {
            return;
        };
        let list = api.enumerate_performance_metrics_counter_paths;
        let mut count = 0;
        // SAFETY: the first call has zero capacity. The second owns count path slots.
        let result = unsafe { list(instance.as_raw(), 0, &mut count, std::ptr::null_mut()) };
        if result != XrResult::SUCCESS || !(1..=4096).contains(&count) {
            return;
        }
        let mut paths = vec![Path::NULL; count as usize];
        let result = unsafe { list(instance.as_raw(), count, &mut count, paths.as_mut_ptr()) };
        if result != XrResult::SUCCESS {
            return;
        }
        let find = |path| {
            instance
                .string_to_path(path)
                .ok()
                .filter(|p| paths.contains(p))
        };
        let cpu = find("/perfmetrics_meta/app/cpu_frametime");
        let gpu = find("/perfmetrics_meta/app/gpu_frametime");
        let drops = find("/perfmetrics_meta/compositor/dropped_frame_count");
        if cpu.is_none() && gpu.is_none() && drops.is_none() {
            return;
        }
        let state = State {
            ty: State::TYPE,
            next: std::ptr::null(),
            enabled: true.into(),
        };
        // SAFETY: the state is valid for this call on the owning session.
        let result = unsafe { (api.set_performance_metrics_state)(session.as_raw(), &state) };
        if result == XrResult::SUCCESS {
            self.cpu = cpu;
            self.gpu = gpu;
            self.drops = drops;
        } else {
            warn!("OpenXR display: Meta metrics unavailable ({result}), using frame timing");
        }
    }

    pub(super) fn sample(&mut self, session: &OxrSession, out: &mut VrPerformance) {
        if !self.probed {
            self.probe(session);
        }
        let Some(api) = &session.instance().exts().meta_performance_metrics else {
            return;
        };
        let read = |path: Option<Path>| -> Option<Counter> {
            let mut counter = Counter {
                ty: Counter::TYPE,
                next: std::ptr::null(),
                counter_flags: Flags::EMPTY,
                counter_unit: Unit::GENERIC,
                uint_value: 0,
                float_value: 0.0,
            };
            // SAFETY: the path was enumerated on this instance and the output is initialized.
            let result = unsafe {
                (api.query_performance_metrics_counter)(session.as_raw(), path?, &mut counter)
            };
            (result == XrResult::SUCCESS).then_some(counter)
        };
        out.cpu_ms = read(self.cpu).and_then(milliseconds).unwrap_or_default();
        out.gpu_ms = read(self.gpu).and_then(milliseconds).unwrap_or_default();
        out.dropped_frames = read(self.drops)
            .filter(|v| v.counter_flags.contains(Flags::UINT_VALUE_VALID))
            .map(|v| v.uint_value)
            .unwrap_or_default();
    }
}

fn milliseconds(v: Counter) -> Option<f32> {
    (v.counter_unit == Unit::MILLISECONDS
        && v.counter_flags.contains(Flags::FLOAT_VALUE_VALID)
        // The runtime can report an unsigned timestamp wrap on resume.
        && (0.0..=1000.0).contains(&v.float_value))
    .then_some(v.float_value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wait_for_advertised_timers_but_allow_headsets_without_them() {
        let mut counters = Counters::default();
        let mut sample = VrPerformance::default();
        assert!(counters.fits(&sample, 8.0));
        counters.gpu = Some(Path::from_raw(5));
        assert!(!counters.fits(&sample, 8.0));
        sample.gpu_ms = 7.0;
        assert!(counters.fits(&sample, 8.0));
        counters.cpu = Some(Path::from_raw(6));
        assert!(!counters.fits(&sample, 8.0));
        sample.cpu_ms = 7.5;
        assert!(counters.fits(&sample, 8.0));
    }

    #[test]
    fn only_valid_app_timings_reach_the_resolution_controller() {
        let counter = Counter {
            ty: Counter::TYPE,
            next: std::ptr::null(),
            counter_flags: Flags::FLOAT_VALUE_VALID,
            counter_unit: Unit::MILLISECONDS,
            uint_value: 0,
            float_value: 5.25,
        };
        assert_eq!(milliseconds(counter), Some(5.25));
        for bad in [f32::NAN, f32::INFINITY, -1.0, 18_446_744_027_136.0] {
            assert_eq!(
                milliseconds(Counter {
                    float_value: bad,
                    ..counter
                }),
                None
            );
        }
        assert_eq!(
            milliseconds(Counter {
                counter_unit: Unit::GENERIC,
                ..counter
            }),
            None
        );
        assert_eq!(
            milliseconds(Counter {
                counter_flags: Flags::UINT_VALUE_VALID,
                ..counter
            }),
            None
        );
    }
}
