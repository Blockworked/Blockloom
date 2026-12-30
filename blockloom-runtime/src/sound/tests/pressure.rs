use super::*;

const KICK: &str = "assets/sounds/kick.wav";

fn reserve(app: &mut App, path: &str) -> Handle<AudioSource> {
    let handle = app
        .world()
        .resource::<Assets<AudioSource>>()
        .reserve_handle();
    app.world_mut()
        .resource_mut::<SoundState>()
        .cache
        .insert(path.into(), handle.clone());
    handle
}

fn release(app: &mut App, handle: &Handle<AudioSource>) {
    let mut bytes = Vec::new();
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 48000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut file = hound::WavWriter::new(std::io::Cursor::new(&mut bytes), spec).unwrap();
    file.write_sample(100i16).unwrap();
    file.finalize().unwrap();
    app.world_mut()
        .resource_mut::<Assets<AudioSource>>()
        .insert(
            handle.id(),
            AudioSource {
                bytes: bytes.into(),
            },
        )
        .unwrap();
}

pub(super) fn warm(app: &mut App, path: &str) {
    let handle = reserve(app, path);
    release(app, &handle);
}

fn fixture() -> App {
    let mut app = app();
    app.init_asset::<FxSource>();
    app.add_systems(Update, (apply_sound_effects, maintain_voices).chain());
    warm(&mut app, KICK);
    app
}

fn tick(app: &mut App, effects: impl IntoIterator<Item = Effect>) {
    app.world_mut().resource_mut::<PendingEffects>().0 = effects.into_iter().collect();
    app.update();
}

fn state(app: &App) -> &SoundState {
    app.world().resource::<SoundState>()
}

fn actor(app: &mut App, name: &str) -> Entity {
    let entity = app.world_mut().spawn(Transform::default()).id();
    app.world_mut()
        .non_send_mut::<Engine>()
        .entities
        .insert(name.into(), entity);
    entity
}

fn cue(path: &str, at: Option<&str>) -> Effect {
    Effect::PlaySound {
        actor: "controller".into(),
        sound: path.into(),
        loop_: false,
        volume: 1.0,
        pitch: 1.0,
        bus: SoundBus::Sfx,
        at: at.map(str::to_string),
    }
}

#[test]
fn missing_listener_never_steals_a_ready_same_file_player() {
    let mut app = fixture();
    actor(&mut app, "bell");
    tick(&mut app, (0..8).map(|_| play("global")));
    let ids = state(&app).order.clone();
    tick(
        &mut app,
        [
            cue(KICK, Some("bell")),
            Effect::RetuneEmitterSound {
                actor: "bell".into(),
                sound: KICK.into(),
                volume: 0.25,
                pitch: 1.25,
            },
        ],
    );
    assert_eq!(state(&app).order, ids);
    assert_eq!(state(&app).waiting.len(), 1);
    app.world_mut().spawn((Transform::default(), WorldCamera));
    tick(&mut app, []);
    let live = state(&app);
    assert!(live.waiting.is_empty());
    assert_eq!(live.order, (1..=8).collect::<VecDeque<_>>());
    let voice = &live.voices[&8];
    assert_eq!((voice.volume, voice.pitch), (0.25, 1.25));
    assert!(
        app.world()
            .get::<AudioPlayer<FxSource>>(voice.entity)
            .is_some()
    );
    assert!(live.voices[&1].volume == 0.8);
}

#[test]
fn strict_target_loss_and_reused_ids_do_not_rebind_or_go_global() {
    let mut app = fixture();
    tick(&mut app, [cue(KICK, Some("gone"))]);
    assert!(state(&app).voices[&0].at.is_none());
    app.world_mut()
        .resource_mut::<SoundState>()
        .soundscape
        .strict_emitters = true;
    tick(&mut app, [cue(KICK, Some("gone")), play("ui")]);
    assert!(state(&app).warned_missing);
    assert_eq!(state(&app).voices.len(), 2);
    actor(&mut app, "pump");
    app.world_mut().spawn((Transform::default(), WorldCamera));
    tick(&mut app, [cue(KICK, Some("pump"))]);
    assert!(state(&app).voices[&2].pending.is_none());
    actor(&mut app, "pump");
    tick(&mut app, []);
    assert_eq!(state(&app).voices.len(), 2);
    assert!(!state(&app).voices.contains_key(&2));
}

