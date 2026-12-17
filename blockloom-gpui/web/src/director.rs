//! Native Director tracks and weather on the preview's fixed clock.
use blockloom_core::{
    clouds::CloudOverrides,
    director::{Director, PrecipitationOverrides, WeatherPreset, WeatherState, WeatherValues},
    scene::World,
    sense::AtmosphereSense,
    sky,
    vm::{Effect, Event, Vm},
    wind::{self, WindOverrides},
};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub fn director_presets() -> String {
    let moments =
        ["Dawn", "Noon", "Dusk", "Midnight"].map(|name| (name, Director::keyframe_preset(name)));
    serde_json::to_string(&(moments, WeatherPreset::builtins())).unwrap_or_default()
}

#[derive(Default)]
pub(super) struct Clock {
    hour: f32,
    pinned: bool,
    weather: WeatherState,
    wind: WindOverrides,
    clouds: CloudOverrides,
    precipitation: PrecipitationOverrides,
    manual_fog: bool,
    manual_exposure: bool,
    // Apply weather multipliers to authored values, never the last frame.
    base: [f32; 5],
}

impl Clock {
    pub fn new(world: &World) -> Self {
        Self {
            hour: world.director.time_of_day,
            base: [
                world.lighting.illuminance,
                world.sky.ambient_dimmer,
                world.sky.exposure,
                world.post.bloom_intensity,
                world.post.grading.saturation,
            ],
            ..Default::default()
        }
    }

    pub fn apply(&mut self, world: &World, effect: &Effect) -> bool {
        match effect {
            Effect::SetTimeOfDay { time } if time.is_finite() => {
                self.hour = time.rem_euclid(24.);
                self.pinned = true;
            }
            Effect::AdvanceTime { hours } if hours.is_finite() => {
                self.hour = (self.hour + hours).rem_euclid(24.);
                self.pinned = true;
            }
            Effect::BlendWeather { weather, seconds } => {
                if let Some(preset) = world.director.preset(weather) {
                    self.weather.start_blend(&preset, *seconds);
                }
            }
            Effect::SetPrecipitation { property, value } => {
                self.precipitation.set(*property, *value)
            }
            Effect::SetWind { property, value } => self.wind.set(*property, *value),
            Effect::SetClouds { property, value } => self.clouds.set(*property, *value),
            // The surface host applies these two block values directly.
            Effect::SetExposure { .. } => {
                self.manual_exposure = true;
                return false;
            }
            Effect::SetFogDensity { .. } => {
                self.manual_fog = true;
                return false;
            }
            _ => return false,
        }
        true
    }

    /// The weather blend's values as they stand, as desktop's 2D motes read them.
    pub fn weather_now(&self) -> WeatherValues {
        self.weather.sampled()
    }

    pub fn sense(&self, world: &World, sense: &mut AtmosphereSense) {
        let d = &world.director;
        let weather = self.weather.is_active().then(|| self.weather.sampled());
        sense.time_of_day = self.hour;
        sense.weather.clone_from(&self.weather.current_name);
        sense.temperature = weather
            .map(|w| w.temperature)
            .or_else(|| d.temperature.sample(self.hour))
            .unwrap_or(20.);
        sense.rain = self
            .precipitation
            .rain
            .or_else(|| weather.map(|w| w.precipitation))
            .or_else(|| d.precipitation.sample(self.hour))
            .unwrap_or(0.)
            .clamp(0., 1.);
        sense.snow = self
            .precipitation
            .snow
            .or_else(|| weather.map(|w| w.snow))
            .unwrap_or(0.);
        sense.wetness = weather
            .map(|w| w.wetness)
            .or_else(|| d.wetness.sample(self.hour))
            .unwrap_or(0.)
            .clamp(0., 1.);
        sense.aurora = weather
            .map(|w| w.aurora_kp)
            .or_else(|| d.aurora_kp.sample(self.hour))
            .unwrap_or(0.)
            .clamp(0., 9.);
        sense.cloud_cover = if world.clouds.enabled {
            world.clouds.coverage
        } else {
            0.
        };
        sense.wind_speed = world.wind.speed;
        sense.wind_heading = world.wind.direction;
        sense.wind_direction = wind::heading(world.wind.direction, false);
        sense.wind_gust = world.wind.gust;
        sense.storm = world.wind.storm;
        sense.sun_direction = world.sky.sun_direction(world.lighting.light_direction);
        sense.sun_illuminance = world.lighting.illuminance;
        sense.exposure = world.post.exposure_ev;
        if world.fog.height.enabled {
            sense.fog_density = 1. / world.fog.height.distance;
        }
    }

