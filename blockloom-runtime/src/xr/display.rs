//! Optional display and performance controls on the player's OpenXR session.

use super::{FrameMeter, Headset};
use crate::module::BlockloomModule;
use crate::quality::Scaling;
use bevy::prelude::*;
use bevy_mod_openxr::poll_events::{OxrEventHandlerExt, OxrEventIn};
use bevy_mod_openxr::resources::OxrFrameState;
use bevy_mod_openxr::session::OxrSession;
use bevy_mod_xr::session::XrSessionCreated;
use blockloom_core::quality::{VrMode, VrPerformance};
use openxr::{PerfSettingsDomainEXT as Domain, PerfSettingsLevelEXT as Level};

mod metrics;

pub(super) struct DisplayPlugin;

impl BlockloomModule for DisplayPlugin {
    fn name(&self) -> &'static str {
        "OpenXR display"
    }

    fn openxr_extensions(&self, _: &World) -> openxr::ExtensionSet {
        let mut exts = openxr::ExtensionSet::default();
        exts.fb_display_refresh_rate = true;
        exts.ext_performance_settings = true;
        #[cfg(target_os = "android")]
        {
            exts.khr_android_thread_settings = true;
        }
        exts
    }

    fn build(&self, app: &mut App) {
        #[cfg(target_os = "android")]
        {
            // Capture android_main before Bevy can dispatch a system to a worker.
            // SAFETY: gettid takes no arguments and returns the calling thread's ID.
            let tid = unsafe { libc::gettid() } as u32;
            app.add_systems(XrSessionCreated, move |session: Res<OxrSession>| {
                main_thread(&session, tid);
            });
        }
        app.init_resource::<Display>()
            .add_systems(XrSessionCreated, start)
            .add_oxr_event_handler(event)
            .add_systems(PreUpdate, update.after(crate::quality::feedback));
    }
}

#[cfg(target_os = "android")]
fn main_thread(session: &OxrSession, tid: u32) {
    let Some(api) = &session.instance().exts().khr_android_thread_settings else {
        return;
    };
    // SAFETY: the session and its activity thread live throughout this callback.
    let result = unsafe {
        (api.set_android_application_thread)(
            session.as_raw(),
            openxr::AndroidThreadTypeKHR::APPLICATION_MAIN,
            tid,
        )
    };
    if result == openxr::sys::Result::SUCCESS {
        info!("OpenXR display: registered the Android main thread");
    } else {
        warn!("OpenXR display: thread hint declined ({result}), keeping default scheduling");
    }
}

#[derive(Resource, Default)]
struct Display {
    rates: Vec<f32>,
    focused: bool,
    resumed: bool,
    ready_samples: Option<u8>,
    mode: Option<(VrMode, u16)>,
    last_request: Option<f32>,
    current: Option<f32>,
    hot: [bool; 2],
    level: Option<Level>,
    meter: FrameMeter,
    counters: metrics::Counters,
    load: Load,
}

fn supported(mut rates: Vec<f32>) -> Vec<f32> {
    rates.retain(|rate| rate.is_finite() && *rate > 0.0);
    rates.sort_by(f32::total_cmp);
    rates.dedup();
    rates
}

// Pass the runtime's exact float back, including fractional rates.
fn pick(rates: &[f32], target: f32) -> Option<f32> {
    rates
        .iter()
        .rev()
        .copied()
        .find(|rate| *rate <= target + 0.1)
}

fn start(session: Res<OxrSession>, mut state: ResMut<Display>, mut headset: ResMut<Headset>) {
    *state = default();
    *headset = default();
    let exts = session.instance().exts();
    if exts.fb_display_refresh_rate.is_some() {
        match session.enumerate_display_refresh_rates() {
            Ok(rates) => state.rates = supported(rates),
            Err(error) => {
                warn!("OpenXR: could not list refresh rates ({error}), using the headset default")
            }
        }
        state.current = current_rate(&session);
    }
    headset.performance.max_hz = state.rates.last().copied().unwrap_or_default();
    info!(
        "OpenXR display: rates {:?}, active {:?}, performance hints {}, Meta metrics {}",
        state.rates,
        state.current,
        exts.ext_performance_settings.is_some(),
        exts.meta_performance_metrics.is_some()
    );
}

