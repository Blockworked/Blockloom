//! Study 223. A local, test-only dry phrase compared with an authored pair.
#![cfg(not(any(target_arch = "wasm32", target_os = "android")))]

use blockloom_core::hearing::{Caption, CaptionBoard};
use blockloom_core::sound::SoundBus;
use blockloom_core::soundscape::{DuckRule, DuckTrigger};

const MS: u32 = 48;
const BLOCK: u32 = 128;
const DISPLAY: u32 = 800;
const ATTACK: u32 = 24 * MS;
const RELEASE: u32 = 80 * MS;
const FALLBACK: u32 = 120 * MS;
const READ: u32 = 1500 * MS;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Route {
    run: u32,
    scene: u32,
    revision: u32,
}

#[derive(Clone, Copy)]
struct Occurrence {
    route: Route,
    tick: u64,
    sequence: u64,
    french: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Output {
    Waiting,
    Ready,
    Silent,
}

enum Phase {
    Waiting,
    Reserved(u32),
    Speaking(usize),
    Text,
}

struct Line {
    event: Occurrence,
    deadline: u32,
    phase: Phase,
    caption_at: Option<u32>,
    sent: bool,
    pcm: &'static [f32],
}

#[derive(Debug, PartialEq)]
enum Admission {
    Accepted,
    Stale,
    Duplicate,
    Busy,
}

#[derive(Default)]
struct LocalRoute {
    route: Route,
    last: u64,
    active: Option<Line>,
    board: CaptionBoard,
    level: f32,
}

fn duck() -> DuckRule {
    DuckRule {
        trigger: DuckTrigger::Sound("probe".into()),
        target: SoundBus::Music,
        amount: 0.5,
        attack: 0.024,
        release: 0.080,
    }
}

impl LocalRoute {
    // Compare queued events with the newest authority stamp before starting a local clock.
    fn admit(&mut self, event: Occurrence, tick: u64, owned: bool, now: u32) -> Admission {
        if !owned || self.route != event.route || event.tick > tick || tick - event.tick >= 12 {
            return Admission::Stale;
        }
        if event.sequence <= self.last {
            return Admission::Duplicate;
        }
        self.last = event.sequence;
        if self.active.is_some() {
            return Admission::Busy;
        }
        self.active = Some(Line {
            event,
            deadline: now + FALLBACK,
            phase: Phase::Waiting,
            caption_at: None,
            sent: false,
            // Opposite signs distinguish the two immutable locale probes.
            pcm: if event.french {
                &[-0.16; 20160]
            } else {
                &[0.16; 20160]
            },
        });
        Admission::Accepted
    }

    // The display can still fall back when there are no audio callbacks.
    fn poll(&mut self, now: u32, current: Route, valid: bool, output: Output) {
        if (self.route.run, self.route.scene) != (current.run, current.scene) {
            *self = Self::default();
        }
        self.route = current;
        let Some(line) = &mut self.active else { return };
        if !valid
            || line.event.route != current
            || line.caption_at.is_some_and(|at| now >= at + READ)
        {
            self.active = None;
            self.board.clear();
            return;
        }
        if output == Output::Silent || (line.caption_at.is_none() && now >= line.deadline) {
            line.phase = Phase::Text;
            line.caption_at.get_or_insert(now);
        } else if matches!(line.phase, Phase::Waiting)
            && output == Output::Ready
            && now + ATTACK + BLOCK < line.deadline
        {
            line.phase = Phase::Reserved(ATTACK);
        }
        if line.caption_at.is_some() && !line.sent {
            self.board.push(Caption {
                id: line.event.sequence,
                text: if line.event.french {
                    "Prenez le monte-charge"
                } else {
                    "Use the service lift"
                }
                .into(),
                priority: 1,
                group: None,
            });
            line.sent = true;
        }
    }

