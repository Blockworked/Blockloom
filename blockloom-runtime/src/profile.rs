//! Frame-time capture for `scripts/perf.py`.
//!
//! With `BLOCKLOOM_PROFILE_SECONDS=N` and `BLOCKLOOM_PROFILE_OUT=<file>` set,
//! a running world waits out `BLOCKLOOM_PROFILE_WARMUP` seconds (3 by
//! default), then samples every frame for N seconds: wall frame time, the
//! whole-frame GPU span, each render pass, the main world's CPU time with
//! its `Update` spans, and the fixed step's cost. It
//! writes the summary as JSON and quits. Vsync is off unless
//! `BLOCKLOOM_PROFILE_VSYNC=1`, so frame times are the game's, not the display's.
//! `BLOCKLOOM_PROFILE_SIZE=2560x1440` asks for a window of that many pixels.
//! `BLOCKLOOM_PROFILE_PASSES=0` leaves the per-pass timers out, which cost a
//! little themselves.

use crate::engine::Engine;
use bevy::diagnostic::DiagnosticsStore;
use bevy::prelude::*;
use bevy::render::renderer::RenderAdapter;
use bevy::window::PrimaryWindow;
use serde::Serialize;
use serde_json::json;
use std::collections::BTreeMap;
use web_time::Instant;
pub(crate) mod meshes;
#[cfg(all(feature = "plugins", target_os = "linux"))]
mod thread_cost;
pub(crate) mod uploads;

#[derive(Resource)]
pub struct Profiler {
    trace: Option<meshes::Writer>,
    uploads: Option<uploads::Trace>,
    warmup: f64,
    seconds: f64,
    /// Off with `BLOCKLOOM_PROFILE_VSYNC=1`.
    uncapped: bool,
    size: Option<(u32, u32)>,
    out: std::path::PathBuf,
    /// When the run started, then when sampling did.
    began: Option<Instant>,
    sampling: Option<Instant>,
    last: Option<Instant>,
    frames: Vec<f64>,
    #[cfg(target_os = "linux")]
    process: ProcessTimes,
    gpu: Vec<f64>,
    memory: GpuPeaks,
    fixed: Vec<f64>,
    /// Each pass's summed measurements, how many, and when the last came.
    passes: BTreeMap<String, (f64, usize, Instant)>,
    /// Main-world CPU per frame, and its `Update` spans.
    main: Vec<f64>,
    spans: BTreeMap<String, Vec<f64>>,
    materials: MaterialTimes,
    done: bool,
}

/// Whether anything reads the per-pass timers and draw statistics: an editor's
/// profiler, or a capture that wants them.
pub fn passes_wanted() -> bool {
    crate::bridge::attached()
        || (std::env::var_os("BLOCKLOOM_PROFILE_SECONDS").is_some()
            && std::env::var("BLOCKLOOM_PROFILE_PASSES").map_or(true, |v| v != "0"))
}

#[derive(Default, Serialize)]
struct GpuPeaks {
    samples: usize,
    allocated: Option<u64>,
    reserved: Option<u64>,
    targets: u64,
}

#[cfg(target_os = "linux")]
#[derive(Default)]
struct ProcessTimes {
    last: Option<u64>,
    intervals: Vec<f64>,
}

#[cfg(target_os = "linux")]
fn cpu_nanos(clock: libc::clockid_t) -> Option<u64> {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: clock_gettime writes to a valid timespec.
    (unsafe { libc::clock_gettime(clock, &mut time) } == 0)
        .then_some(time.tv_sec as u64 * 1_000_000_000 + time.tv_nsec as u64)
}

#[cfg(target_os = "linux")]
impl ProcessTimes {
    // All player threads between frame observations, excluding the compositor.
    fn record(&mut self) {
        let Some(now) = cpu_nanos(libc::CLOCK_PROCESS_CPUTIME_ID) else {
            self.last = None;
            return;
        };
        if let Some(last) = self.last.replace(now) {
            self.intervals.push(now.saturating_sub(last) as f64 / 1e6);
        }
    }
}