fn current_rate(session: &OxrSession) -> Option<f32> {
    session
        .get_display_refresh_rate()
        .ok()
        .filter(|hz| hz.is_finite() && *hz > 0.0)
}

fn event(event: OxrEventIn, mut state: ResMut<Display>, mut headset: ResMut<Headset>) {
    match *event {
        openxr::Event::SessionStateChanged(change) => {
            let focused = change.state() == openxr::SessionState::FOCUSED;
            if state.focused == focused {
                return;
            }
            state.focused = focused;
            state.resumed = focused;
            state.ready_samples = focused.then_some(0);
            state.meter = default();
            state.load.reset_samples();
            headset.performance = VrPerformance {
                max_hz: state.rates.last().copied().unwrap_or_default(),
                ..default()
            };
        }
        openxr::Event::DisplayRefreshRateChangedFB(change) => {
            let hz = change.to_display_refresh_rate();
            if hz.is_finite() && hz > 0.0 {
                state.current = Some(hz);
                state.ready_samples = state.ready_samples.map(|_| 0);
                state.meter = default();
                state.load.reset_samples();
                headset.performance = VrPerformance {
                    refresh_hz: hz,
                    max_hz: state.rates.last().copied().unwrap_or_default(),
                    ..default()
                };
                info!("OpenXR display: active {hz} Hz");
            }
        }
        openxr::Event::PerfSettingsEXT(change)
            if change.sub_domain() == openxr::PerfSettingsSubDomainEXT::THERMAL =>
        {
            let index = usize::from(change.domain() == Domain::GPU);
            state.hot[index] =
                change.to_level() != openxr::PerfSettingsNotificationLevelEXT::NORMAL;
            if state.hot[index] {
                state.ready_samples = Some(0);
            }
            info!(
                "OpenXR display: {:?} thermal {:?}",
                change.domain(),
                change.to_level()
            );
        }
        _ => {}
    }
}

fn hint(session: &OxrSession, level: Level) {
    let Some(api) = &session.instance().exts().ext_performance_settings else {
        return;
    };
    for domain in [Domain::CPU, Domain::GPU] {
        // SAFETY: the function table belongs to this session's instance.
        let result =
            unsafe { (api.perf_settings_set_performance_level)(session.as_raw(), domain, level) };
        if result != openxr::sys::Result::SUCCESS {
            warn!(
                "OpenXR display: {domain:?} hint declined ({result:?}), leaving control with the runtime"
            );
        }
    }
}

#[derive(Default)]
struct Load {
    ceiling: Option<f32>,
    slow_seconds: u8,
    stalled_seconds: u8,
    warmup: u8,
}

impl Load {
    fn reset_samples(&mut self) {
        self.slow_seconds = 0;
        self.stalled_seconds = 0;
        self.warmup = 2;
    }

    /// Give dynamic resolution time to settle. Keep a lower ceiling until
    /// the player changes modes, so rates cannot oscillate every few seconds.
    fn sample(&mut self, rates: &[f32], hz: f32, fps: f32, at_floor: bool) {
        if hz <= 0.0 || fps <= 0.0 || !hz.is_finite() || !fps.is_finite() {
            self.reset_samples();
            return;
        }
        // Quest can pace the first frames after waking at 20 FPS. Still undo a bad 120 Hz switch fast.
        let high = hz > 90.1;
        self.stalled_seconds = if (high || self.warmup == 0) && fps < hz * 0.5 {
            self.stalled_seconds + 1
        } else {
            0
        };
        self.slow_seconds = if self.warmup == 0 && fps < hz * 0.97 {
            self.slow_seconds + 1
        } else {
            0
        };
        self.warmup = self.warmup.saturating_sub(1);
        let stalled = self.stalled_seconds >= if high { 1 } else { 2 };
        if stalled || self.slow_seconds >= if at_floor { 4 } else { 6 } {
            let limit = hz.min(self.ceiling.unwrap_or(hz));
            if let Some(hz) = pick(rates, limit - 1.0) {
                self.ceiling = Some(hz);
                info!("OpenXR display: lowering target to {hz} Hz after sustained missed frames");
            }
            self.reset_samples();
        }
    }
}