#[test]
fn scoped_controls_leave_the_other_pump_and_the_global_cue_alone() {
    let mut app = fixture();
    actor(&mut app, "A");
    actor(&mut app, "B");
    app.world_mut().spawn((Transform::default(), WorldCamera));
    let pump = |id| Effect::PlaySound {
        actor: "switch".into(),
        sound: KICK.into(),
        loop_: true,
        volume: 1.,
        pitch: 1.,
        bus: SoundBus::Sfx,
        at: Some(String::from(id)),
    };
    tick(&mut app, [pump("A"), pump("B"), play("ui")]);
    let b = state(&app).voices[&1].entity;
    tick(
        &mut app,
        [Effect::RetuneEmitterSound {
            actor: "A".into(),
            sound: String::new(),
            volume: 0.5,
            pitch: 1.25,
        }],
    );
    assert_eq!(state(&app).voices[&0].pitch, 1.25);
    assert_eq!(state(&app).voices[&1].pitch, 1.);
    tick(
        &mut app,
        [Effect::StopEmitterSound {
            actor: "A".into(),
            sound: KICK.into(),
        }],
    );
    assert_eq!(state(&app).voices[&1].entity, b);
    assert_eq!(state(&app).voices.len(), 2);
    tick(
        &mut app,
        [Effect::StopSound {
            actor: "switch".into(),
            sound: KICK.into(),
        }],
    );
    assert!(state(&app).voices.is_empty());
}

fn full() -> App {
    let mut app = fixture();
    let mut events = vec![];
    for i in 0..16 {
        let path = format!("clip{i}.wav");
        warm(&mut app, &path);
        events.extend((0..8).map(|_| cue(&path, None)));
    }
    tick(&mut app, events);
    assert_eq!(state(&app).voices.len(), 128);
    assert!(state(&app).voices.values().all(|v| v.pending.is_none()));
    app
}

#[test]
fn cold_then_warm_promotes_ready_requests_without_head_of_line_blocking() {
    let mut app = full();
    let bell = reserve(&mut app, "bell.wav");
    tick(
        &mut app,
        [
            cue("bell.wav", None),
            play("ready"),
            Effect::SetSoundVolume {
                actor: "switch".into(),
                sound: "bell.wav".into(),
                volume: 0.4,
            },
        ],
    );
    assert_eq!(state(&app).waiting.len(), 1);
    assert!(state(&app).playing().contains("bell.wav"));
    assert_eq!(state(&app).order.front(), Some(&1));
    assert_eq!(state(&app).voices[&128].owner, "ready");
    release(&mut app, &bell);
    tick(&mut app, []);
    let live = state(&app);
    assert_eq!(live.order.front(), Some(&2));
    assert_eq!(live.voices[&129].volume, 0.4);
    assert!(live.waiting.is_empty());
    tick(&mut app, []);
    assert_eq!(state(&app).next, 130);
}

#[test]
fn waiting_is_bounded_expires_and_respects_stop() {
    let mut app = full();
    let handles: Vec<_> = (0..8)
        .map(|i| reserve(&mut app, &format!("late{i}.wav")))
        .collect();
    let saved = state(&app).order.clone();
    tick(
        &mut app,
        (0..256).map(|i| cue(&format!("late{}.wav", i % 8), None)),
    );
    assert_eq!(state(&app).waiting.len(), 16);
    assert!(
        state(&app)
            .waiting
            .iter()
            .filter(|w| w.voice.asset == "late0.wav")
            .count()
            <= 4
    );
    assert_eq!(state(&app).order, saved);
    tick(
        &mut app,
        [Effect::StopSound {
            actor: "switch".into(),
            sound: "late0.wav".into(),
        }],
    );
    assert!(!state(&app).playing().contains("late0.wav"));
    for _ in 0..20 {
        tick(&mut app, []);
    }
    assert!(state(&app).waiting.is_empty());
    for handle in handles {
        release(&mut app, &handle);
    }
    tick(&mut app, []);
    assert_eq!(state(&app).order, saved);
}