#[derive(Default)]
struct MaterialTimes {
    calls: Vec<f64>,
    mass_stage: Vec<f64>,
    mass_readback: Vec<f64>,
    #[cfg(all(feature = "plugins", target_os = "linux"))]
    mass_thread: Vec<thread_cost::Cost>,
    ticks: i64,
    cells: usize,
    peak_debt: i64,
    pending: i64,
    held: i64,
    refused: usize,
}

impl Profiler {
    #[cfg(all(feature = "plugins", not(target_arch = "wasm32")))]
    pub(crate) fn mass_step(
        profiler: Option<&mut Self>,
        readback: bool,
        operation: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        let Some(p) = profiler.filter(|p| p.sampling.is_some() && !p.done) else {
            return operation();
        };
        #[cfg(target_os = "linux")]
        let before = thread_cost::sample();
        let start = Instant::now();
        operation()?;
        let ms = start.elapsed().as_secs_f64() * 1000.;
        let m = &mut p.materials;
        #[cfg(target_os = "linux")]
        if let Some(cost) = thread_cost::difference(before, readback, ms) {
            m.mass_thread.push(cost);
        }
        if readback {
            m.ticks += 1;
            m.pending = (m.pending - 1).max(0);
            m.mass_readback.push(ms);
        } else {
            m.mass_stage.push(ms);
        }
        Ok(())
    }

    // Record each completed readback once, including multiple returns per frame.
    pub(crate) fn gpu_span(&mut self, ms: f64) {
        if self.sampling.is_some() && !self.done {
            self.gpu.push(ms);
        }
    }

    pub(crate) fn gpu_memory(&mut self, sample: crate::gpu::MemorySample) {
        if self.sampling.is_some() && !self.done {
            let p = &mut self.memory;
            p.samples += 1;
            p.allocated = p.allocated.max(sample.allocated);
            p.reserved = p.reserved.max(sample.reserved);
            p.targets = p.targets.max(sample.targets());
        }
    }

    /// The host's Living work slice, including rules at the accepted boundary.
    pub(crate) fn living_step(
        &mut self,
        world: &blockloom_core::living::World,
        before: i64,
        elapsed: std::time::Duration,
    ) {
        if self.sampling.is_none() || self.done {
            return;
        }
        let Some(field) = world.materials() else {
            return;
        };
        let m = &mut self.materials;
        m.calls.push(elapsed.as_secs_f64() * 1000.);
        m.cells = field.inventories().len();
        m.ticks += world.tick() - before;
        m.pending = world.behind();
        m.peak_debt = m.peak_debt.max(m.pending);
        m.held = world.held();
        m.refused += usize::from(!world.material_trouble().is_empty());
    }

    pub fn from_env() -> Option<Self> {
        let seconds = std::env::var("BLOCKLOOM_PROFILE_SECONDS")
            .ok()?
            .parse()
            .ok()?;
        let out = std::env::var_os("BLOCKLOOM_PROFILE_OUT")?.into();
        let warmup = std::env::var("BLOCKLOOM_PROFILE_WARMUP")
            .ok()
            .and_then(|w| w.parse().ok())
            .unwrap_or(3.0);
        let uncapped = std::env::var("BLOCKLOOM_PROFILE_VSYNC").map_or(true, |v| v == "0");
        let size = std::env::var("BLOCKLOOM_PROFILE_SIZE")
            .ok()
            .and_then(|size| {
                let (wide, high) = size.split_once('x')?;
                Some((wide.parse().ok()?, high.parse().ok()?))
            });
        Some(Self {
            size,
            trace: meshes::Writer::open(),
            uploads: None,
            warmup,
            uncapped,
            seconds,
            out,
            began: None,
            sampling: None,
            last: None,
            frames: Vec::new(),
            #[cfg(target_os = "linux")]
            process: ProcessTimes::default(),
            gpu: Vec::new(),
            memory: GpuPeaks::default(),
            fixed: Vec::new(),
            passes: BTreeMap::new(),
            main: Vec::new(),
            spans: BTreeMap::new(),
            materials: MaterialTimes::default(),
            done: false,
        })
    }
}

/// Mean and percentiles in the units of the supplied samples.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Stats {
    pub mean: f64,
    pub p50: f64,
    pub p95: f64,
    pub p99: f64,
    pub max: f64,
}

