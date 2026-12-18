use crate::backend::Command;
use blockloom_core::director::{Director, TimeKey, TimeTrack, WeatherPreset};
use serde_json::{Value, json};

pub(super) struct Dial {
    pub name: &'static str,
    pub label: &'static str,
    pub low: f32,
    pub high: f32,
    pub track: fn(&mut Director) -> &mut TimeTrack,
}

macro_rules! dials {
    ($(($name:ident, $label:literal, $low:expr, $high:expr)),* $(,)?) => {
        pub(super) const DIALS: &[Dial] = &[$(Dial {
            name: stringify!($name),
            label: $label,
            low: $low,
            high: $high,
            track: |d| &mut d.$name,
        }),*];
    }
}

dials![
    (sun_elevation, "Sun elevation", -90., 90.),
    (sun_azimuth, "Sun azimuth", 0., 360.),
    (moon_elevation, "Moon elevation", -90., 90.),
    (moon_azimuth, "Moon azimuth", 0., 360.),
    (exposure, "Exposure EV", 0., 16.),
    (temperature, "Temperature (°C)", -20., 40.),
    (fog_density, "Fog density", 0., 0.1),
    (cloud_coverage, "Cloud coverage", 0., 1.),
    (cloud_type, "Cloud type", 0., 1.),
    (precipitation, "Precipitation", 0., 1.),
    (wetness, "Wetness", 0., 1.),
    (wind_speed, "Wind speed", 0., 40.),
    (wind_direction, "Wind direction", 0., 360.),
    (aurora_kp, "Aurora KP", 0., 9.),
    (lut_weight, "Grading LUT weight", 0., 1.),
];

pub(in crate::project_settings) fn read(project: &Value) -> Result<Director, String> {
    let raw = &project["world"]["director"];
    if raw.is_null() {
        return Ok(Director::default());
    }
    serde_json::from_value(raw.clone()).map_err(|e| format!("Cannot load the Director. {e}"))
}

pub(in crate::project_settings) fn changes(
    initial: &Director,
    next: &Director,
    project: &Value,
) -> Result<Vec<Command>, String> {
    if initial == next {
        return Ok(vec![]);
    }
    if &read(project)? != initial {
        return Err("The Director changed. Reopen project settings.".into());
    }
    Ok(vec![("set_director", json!({"director": next}))])
}

// A key keeps its tangents when dragged across another key.
pub(super) fn write(
    track: &mut TimeTrack,
    selected: Option<usize>,
    key: TimeKey,
) -> Result<usize, String> {
    if !(0.0..24.).contains(&key.time) {
        return Err("Enter an hour from 0 up to, but excluding, 24.".into());
    }
    if track
        .keys
        .iter()
        .enumerate()
        .any(|(i, k)| Some(i) != selected && (k.time - key.time).abs() < 1e-6)
    {
        return Err("A key already exists at this hour. Choose another hour.".into());
    }
    if let Some(i) = selected {
        track.keys.remove(i);
    } else if track.keys.len() >= 64 {
        return Err("A track holds 64 keys. Remove a key first.".into());
    }
    let i = track.keys.partition_point(|k| k.time < key.time);
    track.keys.insert(i, key);
    Ok(i)
}

// Stamp the template into its five tracks without dropping the rest of the day.
pub(in crate::project_settings) fn stamp(data: &mut Director, moment: &str) -> Result<(), String> {
    let mut template = Director::keyframe_preset(moment).ok_or("Choose a time of day.")?;
    let mut next = data.clone();
    next.enabled = true;
    next.time_of_day = template.time_of_day;
    let time = template.time_of_day;
    for dial in DIALS {
        if let Some(value) = (dial.track)(&mut template).sample(time) {
            let key = TimeKey::at(next.time_of_day, value);
            let track = (dial.track)(&mut next);
            let current = track
                .keys
                .iter()
                .position(|k| (k.time - key.time).abs() < 1e-6);
            write(track, current, key)?;
        }
    }
    *data = next;
    Ok(())
}

pub(in crate::project_settings) fn copy_preset(
    data: &mut Director,
    mut preset: WeatherPreset,
    name: &str,
) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() || name.len() > 64 {
        return Err("Enter a weather name of 1 to 64 bytes.".into());
    }
    if data.preset(name).is_some() {
        return Err("This weather already exists. Use a different name.".into());
    }
    if data.presets.len() >= 32 {
        return Err("A project holds 32 weather presets. Delete one first.".into());
    }
    preset.name = name.into();
    data.presets.push(preset);
    Ok(())
}