#[test]
fn expired_waiters_cannot_block_a_fresh_cold_request() {
    let mut app = full();
    app.init_resource::<Time<Real>>();
    for i in 0..17 {
        reserve(&mut app, &format!("held{i}.wav"));
    }
    tick(
        &mut app,
        (0..16).map(|i| cue(&format!("held{i}.wav"), None)),
    );
    assert_eq!(state(&app).waiting.len(), 16);
    app.world_mut()
        .resource_mut::<Time<Real>>()
        .advance_by(std::time::Duration::from_millis(300));
    tick(&mut app, [cue("held16.wav", None)]);
    assert_eq!(state(&app).waiting.len(), 1);
    assert!(state(&app).playing().contains("held16.wav"));
}

#[test]
fn a_stale_emitter_releases_its_slot_before_any_healthy_player() {
    for warm_start in [true, false] {
        let mut app = full();
        let actor_id = actor(&mut app, "pump");
        app.world_mut()
            .resource_mut::<SoundState>()
            .voices
            .get_mut(&127)
            .unwrap()
            .at = Some(("pump".into(), actor_id));
        let clip = reserve(&mut app, "bell.wav");
        if !warm_start {
            tick(&mut app, [cue("bell.wav", None)]);
            assert_eq!(state(&app).waiting.len(), 1);
        }
        actor(&mut app, "pump");
        release(&mut app, &clip);
        tick(&mut app, warm_start.then_some(cue("bell.wav", None)));
        let live = state(&app);
        assert_eq!(live.voices.len(), 128);
        assert_eq!(live.order.front(), Some(&0));
        assert!(!live.voices.contains_key(&127));
        assert_eq!(live.voices[&128].asset, "bell.wav");
    }
}

#[test]
fn a_failed_reload_with_resident_bytes_does_not_steal_a_slot() {
    let mut app = full();
    app.init_asset_loader::<bevy::audio::AudioLoader>();
    let handle = app
        .world()
        .resource::<AssetServer>()
        .load::<AudioSource>("missing-reload-test.wav");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while !matches!(
        app.world().resource::<AssetServer>().load_state(&handle),
        bevy::asset::LoadState::Failed(_)
    ) {
        assert!(
            std::time::Instant::now() < deadline,
            "the missing file should fail to load"
        );
        tick(&mut app, []);
        std::thread::yield_now();
    }
    release(&mut app, &handle);
    app.world_mut()
        .resource_mut::<SoundState>()
        .cache
        .insert("old.wav".into(), handle.clone());
    assert!(
        app.world()
            .resource::<Assets<AudioSource>>()
            .get(&handle)
            .is_some()
    );
    assert!(matches!(
        app.world().resource::<AssetServer>().load_state(&handle),
        bevy::asset::LoadState::Failed(_)
    ));
    let order = state(&app).order.clone();
    tick(&mut app, [cue("old.wav", None)]);
    assert_eq!(state(&app).order, order);
    assert!(!state(&app).cache.contains_key("old.wav"));
}

#[test]
fn malformed_positional_loops_are_rejected_without_a_listener() {
    for mut app in [fixture(), full()] {
        actor(&mut app, "pump");
        let bad = reserve(&mut app, "bad.wav");
        app.world_mut()
            .resource_mut::<Assets<AudioSource>>()
            .insert(
                bad.id(),
                AudioSource {
                    bytes: Arc::from([0, 1, 2]),
                },
            )
            .unwrap();
        let mut request = cue("bad.wav", Some("pump"));
        if let Effect::PlaySound { loop_, .. } = &mut request {
            *loop_ = true;
        }
        let order = state(&app).order.clone();
        tick(&mut app, [request]);
        assert_eq!(state(&app).order, order);
        assert!(state(&app).waiting.is_empty());
    }
}

#[test]
fn blocked_loops_survive_the_one_shot_window_but_never_survive_stop_or_replacement() {
    let mut app = full();
    actor(&mut app, "pump");
    let handle = reserve(&mut app, "slow.wav");
    let mut request = cue("slow.wav", Some("pump"));
    if let Effect::PlaySound { loop_, .. } = &mut request {
        *loop_ = true;
    }
    tick(&mut app, [request.clone()]);
    for _ in 0..20 {
        tick(&mut app, []);
    }
    assert_eq!(state(&app).waiting.len(), 1);
    actor(&mut app, "pump");
    tick(&mut app, []);
    assert!(state(&app).waiting.is_empty());
    tick(
        &mut app,
        [
            request,
            Effect::StopEmitterSound {
                actor: "pump".into(),
                sound: String::new(),
            },
        ],
    );
    release(&mut app, &handle);
    app.world_mut().spawn((Transform::default(), WorldCamera));
    tick(&mut app, []);
    assert!(state(&app).waiting.is_empty());
    assert_eq!(state(&app).next, 128);
}