    pub fn step(&mut self, world: &mut World, vm: &mut Vm, dt: f32) -> bool {
        let d = &world.director;
        if d.enabled && !self.pinned {
            let hour = self.hour + dt * d.rate();
            self.hour = if d.loop_enabled {
                hour.rem_euclid(24.)
            } else {
                hour.min(24.)
            };
        }
        let (weather, finished) = self.weather.step(dt);
        if let Some(weather) = finished {
            vm.fire(Event::Weather { weather });
        }
        let w = self.weather.is_active().then_some(weather);
        if !d.enabled
            && w.is_none()
            && self.wind == WindOverrides::default()
            && self.clouds == CloudOverrides::default()
        {
            return false;
        }
        let before = snapshot(world);
        let t = self.hour;
        if d.enabled || w.is_some() {
            let az = d.sun_azimuth.sample(t).or_else(|| w.map(|v| v.sun_azimuth));
            let el = d
                .sun_elevation
                .sample(t)
                .or_else(|| w.map(|v| v.sun_elevation));
            if let (Some(az), Some(el)) = (az, el) {
                world.lighting.light_direction = sky::direction(az, el).to_array();
            }
            if !self.manual_exposure
                && let Some(ev) = w.map(|v| v.exposure).or_else(|| d.exposure.sample(t))
            {
                world.post.exposure_ev = ev.clamp(-10., 30.);
            }
            if !self.manual_fog
                && let Some(density) = w.map(|v| v.fog_density).or_else(|| d.fog_density.sample(t))
            {
                world.fog.height.enabled = density > 0.;
                if density > 0. {
                    world.fog.height.distance = density.recip().clamp(0.1, 1e7);
                }
            }
            if let Some(value) = w
                .map(|v| v.cloud_coverage)
                .or_else(|| d.cloud_coverage.sample(t))
            {
                world.clouds.enabled = true;
                world.clouds.coverage = value.clamp(0., 1.);
            }
            if let Some(value) = w.map(|v| v.cloud_type).or_else(|| d.cloud_type.sample(t)) {
                world.clouds.cloud_type = value.clamp(0., 1.);
            }
            if let Some(v) = w {
                world.clouds.density = v.cloud_density;
                world.lighting.illuminance = self.base[0] * v.sunlight;
                world.sky.ambient_dimmer = (self.base[1] * v.ambient).clamp(0., 4.);
                world.sky.exposure = self.base[2] + v.sky_exposure;
                world.post.bloom_intensity = self.base[3] * v.bloom;
                world.post.grading.saturation = (self.base[4] * v.saturation).clamp(0., 4.);
                world.wind.storm = v.storm;
            }
            if let Some(value) = w.map(|v| v.wind_speed).or_else(|| d.wind_speed.sample(t)) {
                world.wind.speed = value.clamp(0., wind::MAX_SPEED);
            }
            if let Some(value) = w
                .map(|v| v.wind_direction)
                .or_else(|| d.wind_direction.sample(t))
            {
                world.wind.direction = value.rem_euclid(360.);
            }
        }
        if self.clouds != CloudOverrides::default() {
            world.clouds.enabled = true;
            self.clouds.apply(&mut world.clouds);
        }
        let wind = world.wind.dials(&self.wind);
        world.wind.speed = wind.speed;
        world.wind.direction = wind.direction;
        world.wind.gust = wind.gust;
        world.wind.storm = wind.storm;
        before != snapshot(world)
    }
}

// Keep the wire format numeric and independent of asset sizes.
pub(super) fn snapshot(world: &World) -> [f32; 17] {
    let [x, y, z] = world.lighting.light_direction;
    [
        x,
        y,
        z,
        world.lighting.illuminance,
        world.sky.ambient_dimmer,
        world.sky.exposure,
        world.wind.speed,
        world.wind.direction,
        world.clouds.enabled as u8 as f32,
        world.clouds.coverage,
        world.clouds.density,
        world.clouds.cloud_type,
        world.post.bloom_intensity,
        world.post.grading.saturation,
        world.post.exposure_ev,
        world.fog.height.enabled as u8 as f32,
        world.fog.height.distance,
    ]
}