impl Display {
    fn request(&mut self, target: f32, resumed: bool) -> Option<f32> {
        let request = pick(&self.rates, target).unwrap_or(0.0);
        let previous = self.last_request.replace(request);
        // Release an actual preference, even if it changed while unfocused.
        if request == 0.0 {
            return previous.filter(|hz| *hz != 0.0).map(|_| 0.0);
        }
        let lost = resumed && self.current.is_none_or(|hz| (hz - request).abs() > 0.1);
        (lost || previous != Some(request)).then_some(request)
    }

    fn configure(&mut self, session: &OxrSession, scaling: &Scaling) {
        let resumed = std::mem::take(&mut self.resumed);
        let mode = scaling.settings.vr_mode;
        let desired = scaling.settings.requested_hz();
        if self.mode != Some((mode, desired)) {
            self.mode = Some((mode, desired));
            self.load = default();
            self.load.reset_samples();
            self.ready_samples = (desired > 90).then_some(0);
            self.meter = default();
        }
        let hot = self.hot.contains(&true);
        let level = if mode == VrMode::Battery || hot {
            Level::SUSTAINED_LOW
        } else {
            Level::SUSTAINED_HIGH
        };
        if (resumed || self.level != Some(level))
            && (self.level.is_some() || mode != VrMode::Default || desired != 0)
        {
            hint(session, level);
            self.level = Some(level);
        }
        if self.rates.is_empty() {
            return;
        }
        let mut target = f32::from(desired).min(self.load.ceiling.unwrap_or(f32::MAX));
        if hot {
            target = target.min(72.0);
        }
        if resumed {
            self.current = current_rate(session).or(self.current);
        }
        let Some(request) = self.next_request(target, resumed, cfg!(target_os = "android")) else {
            return;
        };
        match session.request_display_refresh_rate(request) {
            Ok(()) => info!("OpenXR display: requested {request} Hz for {mode:?}"),
            Err(error) => {
                warn!("OpenXR display: {request} Hz declined ({error}), keeping the active rate")
            }
        }
    }

    fn next_request(&mut self, target: f32, resumed: bool, standalone: bool) -> Option<f32> {
        let target = self.startup_target(target, standalone);
        // Let the first second of game frames settle before raising the startup rate.
        if standalone
            && self.last_request.is_none()
            && self.meter.samples == 0
            && self.current.is_some_and(|hz| target > hz + 0.1)
        {
            return None;
        }
        self.request(target, resumed)
    }

    // Avoid a high-rate transition when even a full-speed 90 Hz scene is too expensive.
    fn startup_target(&mut self, target: f32, standalone: bool) -> f32 {
        if standalone && self.hot.contains(&true) {
            return target;
        }
        if standalone
            && matches!(self.ready_samples, Some(0..=1))
            && pick(&self.rates, target).is_some_and(|hz| hz > 90.1)
            && let Some(baseline) = pick(&self.rates, 90.0)
        {
            return baseline;
        }
        self.ready_samples = None;
        target
    }

    fn observe_startup(&mut self, target: f32, sample: &VrPerformance) {
        let Some(ready) = &mut self.ready_samples else {
            return;
        };
        let Some(hz) = pick(&self.rates, target) else {
            return;
        };
        let Some(baseline) = pick(&self.rates, 90.0) else {
            return;
        };
        let stable = !self.hot.contains(&true)
            && (sample.refresh_hz - baseline).abs() < 0.5
            && sample.fps >= baseline * 0.98
            && self.counters.fits(sample, 950.0 / hz);
        *ready = if stable { ready.saturating_add(1) } else { 0 };
    }
}