#[test]
fn weather_competes_only_with_silent_weather_and_only_when_ready() {
    for shared in [true, false] {
        let mut app = app();
        app.init_asset::<FxSource>().init_resource::<Time<Real>>();
        let mut scape = scape();
        let count = if shared { 8 } else { 128 };
        let mut row = scape.weather[0].clone();
        scape.weather.clear();
        for i in 0..count {
            row.sound = if shared {
                KICK.into()
            } else {
                format!("rain{i}.wav")
            };
            scape.weather.push(row.clone());
        }
        app.world_mut()
            .resource_mut::<SoundState>()
            .reset(SoundMixer::default(), scape);
        app.world_mut().non_send_mut::<Engine>().running = true;
        let handles: Vec<_> = (0..count)
            .map(|i| {
                let path = state(&app).soundscape.weather[i].sound.clone();
                if shared && i > 0 {
                    state(&app).cache[&path].clone()
                } else {
                    reserve(&mut app, &path)
                }
            })
            .collect();
        app.add_systems(
            Update,
            (drive_soundscape, apply_sound_effects, maintain_voices).chain(),
        );
        tick(&mut app, []);
        let rows = |app: &App| {
            state(app)
                .voices
                .values()
                .filter_map(|v| v.weather)
                .collect::<std::collections::HashSet<_>>()
        };
        let before = rows(&app);
        assert_eq!(before.len(), count - 1);
        let loud = count - 1;
        app.world_mut()
            .resource_mut::<SoundState>()
            .soundscape
            .weather[loud]
            .from = -1.;
        tick(&mut app, []);
        assert_eq!(rows(&app), before);
        app.world_mut()
            .resource_mut::<SoundState>()
            .soundscape
            .prioritize_audible_weather = true;
        tick(&mut app, []);
        assert_eq!(rows(&app), before);
        release(&mut app, &handles[loud]);
        tick(&mut app, []);
        assert!(rows(&app).contains(&loud));
        assert!(!rows(&app).contains(&0));
        assert_eq!(rows(&app).len(), count - 1);
        tick(&mut app, [play("game")]);
        assert_eq!(state(&app).voices.len(), count);
        assert!(state(&app).voices.values().any(|v| v.owner == "game"));
    }
}

/// Drive a real Bevy player. Run through scripts/check-audio-output.py on Linux.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires the isolated PipeWire test output"]
fn isolated_player_output() {
    use bevy::audio::{AddAudioSource, AudioPlugin};
    use std::time::{Duration, Instant};
    assert_eq!(
        std::env::var("BLOCKLOOM_TEST_SINK").as_deref(),
        Ok("blockloom-test-output")
    );
    let mut app = app();
    app.add_plugins(AudioPlugin::default())
        .add_audio_source::<FxSource>();
    app.add_systems(Update, (apply_sound_effects, maintain_voices).chain());
    let mut taps = vec![0.; 400];
    taps[0] = 1.;
    taps[399] = 0.5;
    {
        let mut sound = app.world_mut().resource_mut::<SoundState>();
        sound.ir[2] = Some(Arc::new(RawIr::new(48_000, vec![taps])));
        sound.acoustics[2].reverb.mix = 1.;
    }
    for (i, pad) in [0, 1423, 0].into_iter().enumerate() {
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate: 48_000,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        };
        let mut bytes = Vec::new();
        let mut file = hound::WavWriter::new(std::io::Cursor::new(&mut bytes), spec).unwrap();
        for frame in 0..960 + pad {
            for sample in if (944..960).contains(&frame) {
                [0.5f32, -0.25]
            } else {
                [0.; 2]
            } {
                file.write_sample(sample).unwrap();
            }
        }
        file.finalize().unwrap();
        let handle = app
            .world_mut()
            .resource_mut::<Assets<AudioSource>>()
            .add(AudioSource {
                bytes: bytes.into(),
            });
        {
            let mut sound = app.world_mut().resource_mut::<SoundState>();
            sound.cache.insert(KICK.into(), handle);
            sound.soundscape.finish_room_echo = i == 2;
        }
        tick(&mut app, [cue(KICK, None)]);
        let entity = state(&app).voices.values().next().unwrap().entity;
        assert!(app.world().get::<AudioSink>(entity).is_some());
        let start = Instant::now();
        while !state(&app).voices.is_empty() {
            assert!(
                start.elapsed() < Duration::from_secs(2),
                "sink never completed"
            );
            std::thread::sleep(Duration::from_millis(2));
            tick(&mut app, []);
        }
        std::thread::sleep(Duration::from_millis(160));
    }
}

