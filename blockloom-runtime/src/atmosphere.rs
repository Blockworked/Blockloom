//! The sense snapshot's atmosphere slot: sun, wind, fog and weather, sampled
//! once per fixed tick so the VM, compiled logic and scripts all read the
//! same air on the same tick.
//!
//! The sun comes from the blended `Environment`. The wind, the fog, the
//! aurora and lightning fill their parts of `AtmosphereSources`; weather has
//! no writer yet.

use crate::engine::Dimension;
use crate::engine::Engine;
use crate::environment::Environment;
use crate::hdr::HdrFrame;
use crate::luminance::SceneLuminance;
use crate::ray_tracing::RayTracingState;
use crate::volumes::VolumeBlend;
use bevy::prelude::*;
use blockloom_core::sense::{self, ATMOSPHERE_VERSION, AtmosphereSense};

pub fn register(app: &mut App) {
    app.init_resource::<AtmosphereSources>()
        .init_resource::<Atmosphere>();
}

/// What the wind, fog and weather systems say right now. Each writes its own
/// part; the defaults are calm, clear and mild.
#[derive(Resource, Clone, Debug, PartialEq)]
pub struct AtmosphereSources {
    /// Direction times speed, world units per second.
    pub wind: Vec3,
    pub gust: f32,
    /// Degrees the wind blows towards, clockwise from north.
    pub wind_heading: f32,
    /// 0-1.
    pub storm: f32,
    pub fog_density: f32,
    pub fog_color: LinearRgba,
    pub cloud_cover: f32,
    pub rain: f32,
    pub snow: f32,
    pub wetness: f32,
    pub temperature: f32,
    /// KP index, 0 for none.
    pub aurora: f32,
    /// The latest flash, 0-1.
    pub lightning: f32,
    /// Hours, 0-24. What `time of day` reports.
    pub time_of_day: f32,
    /// The weather preset the air is in, by name. What `current weather`
    /// reports.
    pub weather: String,
}

impl Default for AtmosphereSources {
    fn default() -> Self {
        let calm = AtmosphereSense::default();
        Self {
            wind: Vec3::ZERO,
            gust: calm.wind_gust,
            wind_heading: calm.wind_heading,
            storm: calm.storm,
            fog_density: calm.fog_density,
            fog_color: LinearRgba::WHITE,
            cloud_cover: calm.cloud_cover,
            rain: calm.rain,
            snow: calm.snow,
            wetness: calm.wetness,
            temperature: calm.temperature,
            aurora: 0.0,
            lightning: 0.0,
            time_of_day: 12.0,
            weather: String::new(),
        }
    }
}

/// The last sample, which `publish_sensors` copies into every frame's
/// snapshot so a frame between ticks doesn't read a fresher one.
#[derive(Resource, Clone, Debug, Default, PartialEq)]
pub struct Atmosphere(pub AtmosphereSense);

/// Builds this tick's slot and publishes it ahead of the schedulers. A paused
/// world keeps its air; a stopped one resamples at tick 0, so a reporter
/// previewed in the editor still answers with the project's sun.
pub fn sample_atmosphere(
    engine: NonSend<Engine>,
    environment: Res<Environment>,
    sources: Res<AtmosphereSources>,
    display: Display,
    volumes: Option<Res<VolumeBlend>>,
    tracing: Option<Res<RayTracingState>>,
    mut atmosphere: ResMut<Atmosphere>,
) {
    let tick = if !engine.running {
        0
    } else if engine.paused {
        return;
    } else {
        atmosphere.0.tick + 1
    };
    atmosphere.0 = sample(tick, &environment, &sources, &display.reading(&environment));
    // Keep composited pixels and automatic exposure out of graph projects' game inputs.
    if engine.project.simulation.is_some() {
        atmosphere.0.luminance = 0.0;
        atmosphere.0.exposure = environment.post.exposure_ev;
    }
    atmosphere.0.volumes = volumes.map(|v| v.names()).unwrap_or_default();
    if let Some(tracing) = tracing {
        atmosphere.0.ray_tracing = tracing.active;
        atmosphere.0.ray_tracing_available = tracing.available;
    }
    sense::publish_atmosphere(atmosphere.0.clone());
}

/// What the display half of the slot reads from. Optional, so a bare world
/// without the HDR frame or the meter still samples.
#[derive(bevy::ecs::system::SystemParam)]
pub struct Display<'w> {
    frame: Option<Res<'w, HdrFrame>>,
    luminance: Option<Res<'w, SceneLuminance>>,
    dimension: Option<Res<'w, Dimension>>,
}

/// The display readings for one tick.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct DisplayReading {
    luminance: f32,
    hdr: bool,
    peak: f32,
}

impl Display<'_> {
    fn reading(&self, environment: &Environment) -> DisplayReading {
        let frame = self.frame.as_deref().copied().unwrap_or_default();
        let mode = self
            .dimension
            .as_deref()
            .map_or(blockloom_core::scene::Mode::ThreeD, |d| d.0);
        DisplayReading {
            luminance: self.luminance.as_deref().map_or(0.0, |meter| {
                meter.nits(mode, environment.exposure, frame.paper_white_nits)
            }),
            hdr: frame.is_hdr(),
            peak: frame.peak_nits,
        }
    }
}