fn update(
    session: Option<Res<OxrSession>>,
    frame: Option<Res<OxrFrameState>>,
    time: Res<Time<Real>>,
    scaling: Res<Scaling>,
    mut state: ResMut<Display>,
    mut headset: ResMut<Headset>,
) {
    let Some(session) = session else { return };
    if !state.focused {
        return;
    }
    let state = &mut *state;
    state.configure(&session, &scaling);
    let Some(frame) = frame.filter(|frame| frame.should_render) else {
        state.meter = default();
        state.ready_samples = state.ready_samples.map(|_| 0);
        return;
    };
    let ms = frame.predicted_display_period.as_nanos() as f32 / 1e6;
    let sample = &mut headset.performance;
    sample.scale = scaling.controller.scale;
    sample.refresh_hz = state
        .current
        .unwrap_or_else(|| if ms > 0.0 { 1000.0 / ms } else { 0.0 });
    let Some(fps) = state.meter.tick(time.delta_secs()) else {
        if state.meter.samples == 0 {
            state.ready_samples = state.ready_samples.map(|_| 0);
        }
        return;
    };
    sample.fps = fps;
    if !state.rates.is_empty() {
        state.current = current_rate(&session).or(state.current);
    }
    state.counters.sample(&session, sample);
    let desired = scaling.settings.requested_hz();
    if desired != 0 {
        state.observe_startup(f32::from(desired), sample);
        state.load.sample(
            &state.rates,
            sample.refresh_hz,
            fps,
            !scaling.settings.dynamic_resolution
                || scaling.controller.scale <= scaling.settings.min_scale + 0.001,
        );
    }
    if state.meter.samples <= 5 || state.meter.samples.is_multiple_of(30) {
        info!(
            "OpenXR display: {fps:.1} FPS, {:.1} Hz, scale {:.2}, CPU {:.2} ms, GPU {:.2} ms, compositor drops {}",
            sample.refresh_hz,
            scaling.controller.scale,
            sample.cpu_ms,
            sample.gpu_ms,
            sample.dropped_frames
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standalone_does_not_raise_the_rate_during_the_first_frame() {
        let mut display = Display {
            rates: vec![72.0, 90.0, 120.0],
            current: Some(72.0),
            ready_samples: Some(0),
            ..default()
        };
        assert_eq!(display.next_request(120.0, true, true), None);
        assert_eq!(display.last_request, None);
        display.meter.samples = 1;
        assert_eq!(display.next_request(120.0, false, true), Some(90.0));
        display.current = Some(90.0);
        display.meter = default();
        assert_eq!(display.next_request(72.0, false, true), Some(72.0));
        assert_eq!(display.next_request(90.0, false, false), Some(90.0));
    }

    #[test]
    fn a_resumed_session_reapplies_or_releases_only_its_own_preference() {
        let mut display = Display {
            rates: vec![72.0, 90.0, 120.0],
            ..default()
        };
        assert_eq!(display.request(0.0, true), None);
        assert_eq!(display.request(120.0, false), Some(120.0));
        assert_eq!(display.request(120.0, false), None);
        assert_eq!(display.request(120.0, true), Some(120.0));
        display.current = Some(120.0);
        assert_eq!(display.request(120.0, true), None);
        display.current = Some(72.0);
        assert_eq!(display.request(120.0, true), Some(120.0));
        assert_eq!(display.request(0.0, true), Some(0.0));
        assert_eq!(display.request(0.0, true), None);
        assert_eq!(display.request(60.0, false), None);
    }

    #[test]
    fn fps_is_measured_independently_of_the_headset_and_excludes_long_pauses() {
        let mut meter = FrameMeter::default();
        for _ in 0..10 {
            assert_eq!(meter.tick(0.01), None);
        }
        assert_eq!(meter.tick(3.0), None);
        for _ in 0..63 {
            assert_eq!(meter.tick(1.0 / 64.0), None);
        }
        assert_eq!(meter.tick(1.0 / 64.0), Some(64.0));
        assert_eq!(meter.samples, 1);
    }

    #[test]
    fn only_request_an_enumerated_rate() {
        let rates = supported(vec![
            119.88,
            72.0,
            f32::NAN,
            90.0,
            90.0,
            0.0,
            -10.0,
            f32::INFINITY,
        ]);
        assert_eq!(rates, [72.0, 90.0, 119.88]);
        assert_eq!(pick(&rates, 120.0), Some(119.88));
        assert_eq!(pick(&rates, 100.0), Some(90.0));
        assert_eq!(pick(&rates, 80.0), Some(72.0));
        assert_eq!(pick(&rates, 0.0), None);
        assert_eq!(pick(&[], 120.0), None);
    }

    #[test]
    fn a_standalone_high_refresh_target_warms_up_only_once_per_focus_interval() {
        let mut state = Display {
            rates: vec![72.0, 90.0, 120.0],
            ready_samples: Some(0),
            ..default()
        };
        let sample = VrPerformance {
            fps: 90.0,
            refresh_hz: 90.0,
            ..default()
        };
        assert_eq!(state.startup_target(120.0, true), 90.0);
        state.observe_startup(120.0, &sample);
        assert_eq!(state.startup_target(120.0, true), 90.0);
        state.observe_startup(120.0, &sample);
        assert_eq!(state.startup_target(120.0, true), 120.0);
        state.meter = default();
        assert_eq!(state.startup_target(120.0, true), 120.0);
        state.ready_samples = Some(0);
        assert_eq!(state.startup_target(120.0, false), 120.0);
        state.ready_samples = Some(0);
        assert_eq!(state.startup_target(0.0, true), 0.0);
    }

    #[test]
    fn high_refresh_needs_consecutive_full_speed_samples_with_headroom() {
        let mut state = Display {
            rates: vec![72.0, 90.0, 120.0],
            ready_samples: Some(0),
            ..default()
        };
        let good = VrPerformance {
            fps: 89.0,
            refresh_hz: 90.0,
            cpu_ms: 7.5,
            gpu_ms: 6.9,
            ..default()
        };
        for bad in [
            VrPerformance {
                cpu_ms: 8.9,
                ..good
            },
            VrPerformance {
                gpu_ms: 8.6,
                ..good
            },
            VrPerformance { fps: 84.0, ..good },
            VrPerformance {
                refresh_hz: 72.0,
                ..good
            },
        ] {
            state.observe_startup(120.0, &good);
            state.observe_startup(120.0, &bad);
            assert_eq!(state.startup_target(120.0, true), 90.0);
            assert_eq!(state.ready_samples, Some(0));
        }
        state.hot[0] = true;
        state.observe_startup(120.0, &good);
        assert_eq!(state.startup_target(72.0, true), 72.0);
        state.hot[0] = false;
        state.observe_startup(120.0, &good);
        assert_eq!(state.startup_target(120.0, true), 90.0);
        state.observe_startup(120.0, &good);
        assert_eq!(state.startup_target(120.0, true), 120.0);
    }

    #[test]
    fn repeated_wakes_do_not_ratchet_a_healthy_scene_down_to_the_minimum() {
        let rates = [72.0, 80.0, 90.0, 120.0];
        let mut load = Load::default();
        for _ in 0..3 {
            load.reset_samples();
            for fps in [16.3, 21.4, 38.5, 79.9, 90.0, 90.0] {
                load.sample(&rates, 90.0, fps, false);
            }
            assert_eq!(load.ceiling, None);
        }
        load.reset_samples();
        for _ in 0..4 {
            load.sample(&rates, 90.0, 20.0, false);
        }
        assert_eq!(load.ceiling, Some(80.0));
    }

    #[test]
    fn a_stall_or_persistent_cpu_limit_steps_down_even_with_gpu_headroom() {
        let rates = [72.0, 80.0, 90.0, 120.0];
        let mut load = Load::default();
        load.reset_samples();
        load.sample(&rates, 120.0, 21.0, false);
        assert_eq!(load.ceiling, Some(90.0));
        for _ in 0..8 {
            load.sample(&rates, 90.0, 89.0, true);
        }
        assert_eq!(load.ceiling, Some(90.0));
        load.sample(&rates, 90.0, 20.0, false);
        assert_eq!(load.ceiling, Some(90.0));
        load.sample(&rates, 90.0, 20.0, false);
        assert_eq!(load.ceiling, Some(80.0));
        let mut load = Load::default();
        for _ in 0..6 {
            load.sample(&rates, 120.0, 110.0, false);
        }
        assert_eq!(load.ceiling, Some(90.0));
    }

    #[test]
    fn isolated_hitches_and_scalable_load_leave_refresh_alone() {
        let rates = [72.0, 90.0, 120.0];
        let mut load = Load::default();
        for _ in 0..10 {
            load.sample(&rates, 120.0, 88.0, false);
            load.sample(&rates, 120.0, 100.0, true);
            load.sample(&rates, 120.0, 118.0, true);
        }
        assert_eq!(load.ceiling, None);
        for _ in 0..4 {
            load.sample(&rates, 120.0, 90.0, true);
        }
        assert_eq!(load.ceiling, Some(90.0));
        for _ in 0..20 {
            load.sample(&rates, 90.0, 90.0, true);
        }
        assert_eq!(load.ceiling, Some(90.0));
    }
}