#[test]
fn corrupt_bytes_do_not_reach_bevy_or_evict_an_unrelated_loop() {
    let mut app = full();
    let invalid = reserve(&mut app, "broken.wav");
    app.world_mut()
        .resource_mut::<Assets<AudioSource>>()
        .insert(
            invalid.id(),
            AudioSource {
                bytes: Arc::from([1, 2, 3]),
            },
        )
        .unwrap();
    let order = state(&app).order.clone();
    tick(&mut app, [cue("broken.wav", None)]);
    assert_eq!(state(&app).order, order);
    assert!(state(&app).waiting.is_empty());
    tick(
        &mut app,
        [
            Effect::StopSound {
                actor: "a".into(),
                sound: String::new(),
            },
            cue("broken.wav", None),
        ],
    );
    assert!(state(&app).playing().is_empty());
    release(&mut app, &invalid);
    tick(&mut app, [cue("broken.wav", None)]);
    assert!(state(&app).playing().contains("broken.wav"));
}

#[test]
fn two_dimensional_gain_ignores_camera_height() {
    let ear = Vec3::new(0., 0., 999.);
    let source = Vec3::new(450., 0., -1.);
    assert_eq!(distance_gain(span(source, ear, false), false), 0.5);
    assert_eq!(distance_gain(span(source, ear, true), true), 0.);
}

#[test]
fn a_full_cold_queue_cannot_block_a_ready_burst_or_disturb_its_fifo() {
    let mut app = full();
    for i in 0..16 {
        reserve(&mut app, &format!("blocked{i}.wav"));
    }
    tick(
        &mut app,
        (0..16).map(|i| cue(&format!("blocked{i}.wav"), None)),
    );
    assert_eq!(state(&app).waiting.len(), 16);
    tick(&mut app, (0..12).map(|i| play(&format!("attack{i}"))));
    let live = state(&app);
    assert_eq!(live.waiting.len(), 16);
    assert_eq!(live.voices.len(), 128);
    assert_eq!(live.next, 140);
    assert_eq!(live.order.front(), Some(&8));
    for i in 4..12 {
        let v = &live.voices[&(128 + i)];
        assert_eq!(v.owner, format!("attack{i}"));
        assert!(v.pending.is_none());
    }
}

#[test]
fn older_eligible_requests_are_submitted_before_the_same_ticks_warm_cue() {
    let mut app = full();
    let held = reserve(&mut app, "held.wav");
    tick(&mut app, [cue("held.wav", None)]);
    release(&mut app, &held);
    tick(&mut app, [play("now")]);
    assert_eq!(state(&app).voices[&128].asset, "held.wav");
    assert_eq!(state(&app).voices[&129].owner, "now");
    assert!(state(&app).waiting.is_empty());
}

#[test]
fn a_stall_cannot_resurrect_an_expired_cue_before_a_warm_start() {
    let mut app = full();
    app.init_resource::<Time<Real>>();
    let alarm = reserve(&mut app, "alarm.wav");
    let music = reserve(&mut app, "music.wav");
    let mut theme = cue("music.wav", None);
    if let Effect::PlaySound { bus, .. } = &mut theme {
        *bus = SoundBus::Music;
    }
    tick(&mut app, [cue("alarm.wav", None), theme]);
    app.world_mut()
        .resource_mut::<Time<Real>>()
        .advance_by(std::time::Duration::from_secs(3));
    release(&mut app, &alarm);
    release(&mut app, &music);
    tick(&mut app, [play("ready")]);
    let live = state(&app);
    assert_eq!(live.next, 130);
    assert!(!live.playing().contains("alarm.wav"));
    assert_eq!(live.voices[&128].asset, "music.wav");
    assert_eq!(live.voices[&129].owner, "ready");
}