pub fn stats(values: &[f64]) -> Option<Stats> {
    if values.is_empty() {
        return None;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    // Nearest rank.
    let at =
        |p: f64| sorted[((p * sorted.len() as f64).ceil() as usize).clamp(1, sorted.len()) - 1];
    Some(Stats {
        mean: sorted.iter().sum::<f64>() / sorted.len() as f64,
        p50: at(0.50),
        p95: at(0.95),
        p99: at(0.99),
        max: sorted[sorted.len() - 1],
    })
}

/// Runs last in `Update`, once a frame.
#[allow(clippy::too_many_arguments)]
pub fn sample(
    engine: NonSend<Engine>,
    profiler: Option<ResMut<Profiler>>,
    diagnostics: Option<Res<DiagnosticsStore>>,
    sim: Option<Res<crate::performance::SimSplit>>,
    (pace, split): (
        Option<Res<crate::performance::LoopPace>>,
        Option<Res<crate::performance::UpdateSplit>>,
    ),
    adapter: Option<Res<RenderAdapter>>,
    simulation: Option<Res<crate::visual_simulation::Trace>>,
    mut windows: Query<&mut Window, With<PrimaryWindow>>,
    cameras: Query<&Msaa, With<crate::world::WorldCamera>>,
    scene: meshes::Scene,
    mut exit: MessageWriter<AppExit>,
) {
    let Some(mut p) = profiler else { return };
    if p.done || !engine.running || engine.paused {
        return;
    }
    let now = Instant::now();
    if p.began.is_none() && p.uncapped {
        // Vsync would measure the display, not the game.
        if let Ok(mut window) = windows.single_mut() {
            window.present_mode = bevy::window::PresentMode::AutoNoVsync;
        }
    }
    if p.began.is_none()
        && let Some((wide, high)) = p.size
        && let Ok(mut window) = windows.single_mut()
    {
        window.resolution.set_scale_factor_override(Some(1.0));
        window.resolution.set_physical_resolution(wide, high);
    }
    let began = *p.began.get_or_insert(now);
    let last = p.last.replace(now);
    if let Some(trace) = p.trace.as_mut()
        && let Err(why) = trace.write(
            &engine,
            &scene,
            now.duration_since(began).as_secs_f64(),
            last.map(|then| now.duration_since(then).as_secs_f64() * 1000.),
            sim.as_ref().map(|sim| sim.frame_fixed_ms),
        )
    {
        error!("Could not write mesh trace ({why}): check free space and the output path");
        p.trace = None;
    }
    if now.duration_since(began).as_secs_f64() < p.warmup {
        return;
    }
    let sampling = *p.sampling.get_or_insert(now);
    #[cfg(target_os = "linux")]
    p.process.record();
    if let Some(last) = last.filter(|_| now > sampling) {
        p.frames
            .push(now.duration_since(last).as_secs_f64() * 1000.0);
        if let Some(sim) = &sim {
            p.fixed.push(sim.frame_fixed_ms);
        }
        if let Some(pace) = &pace {
            p.main.push(pace.frame_main_ms);
        }
        // Smoothed already, so their means are a fair split, not a series.
        if let Some(split) = &split {
            for (label, ms) in &split.segments {
                p.spans.entry(label.clone()).or_default().push(*ms);
            }
        }
        if let Some(store) = &diagnostics {
            for d in store.iter() {
                let name = d.path().as_str();
                if name.starts_with("render/")
                    && [
                        "/elapsed_gpu",
                        "/elapsed_cpu",
                        "/vertex_shader_invocations",
                        "/clipper_primitives_out",
                        "/fragment_shader_invocations",
                    ]
                    .iter()
                    .any(|field| name.ends_with(field))
                {
                    // A pass that skipped this frame still holds its last value,
                    // and one drawn per view (shadow cascades) adds several.
                    let Some(at) = d.measurement().map(|m| m.time) else {
                        continue;
                    };
                    let pass = p.passes.entry(name.to_string()).or_insert((0.0, 0, began));
                    if pass.2 != at {
                        let sum: f64 = d
                            .measurements()
                            .filter(|m| m.time == at)
                            .map(|m| m.value)
                            .sum();
                        *pass = (pass.0 + sum, pass.1 + 1, at);
                    }
                }
            }
        }
    }
    if now.duration_since(sampling).as_secs_f64() < p.seconds {
        return;
    }
    p.done = true;
    let seconds = now.duration_since(sampling).as_secs_f64();
    // Per frame, so a pass that runs now and then counts for its share.
    let measured = p.passes.values().map(|pass| pass.1).max().unwrap_or(1);
    let (passes, counts): (BTreeMap<_, _>, BTreeMap<_, _>) = p
        .passes
        .iter()
        .map(|(name, (sum, ..))| (name.clone(), sum / measured.max(1) as f64))
        .partition(|(name, _)| name.contains("/elapsed_"));
    let spans: BTreeMap<_, _> = p
        .spans
        .iter()
        .filter_map(|(name, values)| Some((name.clone(), stats(values)?.mean)))
        .collect();
    let info = adapter.map(|a| a.get_info());
    let resolution = windows
        .single()
        .map(|w| [w.physical_width(), w.physical_height()])
        .ok();
    let mut summary = json!({
        "seconds": seconds,
        "frames": p.frames.len(),
        "fps": p.frames.len() as f64 / seconds.max(1e-9),
        "frame_ms": stats(&p.frames),
        "gpu_ms": stats(&p.gpu),
        "gpu_samples": p.gpu.len(),
        "fixed_ms": stats(&p.fixed),
        "main_ms": stats(&p.main),
        "update_spans_ms": spans,
        "passes_ms": passes,
        "pass_counts": counts,
        "adapter": info.map(|i| json!({
            "name": i.name,
            "backend": format!("{:?}", i.backend),
            "device_type": format!("{:?}", i.device_type),
            "driver": format!("{} {}", i.driver, i.driver_info),
        })),
        "resolution": resolution,
        "mode": format!("{:?}", engine.project.world.mode),
        "vsync": !p.uncapped,
        // What the world cameras ended up with, after presets and post effects.
        "msaa": cameras.iter().map(|m| m.samples()).max(),
        "server": if crate::server::integrated() { "integrated" } else { "direct" },
    });
    #[cfg(target_os = "linux")]
    {
        summary["process_cpu_ms"] = json!(stats(&p.process.intervals));
        summary["process_cpu_samples"] = json!(p.process.intervals.len());
    }
    if p.memory.samples != 0 {
        summary["gpu_peak_bytes"] = json!(&p.memory);
    }
    let m = &p.materials;
    if !m.calls.is_empty() {
        summary["materials"] = json!({
            "cells":m.cells,"accepted":m.ticks,"calls":m.calls.len(),
            "mass_attempts":m.mass_stage.len(),"mass_accepted":m.mass_readback.len(),
            "mass_stage_ms":stats(&m.mass_stage),"mass_readback_ms":stats(&m.mass_readback),
            "living_ms":stats(&m.calls),"peak_debt":m.peak_debt,
            "owed":m.pending,"held":m.held,"refused":m.refused,
        });
        #[cfg(all(feature = "plugins", target_os = "linux"))]
        if !m.mass_thread.is_empty() {
            summary["materials"]["mass_thread"] = json!(m.mass_thread);
        }
    }
    if let Some(trace) = &p.uploads {
        summary["cloth_uploads"] = trace.summary();
    }
    if let Some(row) = simulation.and_then(|trace| trace.summary()) {
        summary["simulation"] = row;
    }
    let written = serde_json::to_vec_pretty(&summary)
        .map_err(|e| e.to_string())
        .and_then(|bytes| std::fs::write(&p.out, bytes).map_err(|e| e.to_string()));
    match written {
        Ok(()) => {
            exit.write(AppExit::Success);
        }
        Err(e) => {
            error!("could not write {}: {e}", p.out.display());
            exit.write(AppExit::error());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentiles_use_the_nearest_rank() {
        let values: Vec<f64> = (1..=100).map(f64::from).collect();
        let s = stats(&values).unwrap();
        assert_eq!((s.p50, s.p95, s.p99, s.max), (50.0, 95.0, 99.0, 100.0));
        assert_eq!(s.mean, 50.5);
        assert_eq!(stats(&[7.0]).unwrap().p99, 7.0);
        assert!(stats(&[]).is_none());
    }
}