fn sample(
    tick: u64,
    environment: &Environment,
    sources: &AtmosphereSources,
    display: &DisplayReading,
) -> AtmosphereSense {
    let rgb = |color: LinearRgba| [color.red, color.green, color.blue];
    let wind_speed = sources.wind.length();
    AtmosphereSense {
        version: ATMOSPHERE_VERSION,
        tick,
        sun_direction: environment.sun.direction.to_array(),
        sun_color: rgb(environment.sun.color.to_linear()),
        sun_illuminance: environment.sun.illuminance,
        wind_direction: sources.wind.normalize_or_zero().to_array(),
        wind_speed,
        wind_gust: sources.gust.max(0.0),
        wind_heading: sources.wind_heading.rem_euclid(360.0),
        storm: sources.storm.clamp(0.0, 1.0),
        fog_density: sources.fog_density.max(0.0),
        fog_color: rgb(sources.fog_color),
        cloud_cover: sources.cloud_cover.clamp(0.0, 1.0),
        rain: sources.rain.clamp(0.0, 1.0),
        snow: sources.snow.clamp(0.0, 1.0),
        wetness: sources.wetness.clamp(0.0, 1.0),
        temperature: sources.temperature,
        exposure: environment.exposure,
        luminance: display.luminance,
        hdr_display: display.hdr,
        peak_brightness: display.peak,
        ray_tracing: false,
        ray_tracing_available: false,
        volumes: Vec::new(),
        aurora: sources.aurora.clamp(0.0, 9.0),
        lightning: sources.lightning.clamp(0.0, 1.0),
        time_of_day: sources.time_of_day.rem_euclid(24.0),
        weather: sources.weather.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::InsertEngine;
    use blockloom_core::scene::Mode;

    fn app() -> App {
        let (_tx, rx) = std::sync::mpsc::channel();
        let mut app = App::new();
        app.insert_engine(Engine::new(rx, Mode::ThreeD))
            .init_resource::<Environment>();
        register(&mut app);
        app.add_systems(Update, sample_atmosphere);
        app
    }

    #[test]
    fn the_slot_counts_ticks_only_while_running() {
        let mut app = app();
        app.update();
        assert_eq!(app.world().resource::<Atmosphere>().0.tick, 0);

        app.world_mut().non_send_mut::<Engine>().running = true;
        app.update();
        app.update();
        assert_eq!(app.world().resource::<Atmosphere>().0.tick, 2);

        app.world_mut().non_send_mut::<Engine>().paused = true;
        app.update();
        assert_eq!(app.world().resource::<Atmosphere>().0.tick, 2);
    }

    #[test]
    fn the_display_half_reads_the_frame_and_the_meter() {
        let mut app = app();
        app.update();
        let air = app.world().resource::<Atmosphere>().0.clone();
        assert_eq!((air.luminance, air.hdr_display), (0.0, false));

        app.insert_resource(Dimension(blockloom_core::scene::Mode::ThreeD))
            .insert_resource(HdrFrame {
                space: blockloom_core::scene::OutputSpace::Scrgb,
                peak_nits: 600.0,
                ..default()
            })
            .insert_resource(SceneLuminance {
                average: 0.5,
                peak: 1.0,
                measured: true,
                ..default()
            });
        app.world_mut().resource_mut::<Environment>().exposure = 0.0;
        app.update();
        let air = &app.world().resource::<Atmosphere>().0;
        assert!(air.hdr_display);
        assert_eq!(air.peak_brightness, 600.0);
        assert_eq!(air.luminance, 0.6);
    }

    #[test]
    fn simulation_images_cannot_change_the_gameplay_meter() {
        use blockloom_core::simulation::{Graph, Preset};
        let mut app = app();
        app.world_mut().non_send_mut::<Engine>().project.simulation =
            Some(Graph::preset(Preset::Ink));
        app.world_mut()
            .resource_mut::<Environment>()
            .post
            .exposure_ev = 2.0;
        for measured in [0.25, 10.0] {
            app.insert_resource(SceneLuminance {
                average: measured,
                measured: true,
                ..default()
            });
            app.world_mut().resource_mut::<Environment>().exposure = measured;
            app.update();
            let air = &app.world().resource::<Atmosphere>().0;
            assert_eq!((air.luminance, air.exposure), (0.0, 2.0));
        }
    }

    #[test]
    fn the_sample_reaches_the_published_snapshot() {
        let mut app = app();
        app.world_mut().resource_mut::<AtmosphereSources>().wind = Vec3::new(0.0, 0.0, -5.0);
        app.update();
        let (speed, direction, version) = sense::read(|sensors| {
            let air = &sensors.atmosphere;
            (air.wind_speed, air.wind_direction, air.version)
        });
        assert_eq!(speed, 5.0);
        assert_eq!(direction, [0.0, 0.0, -1.0]);
        assert_eq!(version, ATMOSPHERE_VERSION);
        let sun = app
            .world()
            .resource::<Environment>()
            .sun
            .direction
            .to_array();
        assert_eq!(app.world().resource::<Atmosphere>().0.sun_direction, sun);
    }
}