#[test]
fn stopping_an_unpositioned_cue_releases_its_validation_and_bytes() {
    let mut app = full();
    actor(&mut app, "pump");
    let handle = reserve(&mut app, "private.wav");
    tick(&mut app, [cue("private.wav", Some("pump"))]);
    app.world_mut()
        .resource_mut::<SoundState>()
        .cache
        .remove("private.wav");
    release(&mut app, &handle);
    tick(&mut app, []);
    assert_eq!(state(&app).waiting.len(), 1);
    let bytes = app
        .world()
        .resource::<Assets<AudioSource>>()
        .get(&handle)
        .unwrap()
        .bytes
        .clone();
    assert_eq!(Arc::weak_count(&bytes), 1);
    tick(
        &mut app,
        [Effect::StopSound {
            actor: "controller".into(),
            sound: "private.wav".into(),
        }],
    );
    assert!(state(&app).waiting.is_empty());
    assert_eq!(Arc::weak_count(&bytes), 0);
}

#[test]
fn stopping_the_run_releases_private_handles_and_clears_deferred_targets() {
    let mut app = full();
    let clock = reserve(&mut app, "late.wav");
    let weak = clock.id();
    tick(&mut app, [cue("late.wav", None)]);
    assert_eq!(state(&app).waiting.len(), 1);
    app.world_mut()
        .resource_mut::<SoundState>()
        .reset(SoundMixer::default(), Soundscape::default());
    assert!(state(&app).cache.is_empty());
    assert!(state(&app).waiting.is_empty());
    release(&mut app, &clock);
    tick(&mut app, []);
    assert!(!state(&app).cache.values().any(|h| h.id() == weak));
    assert!(state(&app).voices.is_empty());
}

