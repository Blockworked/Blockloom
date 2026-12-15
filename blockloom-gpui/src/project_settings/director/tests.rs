use super::draft::{DIALS, changes, copy_preset, read, stamp, write};
use blockloom_core::director::{Director, TimeKey, TimeTrack, WeatherPreset};
use serde_json::json;

#[test]
fn director_composes_moments_without_erasing_weather_or_other_tracks() {
    let mut data = Director {
        day_length: 42.,
        ..Default::default()
    };
    data.wind_speed.keys.push(TimeKey::at(6., 23.));
    copy_preset(
        &mut data,
        WeatherPreset::builtin("Storm").unwrap(),
        "Autumn",
    )
    .unwrap();
    for moment in ["Dusk", "Dawn", "Noon", "Midnight", "Dawn"] {
        stamp(&mut data, moment).unwrap();
    }
    assert_eq!(data.day_length, 42.);
    assert_eq!(data.presets[0].name, "Autumn");
    assert_eq!(data.wind_speed.keys, [TimeKey::at(6., 23.)]);
    assert_eq!(
        data.sun_elevation
            .keys
            .iter()
            .map(|k| k.time)
            .collect::<Vec<_>>(),
        [0., 6., 12., 18.]
    );
    assert_eq!(data.sun_elevation.sample(6.), Some(8.));
    assert_eq!(data.sun_elevation.sample(12.), Some(62.));
    assert_eq!(data.cloud_coverage.sample(18.), Some(0.55));
    assert_eq!(data.exposure.sample(0.), Some(4.));
    assert_eq!(data.fog_density.keys.len(), 4);
    assert!(data.enabled);
    assert_eq!(data.time_of_day, 6.);
    assert_eq!(DIALS.len(), 15);
    for dial in DIALS {
        let mut check = Director::default();
        (dial.track)(&mut check).keys.push(TimeKey::at(2., 0.105));
        assert_eq!(json!(check)[dial.name]["keys"].as_array().unwrap().len(), 1);
    }
}

#[test]
fn retiming_keeps_tangents_and_refuses_duplicates_and_overflow() {
    let mut track = TimeTrack::default();
    for hour in [1., 2., 3.] {
        write(&mut track, None, TimeKey::at(hour, hour)).unwrap();
    }
    let k = TimeKey {
        time: 0.5,
        value: 7.,
        in_tangent: -3.,
        out_tangent: 1.,
    };
    assert_eq!(write(&mut track, Some(2), k).unwrap(), 0);
    assert_eq!(track.keys[0], k);
    let before = track.clone();
    assert!(write(&mut track, Some(0), TimeKey::at(1., 2.)).is_err());
    assert!(write(&mut track, None, TimeKey::at(24., 0.)).is_err());
    assert_eq!(track, before);
    let mut data = Director::default();
    data.cloud_coverage.keys = (0..64).map(|i| TimeKey::at(0.01 * i as f32, 0.4)).collect();
    let before = data.clone();
    assert!(stamp(&mut data, "Dawn").is_err());
    assert_eq!(data, before);
}

#[test]
fn weather_names_and_stale_scenes_fail_before_applying() {
    let project = json!({"world":{"director":Director::default()}});
    let initial = read(&project).unwrap();
    let mut data = initial.clone();
    let clear = WeatherPreset::builtin("Clear").unwrap();
    copy_preset(&mut data, clear.clone(), "  Rain  ").unwrap();
    assert_eq!(data.preset("rain").unwrap().values, clear.values);
    for name in ["", "RAIN", "Clear", &"☀".repeat(22)] {
        assert!(copy_preset(&mut data, clear.clone(), name).is_err());
    }
    assert_eq!(data.presets.len(), 1);
    assert!(changes(&initial, &initial, &project).unwrap().is_empty());
    assert_eq!(
        changes(&initial, &data, &project).unwrap(),
        [("set_director", json!({"director":data}))]
    );
    let changed = json!({"world":{"director":{"enabled":true}}});
    assert!(changes(&initial, &data, &changed).is_err());
}
