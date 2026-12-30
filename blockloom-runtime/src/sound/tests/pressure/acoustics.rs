//! Check the active decoder, including transitions between presentation ticks.
use super::*;
use bevy::audio::Decodable;
use propagation::{Cue, Decoder};

fn acoustic_fixture() -> (App, Entity, Entity) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let mut app = fixture();
    app.init_asset::<Cue>()
        .init_resource::<crate::tiles::Level>();
    let dir = std::env::temp_dir().join(format!(
        "loom-acoustic-test-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir(&dir).unwrap();
    std::fs::create_dir(dir.join("assets")).unwrap();
    let scene = {
        let mut engine = app.world_mut().non_send_mut::<Engine>();
        engine.running = true;
        engine.rebuild = false;
        engine.project_dir = Some(dir.clone());
        engine.project.world.mode = Mode::ThreeD;
        engine.project.active_scene().id.clone()
    };
    app.world_mut().resource_mut::<Dimension>().0 = Mode::ThreeD;
    let bell = actor(&mut app, "bell");
    let panel = actor(&mut app, "panel");
    app.world_mut()
        .get_mut::<Transform>(bell)
        .unwrap()
        .translation = Vec3::NEG_X * 2.;
    app.world_mut()
        .get_mut::<Transform>(panel)
        .unwrap()
        .translation = Vec3::X * 5.1;
    let camera = app
        .world_mut()
        .spawn((
            WorldCamera,
            Transform::default(),
            bevy::audio::SpatialListener::default(),
        ))
        .id();
    std::fs::write(
        dir.join("assets/acoustics.json"),
        serde_json::json!({
            "version":1,"scene":scene,"sounds":{(KICK):"Full"},
            "materials":{"tile":{"absorption":[0.,0.,0.]}},
            "surfaces":[{"actor":"panel","half":[0.1,2.,2.],"material":"tile"}]
        })
        .to_string(),
    )
    .unwrap();
    tick(&mut app, []);
    std::fs::remove_dir_all(&dir).unwrap();
    (app, panel, camera)
}

fn decoder(app: &App) -> Decoder {
    let entity = state(app).voices[&0].entity;
    let player = app.world().get::<AudioPlayer<Cue>>(entity).unwrap();
    app.world()
        .resource::<Assets<Cue>>()
        .get(&player.0)
        .unwrap()
        .decoder()
}

fn looping() -> Effect {
    let mut effect = cue(KICK, Some("bell"));
    if let Effect::PlaySound { loop_, .. } = &mut effect {
        *loop_ = true;
    }
    effect
}

#[test]
fn one_admitted_emitter_owns_all_arrivals_and_deletion_cuts_the_tail() {
    let (mut app, _, _) = acoustic_fixture();
    tick(&mut app, [cue(KICK, Some("bell"))]);
    let live = state(&app);
    assert_eq!(live.voices.len(), 1);
    let voice = &live.voices[&0];
    let player = app.world().get::<AudioPlayer<Cue>>(voice.entity).unwrap();
    let clip = app
        .world()
        .resource::<Assets<Cue>>()
        .get(&player.0)
        .unwrap();
    let mut kept = clip.decoder();
    let mut stopped = clip.decoder();
    assert_eq!(stopped.next(), Some(0.));
    assert!(!state(&app).playing().contains(KICK));
    let channels: Vec<_> = kept.by_ref().collect();
    let pulses: Vec<_> = channels
        .chunks_exact(2)
        .enumerate()
        .filter(|(_, lr)| lr[0] != 0. || lr[1] != 0.)
        .collect();
    assert_eq!(pulses.len(), 2);
    assert_eq!(pulses[0].0, (48000_f32 * 2. / 343.).ceil() as usize);
    assert_eq!(pulses[1].0, (48000_f32 * 12. / 343.).ceil() as usize);
    assert!(pulses[0].1[0] > pulses[0].1[1]);
    assert_eq!(pulses[1].1[0], 0.);
    assert!(pulses[1].1[1] > 0.);
    actor(&mut app, "bell");
    tick(&mut app, []);
    assert!(state(&app).voices.is_empty());
    assert!(stopped.all(|v| v == 0.));
}

#[test]
fn closing_and_reopening_before_the_next_pull_cancels_both_arrivals() {
    let (mut app, panel, _) = acoustic_fixture();
    tick(&mut app, [cue(KICK, Some("bell"))]);
    let entity = state(&app).voices[&0].entity;
    let mut decoder = decoder(&app);
    assert_eq!(decoder.next(), Some(0.));
    for x in [-1., 5.1] {
        app.world_mut()
            .get_mut::<Transform>(panel)
            .unwrap()
            .translation
            .x = x;
        tick(&mut app, []);
    }
    assert!(decoder.all(|v| v == 0.));
    assert_eq!(state(&app).voices.len(), 1);
    assert!(app.world().get::<AudioPlayer<FxSource>>(entity).is_none());
}

#[test]
fn lost_geometry_keeps_one_cursor_and_new_cues_take_the_ordinary_route() {
    let (mut app, _, _) = acoustic_fixture();
    tick(&mut app, [looping()]);
    let entity = state(&app).voices[&0].entity;
    let mut decoder = decoder(&app);
    assert!(decoder.by_ref().take(100).all(|v| v == 0.));
    app.world_mut()
        .non_send_mut::<Engine>()
        .entities
        .remove("panel");
    tick(&mut app, [cue(KICK, Some("bell"))]);
    assert_eq!(state(&app).voices.len(), 2);
    let ordinary = state(&app).voices[&1].entity;
    assert!(app.world().get::<AudioPlayer<FxSource>>(ordinary).is_some());
    assert!(app.world().get::<AudioPlayer<Cue>>(ordinary).is_none());
    assert!(app.world().get::<AudioPlayer<FxSource>>(entity).is_none());
    let left = decoder.next().unwrap();
    let right = decoder.next().unwrap();
    assert!(left > right && right > 0.);
    for _ in 0..2000 {
        assert_eq!(decoder.next(), Some(left));
        assert_eq!(decoder.next(), Some(right));
    }
    tick(
        &mut app,
        [Effect::StopSound {
            actor: "controller".into(),
            sound: KICK.into(),
        }],
    );
    assert!(state(&app).voices.is_empty());
    assert_eq!(decoder.next(), None);
}

#[test]
fn turning_before_arrival_changes_both_pans_without_restarting_time() {
    let (mut app, _, camera) = acoustic_fixture();
    tick(&mut app, [cue(KICK, Some("bell"))]);
    let mut player = decoder(&app);
    assert!(player.by_ref().take(200).all(|s| s == 0.));
    app.world_mut()
        .get_mut::<Transform>(camera)
        .unwrap()
        .rotation = Quat::from_rotation_y(std::f32::consts::PI);
    tick(&mut app, []);
    let after: Vec<_> = player.collect();
    let at = |metres: f32| {
        let i = ((48000. * metres / 343.).ceil() as usize - 100) * 2;
        [after[i], after[i + 1]]
    };
    let [l, r] = at(2.);
    assert!(r > l);
    let [l, r] = at(12.);
    assert!(l > 0. && r == 0.);
}

#[test]
fn retuning_does_not_restart_delays_and_a_different_camera_cannot_inherit_the_player() {
    let (mut app, _, camera) = acoustic_fixture();
    tick(&mut app, [looping()]);
    let mut player = decoder(&app);
    assert!(player.by_ref().take(40).all(|s| s == 0.));
    for pitch in [0.8, 1.] {
        tick(
            &mut app,
            [Effect::RetuneEmitterSound {
                actor: "bell".into(),
                sound: KICK.into(),
                volume: 0.5,
                pitch,
            }],
        );
        assert!(player.next().unwrap() > 0.);
        assert!(player.next().unwrap() > 0.);
    }
    app.world_mut().despawn(camera);
    app.world_mut().spawn((
        WorldCamera,
        Transform::default(),
        bevy::audio::SpatialListener::default(),
    ));
    tick(&mut app, []);
    assert_eq!(player.next(), None);
}

#[test]
fn unqualified_rooms_or_an_existing_room_response_keep_the_ordinary_player() {
    for case in 0..4 {
        let (mut app, _, _) = acoustic_fixture();
        match case {
            0 => {
                app.world_mut().remove_resource::<crate::tiles::Level>();
            }
            1 => {
                let mut level = app.world_mut().resource_mut::<crate::tiles::Level>();
                let room = level.rooms.entry("platform".into()).or_default();
                room.doorway_3d.to = "upper".into();
            }
            2 => {
                app.world_mut().resource_mut::<SoundState>().acoustics[2]
                    .reverb
                    .mix = 0.5;
            }
            _ => {
                app.world_mut().resource_mut::<SoundState>().acoustics[2].impulse =
                    "assets/room.wav".into();
            }
        }
        tick(&mut app, [cue(KICK, Some("bell"))]);
        let entity = state(&app).voices[&0].entity;
        assert!(
            app.world().get::<AudioPlayer<FxSource>>(entity).is_some(),
            "case {case}"
        );
        assert!(app.world().get::<AudioPlayer<Cue>>(entity).is_none());
    }
}

#[test]
fn a_stalled_producer_does_not_unseal_a_room() {
    let (mut app, panel, _) = acoustic_fixture();
    app.world_mut()
        .get_mut::<Transform>(panel)
        .unwrap()
        .translation
        .x = -1.;
    tick(&mut app, [looping()]);
    let mut player = decoder(&app);
    assert_eq!(
        player.by_ref().take(48_000).filter(|s| *s == 0.).count(),
        48_000
    );
    app.world_mut()
        .get_mut::<Transform>(panel)
        .unwrap()
        .translation
        .x = 5.1;
    tick(&mut app, []);
    assert_eq!(player.by_ref().take(560).filter(|s| *s == 0.).count(), 560);
    assert!(player.next().unwrap() > 0.);
}