#[cfg(target_os = "linux")]
fn install(app: &mut App, handle: &Handle<AudioSource>, level: [i16; 2]) {
    let spec = hound::WavSpec {
        channels: 2,
        sample_rate: 48000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut bytes = Vec::new();
    let mut wav = hound::WavWriter::new(std::io::Cursor::new(&mut bytes), spec).unwrap();
    for i in 0..48000 {
        for x in level {
            wav.write_sample(if i % 600 < 300 { x } else { -x })
                .unwrap();
        }
    }
    wav.finalize().unwrap();
    app.world_mut()
        .resource_mut::<Assets<AudioSource>>()
        .insert(
            handle.id(),
            AudioSource {
                bytes: bytes.into(),
            },
        )
        .unwrap();
}
#[cfg(target_os = "linux")]
fn looping(path: &str, at: Option<&str>, gain: f32) -> Effect {
    let mut event = cue(path, at);
    if let Effect::PlaySound { loop_, volume, .. } = &mut event {
        *loop_ = true;
        *volume = gain;
    }
    event
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires scripts/check-audio-output.py --pressure"]
fn isolated_capacity_output() {
    use bevy::audio::{AddAudioSource, AudioPlugin};
    use std::{thread::sleep, time::Duration};
    assert_eq!(
        std::env::var("BLOCKLOOM_TEST_SINK").as_deref(),
        Ok("blockloom-test-output")
    );
    let mut app = app();
    app.add_plugins(AudioPlugin::default())
        .add_audio_source::<FxSource>();
    app.add_systems(Update, (apply_sound_effects, maintain_voices).chain());
    app.world_mut()
        .resource_mut::<SoundState>()
        .soundscape
        .strict_emitters = true;
    let left = reserve(&mut app, KICK);
    let right = reserve(&mut app, "guard.wav");
    let cold = reserve(&mut app, "late.wav");
    install(&mut app, &left, [4096, 0]);
    install(&mut app, &right, [0, 2048]);
    // The oldest loop marks the left ear. Its neighbour guards the right.
    let mut events = vec![looping(KICK, None, 1.), looping("guard.wav", None, 1.)];
    events.extend((1..MAX_VOICES_PER_SOUND).map(|_| looping(KICK, None, 0.)));
    for i in events.len()..MAX_VOICES {
        let name = format!("filler{}.wav", i / MAX_VOICES_PER_SOUND);
        app.world_mut()
            .resource_mut::<SoundState>()
            .cache
            .insert(name.clone(), left.clone());
        events.push(looping(&name, None, 0.));
    }
    tick(&mut app, events);
    assert_eq!(state(&app).voices.len(), MAX_VOICES);
    for voice in state(&app).voices.values() {
        assert!(app.world().get::<AudioSink>(voice.entity).is_some());
    }
    let order = state(&app).order.clone();
    let guard = state(&app).voices[&1].entity;
    actor(&mut app, "bell");
    tick(
        &mut app,
        [
            looping(KICK, Some("bell"), 1.),
            looping("late.wav", None, 1.),
        ],
    );
    assert_eq!(state(&app).waiting.len(), 2);
    for _ in 0..30 {
        tick(&mut app, [looping(KICK, Some("gone"), 1.)]);
        assert_eq!(state(&app).order, order);
        sleep(Duration::from_millis(12));
    }
    tick(
        &mut app,
        [Effect::StopEmitterSound {
            actor: "bell".into(),
            sound: String::new(),
        }],
    );
    assert_eq!(state(&app).waiting.len(), 1);
    install(&mut app, &cold, [8192, 0]);
    tick(&mut app, []);
    assert!(state(&app).waiting.is_empty());
    assert!(!state(&app).voices.contains_key(&0));
    assert_eq!(state(&app).voices[&1].entity, guard);
    assert_eq!(state(&app).next, MAX_VOICES as u64 + 1);
    sleep(Duration::from_millis(340));
    tick(&mut app, [Effect::Stopped]);
    assert!(state(&app).voices.is_empty());
    sleep(Duration::from_millis(120));
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires scripts/check-audio-output.py --weather"]
fn isolated_weather_output() {
    use crate::atmosphere::Atmosphere;
    use bevy::audio::{AddAudioSource, AudioPlugin};
    use std::{thread::sleep, time::Duration};
    assert_eq!(
        std::env::var("BLOCKLOOM_TEST_SINK").as_deref(),
        Ok("blockloom-test-output")
    );
    let mut app = app();
    app.add_plugins(AudioPlugin::default())
        .add_audio_source::<FxSource>()
        .init_resource::<Time<Real>>()
        .init_resource::<Atmosphere>();
    app.add_systems(
        Update,
        (drive_soundscape, apply_sound_effects, maintain_voices).chain(),
    );
    app.world_mut().non_send_mut::<Engine>().running = true;
    let mut mix = scape();
    let mut row = mix.weather[0].clone();
    row.sound = KICK.into();
    row.source = WeatherSource::Wind;
    mix.weather = vec![row; 8];
    mix.weather[0].source = WeatherSource::Rain;
    mix.weather[0].from = 1.;
    mix.weather[0].to = 0.;
    mix.weather[7].source = WeatherSource::Rain;
    mix.weather[7].max_gain = 0.5;
    mix.weather[7].bus = SoundBus::Master;
    app.world_mut().resource_mut::<SoundState>().reset(
        SoundMixer {
            master_volume: 0.5,
            ..default()
        },
        mix,
    );
    let rain = reserve(&mut app, KICK);
    let alarm = reserve(&mut app, "alarm.wav");
    install(&mut app, &rain, [4096, 0]);
    install(&mut app, &alarm, [0, 2048]);
    tick(&mut app, [looping("alarm.wav", None, 1.)]);
    let alert = state(&app).voices[&7].entity;
    for (rain, allow, expected) in [
        (0., false, Some(0)),
        (1., false, None),
        (1., true, Some(7)),
        (0., true, Some(0)),
    ] {
        app.world_mut().resource_mut::<Atmosphere>().0.rain = rain;
        app.world_mut()
            .resource_mut::<SoundState>()
            .soundscape
            .prioritize_audible_weather = allow;
        tick(
            &mut app,
            [Effect::StopSound {
                actor: "switch".into(),
                sound: KICK.into(),
            }],
        );
        let live = state(&app);
        assert_eq!(live.voices.len(), 8);
        assert_eq!(live.voices[&7].entity, alert);
        assert!(live.playing().contains(KICK));
        assert!(live.voices.values().all(|v| v.pending.is_none()));
        let audible: Vec<_> = live
            .voices
            .values()
            .filter(|v| v.volume > 0.)
            .filter_map(|v| v.weather)
            .collect();
        assert_eq!(audible, expected.into_iter().collect::<Vec<_>>());
        sleep(Duration::from_millis(280));
    }
    app.world_mut().non_send_mut::<Engine>().running = false;
    tick(&mut app, [Effect::Stopped]);
    assert!(state(&app).voices.is_empty());
    sleep(Duration::from_millis(100));
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires scripts/check-audio-output.py --emitters"]
fn isolated_emitter_output() {
    use bevy::audio::{AddAudioSource, AudioPlugin, SpatialListener};
    use std::{thread::sleep, time::Duration};
    assert_eq!(
        std::env::var("BLOCKLOOM_TEST_SINK").as_deref(),
        Ok("blockloom-test-output")
    );
    let mut app = app();
    app.add_plugins((bevy::transform::TransformPlugin, AudioPlugin::default()))
        .add_audio_source::<FxSource>();
    app.add_systems(Update, (apply_sound_effects, maintain_voices).chain());
    let file = reserve(&mut app, KICK);
    install(&mut app, &file, [4096, 0]);
    app.world_mut()
        .spawn((Transform::default(), WorldCamera, SpatialListener::new(2.)));
    for (name, x) in [("A", -1.), ("B", 1.)] {
        let e = actor(&mut app, name);
        app.world_mut()
            .get_mut::<Transform>(e)
            .unwrap()
            .translation
            .x = x;
    }
    tick(
        &mut app,
        [looping(KICK, Some("A"), 1.), looping(KICK, Some("B"), 1.)],
    );
    let b = state(&app).voices[&1].entity;
    assert!(app.world().get::<SpatialAudioSink>(b).is_some());
    sleep(Duration::from_millis(350));
    tick(
        &mut app,
        [Effect::RetuneEmitterSound {
            actor: "A".into(),
            sound: KICK.into(),
            pitch: 2.,
            volume: 0.5,
        }],
    );
    sleep(Duration::from_millis(350));
    tick(
        &mut app,
        [Effect::StopEmitterSound {
            actor: "A".into(),
            sound: KICK.into(),
        }],
    );
    assert_eq!(state(&app).voices.len(), 1);
    assert_eq!(state(&app).voices[&1].entity, b);
    sleep(Duration::from_millis(350));
    tick(
        &mut app,
        [Effect::StopSound {
            actor: "switch".into(),
            sound: KICK.into(),
        }],
    );
    assert!(state(&app).voices.is_empty());
    sleep(Duration::from_millis(100));
}

#[test]
#[ignore = "native audio capacity timing comparison"]
fn queue_cost() {
    use std::time::Instant;
    let mut empty = full();
    let mut waiting = full();
    let mut held = Vec::new();
    for i in 0..16 {
        let name = format!("slow{i}.wav");
        reserve(&mut waiting, &name);
        let mut event = cue(&name, None);
        if let Effect::PlaySound { loop_, .. } = &mut event {
            *loop_ = true;
        }
        held.push(event);
    }
    tick(&mut waiting, held);
    let mut pairs = [Vec::new(), Vec::new()];
    for i in 0..32 {
        for j in [i % 2, 1 - i % 2] {
            let test = if j == 0 { &mut empty } else { &mut waiting };
            let start = Instant::now();
            for _ in 0..100 {
                tick(test, []);
            }
            let elapsed = start.elapsed().as_nanos() / 100;
            assert_eq!(state(test).voices.len(), 128);
            assert_eq!(state(test).waiting.len(), j * 16);
            if i >= 2 {
                pairs[j].push(elapsed);
            }
        }
    }
    for (slots, mut times) in [0, 16].into_iter().zip(pairs) {
        times.sort_unstable();
        eprintln!(
            "128 active, {slots} waiting, mean step ns per run, p50 {} p95 {} max {}",
            times[15], times[28], times[29]
        );
    }
}

#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
mod acoustics;