    // No allocation or text work in the sample path. Only music receives the envelope.
    fn sample(&mut self, now: u32, rule: &DuckRule, music: f32, critical: f32) -> (f32, f32) {
        let mut voice = 0.0;
        let mut dipping = false;
        if let Some(line) = &mut self.active {
            if let Phase::Reserved(left) = line.phase {
                if now + left >= line.deadline {
                    line.phase = Phase::Text;
                    line.caption_at = Some(now);
                } else if left == 0 {
                    line.phase = Phase::Speaking(0);
                    line.caption_at = Some(now);
                }
            }
            match &mut line.phase {
                Phase::Reserved(left) => {
                    *left -= 1;
                    dipping = true;
                }
                Phase::Speaking(index) => {
                    voice = line.pcm[*index];
                    *index += 1;
                    dipping = true;
                    if *index == line.pcm.len() {
                        line.phase = Phase::Text;
                    }
                }
                Phase::Waiting | Phase::Text => {}
            }
        }
        self.level = rule.step(self.level, dipping, 1.0 / 48_000.0);
        (music * rule.factor(self.level) + critical + voice, voice)
    }
}

fn first() -> Occurrence {
    Occurrence {
        route: Route::default(),
        tick: 100,
        sequence: 1,
        french: false,
    }
}

#[test]
fn an_authored_premix_and_a_reserved_phrase_both_reach_the_same_first_word_gain() {
    let rule = duck();
    let mut offsets = Vec::new();
    for trial in 0..20 {
        let mut local = LocalRoute::default();
        let event = first();
        let receipt = trial * 37;
        assert_eq!(local.admit(event, 101, true, receipt), Admission::Accepted);
        let mut onset = None;
        let mut displayed = None;
        for frame in receipt..receipt + 96 * MS {
            if frame.is_multiple_of(BLOCK) || frame.is_multiple_of(DISPLAY) {
                local.poll(frame, event.route, true, Output::Ready);
            }
            if frame.is_multiple_of(DISPLAY) && !local.board.lines().is_empty() {
                displayed.get_or_insert(frame);
            }
            let (mix, voice) = local.sample(frame, &rule, 0.24, 0.032);
            if voice != 0.0 && onset.is_none() {
                onset = Some(frame);
                // A preloaded authored clip over an already balanced bed.
                let manual_mix = 0.24 * 0.5 + 0.032 + 0.16;
                assert!((mix - manual_mix).abs() < 1e-5);
                assert!(rule.factor(local.level) <= 0.501);
                assert_eq!(local.active.as_ref().unwrap().caption_at, Some(frame));
            }
            assert!(mix.abs() < 1.0);
        }
        offsets.push(displayed.unwrap() - onset.unwrap());
    }
    offsets.sort_unstable();
    assert!(offsets[19] <= DISPLAY + BLOCK);
    eprintln!(
        "Caption board delay in frames at 48000 Hz, p95 {}, max {}",
        offsets[18], offsets[19]
    );
}

#[test]
fn no_output_and_late_decode_fall_back_once_without_a_late_start() {
    let rule = duck();
    let event = first();
    let mut stalled = LocalRoute::default();
    stalled.admit(event, 100, true, 0);
    stalled.poll(0, event.route, true, Output::Ready);
    assert_eq!(stalled.sample(FALLBACK, &rule, 0.25, 0.5), (0.75, 0.0));
    assert_eq!(stalled.level, 0.0);
    for initial in [Output::Waiting, Output::Silent, Output::Ready] {
        let mut local = LocalRoute::default();
        local.admit(event, 100, true, 0);
        // Even an apparently ready sink can stop pulling before commitment.
        for now in (0..=160 * MS).step_by(DISPLAY as usize) {
            local.poll(now, event.route, true, initial);
            if initial == Output::Silent || now >= FALLBACK {
                assert_eq!(local.board.lines().len(), 1);
            }
        }
        let at = local.active.as_ref().unwrap().caption_at.unwrap();
        assert!(at + DISPLAY <= 160 * MS);
        for now in 160 * MS..240 * MS {
            local.poll(now, event.route, true, Output::Ready);
            assert_eq!(local.sample(now, &rule, 0.25, 0.5), (0.75, 0.0));
        }
        local.poll(at + READ - 1, event.route, true, Output::Ready);
        assert_eq!(local.board.lines().len(), 1);
        local.poll(at + READ, event.route, true, Output::Ready);
        assert!(local.board.lines().is_empty());
    }
}

#[test]
fn a_withdrawn_route_releases_only_music_and_never_replays_after_device_loss() {
    let rule = duck();
    let event = first();
    for cancel in [0, 12 * MS, ATTACK + BLOCK] {
        let mut local = LocalRoute::default();
        local.admit(event, 100, true, 0);
        local.poll(0, event.route, true, Output::Ready);
        let mut heard = false;
        for frame in 0..cancel {
            heard |= local.sample(frame, &rule, 0.25, 0.5).1 != 0.0;
        }
        assert_eq!(heard, cancel > ATTACK);
        local.poll(cancel, event.route, false, Output::Ready);
        assert!(local.board.lines().is_empty());
        for frame in cancel..=cancel + RELEASE + BLOCK {
            let (mix, voice) = local.sample(frame, &rule, 0.25, 0.5);
            assert_eq!(voice, 0.0);
            assert_eq!(mix, 0.25 * rule.factor(local.level) + 0.5);
        }
        assert_eq!(local.level, 0.0);
    }

    let mut local = LocalRoute::default();
    local.admit(event, 100, true, 0);
    local.poll(0, event.route, true, Output::Ready);
    for frame in 0..=ATTACK {
        local.sample(frame, &rule, 0.24, 0.032);
    }
    local.poll(ATTACK + 1, event.route, true, Output::Silent);
    local.poll(ATTACK + BLOCK, event.route, true, Output::Ready);
    assert_eq!(local.board.lines().len(), 1);
    assert_eq!(local.sample(ATTACK + BLOCK, &rule, 0.24, 0.032).1, 0.0);
}

#[test]
fn the_current_route_rejects_replays_stale_batches_and_foreign_seats() {
    let mut local = LocalRoute::default();
    let event = first();
    assert_eq!(local.admit(event, 100, false, 0), Admission::Stale);
    assert_eq!(local.admit(event, 112, true, 0), Admission::Stale);
    assert_eq!(local.admit(event, 99, true, 0), Admission::Stale);
    assert_eq!(local.admit(event, 100, true, 0), Admission::Accepted);
    assert_eq!(local.admit(event, 101, true, 1), Admission::Duplicate);
    for sequence in 2..100 {
        assert_eq!(
            local.admit(Occurrence { sequence, ..event }, 101, true, 1),
            Admission::Busy
        );
    }
    local.poll(1, event.route, true, Output::Silent);
    let label = local.board.lines()[0].text.clone();
    local.poll(1 + READ, event.route, true, Output::Ready);
    let second = Occurrence {
        sequence: 100,
        tick: 200,
        ..event
    };
    assert_eq!(
        local.admit(second, 201, true, 1 + READ),
        Admission::Accepted
    );
    local.poll(1 + READ, event.route, true, Output::Silent);
    assert_eq!(local.board.lines()[0].text, label);

    let next = Route {
        revision: 1,
        ..event.route
    };
    local.poll(READ + 2, next, true, Output::Ready);
    assert!(local.board.lines().is_empty());
    assert_eq!(local.admit(second, 201, true, READ + 3), Admission::Stale);
    let revised = Occurrence {
        sequence: 101,
        route: next,
        french: true,
        ..second
    };
    assert_eq!(
        local.admit(revised, 201, true, READ + 3),
        Admission::Accepted
    );
    local.poll(READ + 3, next, true, Output::Silent);
    assert_ne!(local.board.lines()[0].text, label);
    for route in [Route { scene: 1, ..next }, Route { run: 1, ..next }] {
        local.poll(READ + 4, route, true, Output::Ready);
        assert!(local.board.lines().is_empty());
        assert_eq!(
            local.admit(Occurrence { route, ..event }, 100, true, READ + 5),
            Admission::Accepted
        );
    }
}

#[test]
fn a_single_music_and_phrase_player_leaves_an_independent_critical_probe_alone() {
    use rodio::{ChannelCount, SampleRate, Source};

    struct Stem {
        local: LocalRoute,
        rule: DuckRule,
        frame: u32,
    }
    impl Iterator for Stem {
        type Item = f32;
        fn next(&mut self) -> Option<f32> {
            let mixed = self.local.sample(self.frame, &self.rule, 0.24, 0.0);
            self.frame += 1;
            Some(mixed.0)
        }
    }
    impl Source for Stem {
        fn current_span_len(&self) -> Option<usize> {
            None
        }
        fn channels(&self) -> ChannelCount {
            ChannelCount::new(1).unwrap()
        }
        fn sample_rate(&self) -> SampleRate {
            SampleRate::new(48000).unwrap()
        }
        fn total_duration(&self) -> Option<std::time::Duration> {
            None
        }
    }
    for french in [false, true] {
        let mut local = LocalRoute::default();
        let event = Occurrence { french, ..first() };
        local.admit(event, 101, true, 0);
        local.poll(0, event.route, true, Output::Ready);
        let source = Stem {
            local,
            rule: duck(),
            frame: 0,
        };
        let end = ATTACK + 20160;
        let critical = |frame| if frame == ATTACK + 1 { 0.52 } else { 0.032 };
        let stops = end + RELEASE + BLOCK;
        let (mixer, out) = rodio::mixer::mixer(source.channels(), source.sample_rate());
        mixer.add(rodio::buffer::SamplesBuffer::new(
            source.channels(),
            source.sample_rate(),
            (0..stops).map(critical).collect::<Vec<_>>(),
        ));
        let (player, queue) = rodio::Player::new();
        player.append(source);
        mixer.add(queue);
        let mut rendered = 0;
        for (i, sample) in out.take(stops as usize).enumerate() {
            let frame = i as u32;
            rendered += 1;
            let bed = sample - critical(frame);
            assert!(sample.abs() < 1.0);
            if frame < ATTACK {
                assert!((0.1199..0.2401).contains(&bed));
            } else if frame < end {
                let extracted = bed - 0.12;
                assert!((extracted - if french { -0.16 } else { 0.16 }).abs() < 1e-5);
                // A louder critical effect still masks the phrase.
                assert_eq!(critical(frame) > extracted.abs(), frame == ATTACK + 1);
            } else if frame > end + RELEASE {
                assert!((bed - 0.24).abs() < 1e-5);
            }
        }
        assert_eq!(rendered, stops);
    }
}

// Run the authored control through both real VM routes and the local audio absorber.
#[test]
fn an_authored_pair_retires_and_repeats_on_direct_and_integrated_clients() {
    use super::{SoundState, apply_sound_effects, drive_soundscape, maintain_voices};
    use crate::engine::{Engine, PendingEffects};
    use crate::server::{Following, IntegratedServer};
    use crate::simulation::SimStep;
    use crate::sound_fx::FxSource;
    use bevy::audio::{AudioPlayer, AudioSink, AudioSource, Decodable};
    use bevy::prelude::*;
    use blockloom_core::blocks::{Instruction, InstructionKind as K, Strand};
    use blockloom_core::project::{Actor, Project};
    use blockloom_core::scene::{Mode, Visual};
    use blockloom_core::value::Value;
    use blockloom_core::vm::{Effect, Event};
    use std::time::{Duration, Instant};

    const PATH: &str = "assets/probe.wav";

    #[derive(Default, Resource)]
    struct Tap {
        starts: u64,
        retires: u64,
        local: LocalRoute,
    }

    fn observe(
        effects: Res<PendingEffects>,
        engine: NonSend<Engine>,
        sound: Res<SoundState>,
        following: Option<ResMut<Following>>,
        mut tap: ResMut<Tap>,
    ) {
        // Reduce the existing local test tap to opaque tick numbers on receipt.
        let mut starts = Vec::new();
        let latest = if let Some(mut server) = following {
            for (_, tick) in server.trace.as_mut().unwrap().drain(..) {
                for effect in tick.effects {
                    if matches!(effect, Effect::PlaySound { .. }) {
                        starts.push(tick.tick);
                    }
                }
            }
            server.last_tick
        } else {
            engine.contact_ticks
        };
        let mut origins = starts.into_iter();
        for pair in effects.0.windows(2) {
            let Effect::Say { actor, text } = &pair[0] else {
                continue;
            };
            let now = (tap.starts + tap.retires) as u32 * DISPLAY;
            match &pair[1] {
                Effect::PlaySound {
                    actor: owner,
                    sound: path,
                    at: None,
                    ..
                } => {
                    assert!(owner == actor && engine.speech.get(actor) == Some(text));
                    assert!(
                        sound
                            .voices
                            .values()
                            .any(|v| v.asset == *path && v.owner == *actor)
                    );
                    tap.starts += 1;
                    let event = Occurrence {
                        tick: origins.next().unwrap_or(latest),
                        sequence: tap.starts,
                        ..first()
                    };
                    let result = tap.local.admit(event, latest, true, now);
                    if latest - event.tick >= 12 {
                        assert_eq!(result, Admission::Stale);
                        continue;
                    }
                    assert_eq!(result, Admission::Accepted);
                    tap.local.poll(now, event.route, true, Output::Silent);
                    assert!(tap.local.board.lines()[0].text == *text);
                    assert_eq!(tap.local.level, 0.0);
                }
                Effect::StopSound { .. } => {
                    assert!(text.is_empty() && !engine.speech.contains_key(actor));
                    assert!(sound.voices.is_empty());
                    tap.retires += 1;
                    tap.local.poll(now, Route::default(), false, Output::Silent);
                    assert!(tap.local.board.lines().is_empty());
                }
                _ => {}
            }
        }
        assert!(origins.next().is_none());
    }

    fn probe() -> AudioSource {
        let mut data = Vec::new();
        let mut writer = hound::WavWriter::new(
            std::io::Cursor::new(&mut data),
            hound::WavSpec {
                channels: 1,
                sample_rate: 48_000,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )
        .unwrap();
        for _ in 0..20160 {
            writer.write_sample(5243i16).unwrap();
        }
        writer.finalize().unwrap();
        AudioSource { bytes: data.into() }
    }

    blockloom_core::value::register_blockloom_operators();
    for integrated in [false, true] {
        for file_duck in [false, true] {
            let mode = Mode::TwoD;
            let mut project = Project::starter("Dry control", mode);
            let mut actor = Actor::new(
                "Guide",
                Visual::Rect {
                    color: "#FFFFFF".into(),
                    size: [10.0, 10.0],
                },
            );
            let key = |name: &str| Instruction::new(K::WhenKeyPressed { key: name.into() });
            let say = |text: &str| {
                Instruction::new(K::Say {
                    text: Value::text(text),
                })
            };
            actor.graph.strands = vec![
                Strand::with_instructions(
                    0,
                    0,
                    vec![
                        key("space"),
                        say("Use the service lift"),
                        Instruction::new(K::PlaySound {
                            sound: Value::text(PATH),
                            volume: Value::number(100.0),
                            pitch: Value::number(1.0),
                            loop_: false,
                            bus: SoundBus::Sfx,
                        }),
                    ],
                )
                .into(),
                Strand::with_instructions(
                    0,
                    200,
                    vec![
                        key("enter"),
                        say(""),
                        Instruction::new(K::StopSound {
                            sound: Value::text(PATH),
                        }),
                    ],
                )
                .into(),
            ];
            project.actors = vec![actor];
            if file_duck {
                project.world.soundscape.ducking.push(DuckRule {
                    trigger: DuckTrigger::Sound(PATH.into()),
                    ..duck()
                });
            } else {
                project.settings.sound.music_volume = 0.5;
            }
            let (_editor, incoming) = std::sync::mpsc::channel();
            let mut engine = Engine::new(incoming, mode);
            engine.project = project.clone();
            if !integrated {
                engine.vm.load(&project);
            }
            let mut app = crate::simulation::headless(engine, mode, true);
            if integrated {
                crate::server::follow(&mut app, IntegratedServer::start(project, mode));
                app.world_mut().resource_mut::<Following>().trace = Some(Vec::new());
            }
            app.init_asset::<AudioSource>()
                .init_asset::<FxSource>()
                .init_resource::<Tap>()
                .add_systems(
                    FixedUpdate,
                    (apply_sound_effects, observe)
                        .chain()
                        .after(SimStep::Joints)
                        .before(SimStep::Animation)
                        .in_set(crate::world::SimulationSet),
                )
                .add_systems(
                    Update,
                    (drive_soundscape, maintain_voices)
                        .chain()
                        .after(crate::world::RebuildSet),
                );
            app.update();
            let handle = app
                .world_mut()
                .resource_mut::<Assets<AudioSource>>()
                .add(probe());
            app.world_mut()
                .resource_mut::<SoundState>()
                .cache
                .insert(PATH.into(), handle);

            for (key, target) in [("space", 1), ("enter", 2), ("space", 3)] {
                app.world_mut()
                    .non_send_mut::<Engine>()
                    .fire(Event::Key(key.into()));
                let end = Instant::now() + Duration::from_secs(10);
                loop {
                    app.update();
                    let tap = app.world().resource::<Tap>();
                    if tap.starts + tap.retires == target {
                        break;
                    }
                    assert!(
                        Instant::now() < end,
                        "missing pair {target}, integrated={integrated}"
                    );
                    if integrated {
                        std::thread::sleep(Duration::from_millis(2));
                    }
                }
                if key == "space" {
                    app.update();
                    app.update();
                    let state = app.world().resource::<SoundState>();
                    assert_eq!(state.voices.len(), 1);
                    let voice = state.voices.values().next().unwrap();
                    let player = app
                        .world()
                        .get::<AudioPlayer<FxSource>>(voice.entity)
                        .unwrap();
                    let file = app
                        .world()
                        .resource::<Assets<FxSource>>()
                        .get(&player.0)
                        .unwrap();
                    assert!((file.decoder().next().unwrap() - 0.16).abs() < 1e-4);
                    assert!(app.world().get::<AudioSink>(voice.entity).is_none());
                    // Only the file trigger reacts to an unrendered player.
                    assert_eq!(state.bus_factor(SoundBus::Music) < 1.0, file_duck);
                    assert_eq!(state.mixer.music_volume, if file_duck { 1.0 } else { 0.5 });
                    assert_eq!(state.bus_factor(SoundBus::Sfx), 1.0);
                }
            }
            let tap = app.world().resource::<Tap>();
            assert_eq!((tap.starts, tap.retires), (2, 1));
        }
    }
}
