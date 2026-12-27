//! One desktop soundtrack. The decoder owns the clock for both stems.
use crate::engine::{Engine, PendingEffects};
use crate::sound::{SoundState, VoiceTag};
use bevy::audio::{
    AddAudioSource, AudioPlayer, AudioSink, AudioSinkPlayback, ChannelCount, Decodable,
    PlaybackSettings, SampleRate, Source, Volume,
};
use bevy::prelude::*;
use bevy::tasks::{IoTaskPool, Task};
use blockloom_core::score::{PreparedScore, Score};
use blockloom_core::sound::SoundBus;
use blockloom_core::vm::Effect;
use blockloom_protocol::RuntimeMessage;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

pub(crate) fn register(app: &mut App) {
    if app.is_plugin_added::<bevy::audio::AudioPlugin>() {
        app.add_audio_source::<ScoreSource>();
    } else {
        app.init_asset::<ScoreSource>();
    }
    app.add_systems(
        FixedUpdate,
        apply
            .in_set(crate::world::SimulationSet)
            .after(crate::sound::apply_sound_effects)
            .before(crate::simulation::SimStep::Animation),
    );
    app.add_systems(Update, drive.after(crate::sound::drive_soundscape));
}

#[derive(Default)]
pub(crate) struct ScoreState {
    prep: Preparation,
    live: Option<Live>,
    stopped: bool,
    request: Option<f32>,
}

#[derive(Default)]
enum Preparation {
    #[default]
    Idle,
    Loading(Task<Result<PreparedScore, String>>),
    Ready(Arc<PreparedScore>),
    Failed,
}

struct Live {
    entity: Entity,
    controls: Arc<Controls>,
}

impl Drop for Live {
    fn drop(&mut self) {
        self.controls.ended.store(true, Ordering::Relaxed);
    }
}

impl ScoreState {
    fn stop(&mut self, commands: &mut Commands) {
        if let Some(live) = self.live.take() {
            commands.entity(live.entity).try_despawn();
        }
        self.stopped = true;
    }

    fn fail(&mut self, message: String) {
        self.prep = Preparation::Failed;
        crate::bridge::send(&RuntimeMessage::Error {
            actor: String::new(),
            message,
        });
    }
}

fn apply(mut commands: Commands, mut sound: ResMut<SoundState>, effects: Res<PendingEffects>) {
    for effect in &effects.0 {
        match effect {
            Effect::SetScoreIntensity { intensity } => {
                sound.score.stopped = false;
                sound.score.request = Some(Score::level(*intensity));
            }
            Effect::StopSound { sound: path, .. } if path.is_empty() => {
                sound.score.stop(&mut commands)
            }
            Effect::Stopped => sound.score.stop(&mut commands),
            _ => {}
        }
    }
}

fn drive(
    mut commands: Commands,
    engine: NonSend<Engine>,
    mut sound: ResMut<SoundState>,
    mut sources: ResMut<Assets<ScoreSource>>,
    mut sinks: Query<&mut AudioSink>,
) {
    if !engine.running {
        if !matches!(sound.score.prep, Preparation::Idle) {
            sound.score.stop(&mut commands);
            sound.score = ScoreState::default();
        }
        return;
    }
    if sound.score.stopped || matches!(sound.score.prep, Preparation::Failed) {
        return;
    }
    let Some(spec) = &engine.project.world.soundscape.score else {
        if sound.score.request.is_some() {
            sound
                .score
                .fail("No score in this scene: choose two stems in Soundscape".into());
        }
        return;
    };
    let volume = Volume::Linear(
        (sound.mixer.output_gain(SoundBus::Music) * sound.bus_factor(SoundBus::Music)).max(0.0),
    );
    let state = &mut sound.score;
    let level = state.request.unwrap_or(spec.intensity);
    if let Some(live) = &state.live {
        live.controls.update(level, engine.paused);
        let late = live.controls.late.swap(0, Ordering::Relaxed);
        if late > 0 {
            tracing::debug!(late, "Deferred score transitions to the following beat");
        }
        if let Ok(mut sink) = sinks.get_mut(live.entity) {
            sink.set_volume(volume);
        }
        return;
    }
    if matches!(state.prep, Preparation::Idle) {
        let Some(dir) = engine.project_dir.clone() else {
            state.fail("No project folder for this score: save the project and play again".into());
            return;
        };
        let score = spec.clone();
        state.prep = Preparation::Loading(IoTaskPool::get().spawn(async move { score.load(&dir) }));
    }
    if let Preparation::Loading(task) = &mut state.prep {
        match bevy::tasks::futures::check_ready(task) {
            None => return,
            Some(Err(reason)) => return state.fail(reason),
            Some(Ok(stems)) => state.prep = Preparation::Ready(Arc::new(stems)),
        }
    }
    if let Preparation::Ready(stems) = &state.prep {
        let controls = Arc::new(Controls::default());
        controls.update(level, engine.paused);
        let source = sources.add(ScoreSource {
            stems: stems.clone(),
            controls: controls.clone(),
        });
        let entity = commands
            .spawn((
                VoiceTag(u64::MAX),
                AudioPlayer(source),
                PlaybackSettings {
                    volume,
                    ..PlaybackSettings::ONCE
                },
            ))
            .id();
        state.live = Some(Live { entity, controls });
    }
}

#[derive(Default)]
struct Controls {
    intensity: AtomicU32,
    paused: AtomicBool,
    ended: AtomicBool,
    late: AtomicU32,
}

impl Controls {
    fn update(&self, intensity: f32, paused: bool) {
        self.intensity
            .store(Score::level(intensity).to_bits(), Ordering::Relaxed);
        self.paused.store(paused, Ordering::Release);
    }
}

#[derive(Asset, TypePath)]
struct ScoreSource {
    stems: Arc<PreparedScore>,
    controls: Arc<Controls>,
}

impl Decodable for ScoreSource {
    type Decoder = Transport;

    fn decoder(&self) -> Transport {
        Transport {
            stems: self.stems.clone(),
            controls: self.controls.clone(),
            frame: 0,
            channel: 0,
            silent: false,
            requested: None,
            pending: None,
            following: None,
            from: 0.0,
            to: 0.0,
            gain: 0.0,
            elapsed: 0,
        }
    }
}

#[derive(Clone, Copy)]
struct Transition {
    delay: u32,
    level: f32,
}

struct Transport {
    stems: Arc<PreparedScore>,
    controls: Arc<Controls>,
    frame: u32,
    channel: u16,
    silent: bool,
    requested: Option<f32>,
    pending: Option<Transition>,
    following: Option<Transition>,
    from: f32,
    to: f32,
    gain: f32,
    elapsed: u32,
}

impl Transport {
    fn begin_frame(&mut self) {
        let was_paused = self.silent;
        self.silent = self.controls.paused.load(Ordering::Acquire);
        if self.silent {
            return;
        }
        let level = f32::from_bits(self.controls.intensity.load(Ordering::Relaxed));
        if self.requested.is_none() {
            // Changes during loading or before first output are the starting mix.
            self.requested = Some(level);
            self.gain = level;
            self.to = level;
            self.elapsed = self.stems.fade_frames;
        } else if self.requested != Some(level) {
            self.requested = Some(level);
            let (delay, late) = self.stems.schedule(self.frame);
            let change = Transition { delay, level };
            // Once a beat is committed, later writes compete for the next one.
            if !was_paused
                && let Some(p) = self.pending
                && p.delay < delay
            {
                self.following = (level != p.level).then_some(change);
            } else {
                self.pending = (level != self.to).then_some(change);
                self.following = None;
            }
            if late {
                self.controls.late.fetch_add(1, Ordering::Relaxed);
            }
        }
        if let Some(Transition { delay: 0, level }) = self.pending {
            self.from = self.gain;
            self.to = level;
            self.elapsed = 0;
            self.pending = self.following.take();
        }
        for change in [&mut self.pending, &mut self.following]
            .into_iter()
            .flatten()
        {
            change.delay -= 1;
        }
        if self.elapsed < self.stems.fade_frames {
            self.elapsed += 1;
            let t = self.elapsed as f32 / self.stems.fade_frames as f32;
            self.gain = self.from + (self.to - self.from) * t;
        } else {
            self.gain = self.to;
        }
    }
}

impl Iterator for Transport {
    type Item = f32;

    fn next(&mut self) -> Option<Self::Item> {
        if self.channel == 0 {
            if self.controls.ended.load(Ordering::Relaxed) {
                return None;
            }
            self.begin_frame();
        }
        let sample = if self.silent {
            0.0
        } else {
            let i = self.frame as usize * self.stems.channels as usize + self.channel as usize;
            self.stems.sample(i, self.gain)
        };
        self.channel += 1;
        if self.channel == self.stems.channels {
            self.channel = 0;
            if !self.silent {
                self.frame += 1;
                if self.frame == self.stems.frames {
                    self.frame = 0;
                }
            }
        }
        Some(sample)
    }
}

impl Source for Transport {
    fn current_span_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> ChannelCount {
        ChannelCount::new(self.stems.channels).unwrap()
    }
    fn sample_rate(&self) -> SampleRate {
        SampleRate::new(self.stems.sample_rate).unwrap()
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::InsertEngine;
    use blockloom_core::scene::Mode;

    const BEAT: u32 = 24_000;

    // Left marks each beat of the base. Right marks the layer and measures the envelope.
    fn fixture(fade_ms: u16) -> ScoreSource {
        let dir = std::env::temp_dir().join(format!(
            "blockloom-score-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(dir.join("assets")).unwrap();
        let spec = Score {
            base: "assets/base.wav".into(),
            layer: "assets/layer.wav".into(),
            fade_ms,
            ..Score::default()
        };
        for (base, path) in [(true, &spec.base), (false, &spec.layer)] {
            let mut file = hound::WavWriter::create(
                dir.join(path),
                hound::WavSpec {
                    channels: 2,
                    sample_rate: 48_000,
                    bits_per_sample: 16,
                    sample_format: hound::SampleFormat::Int,
                },
            )
            .unwrap();
            for frame in 0..16 * BEAT {
                let mark = frame.is_multiple_of(BEAT);
                file.write_sample(if base && mark { 16384i16 } else { 0 })
                    .unwrap();
                file.write_sample(if base {
                    0i16
                } else if mark {
                    16384
                } else {
                    8192
                })
                .unwrap();
            }
            file.finalize().unwrap();
        }
        let stems = Arc::new(spec.load(&dir).unwrap());
        std::fs::remove_dir_all(&dir).unwrap();
        ScoreSource {
            stems,
            controls: Arc::default(),
        }
    }

    #[test]
    fn five_minutes_match_a_premix_with_one_hundred_requests_through_stalls_and_wraps() {
        let source = fixture(40);
        let mut output = source.decoder();
        let mut n = 0;
        let mut gain = 0.0;
        let mut start = None;
        let mut goal = 0.0;
        let mut from = 0.0;
        for frame in 0u32..48_000 * 300 {
            // Every six beats, alternate on-time and late. One case leaves
            // the game thread idle for a full 40 ms over the transition.
            let beat = (1 + 6 * n) * BEAT;
            let lead = [240, 239, 960, 1][(n % 4) as usize];
            if frame == beat - lead {
                start = Some(if lead >= 240 { beat } else { beat + BEAT });
                from = gain;
                goal = 1.0 - goal;
                source.controls.update(goal, false);
                n += 1;
            }
            if let Some(first) = start
                && frame >= first
            {
                let fraction = ((frame - first + 1) as f32 / 1920.0).min(1.);
                gain = from * (1. - fraction) + goal * fraction;
            }
            let left = output.next().unwrap();
            let right = output.next().unwrap();
            let mark = frame.is_multiple_of(BEAT);
            assert_eq!(left, if mark { 0.25 } else { 0. }, "frame {frame}");
            let reference = gain * if mark { 0.25 } else { 0.125 };
            assert!((right - reference).abs() < 1e-6, "frame {frame}");
        }
        assert_eq!(n, 100);
        assert_eq!(source.controls.late.load(Ordering::Relaxed), 50);
    }

    #[test]
    fn paused_output_freezes_the_clock_and_takes_only_the_latest_request() {
        let source = fixture(0);
        let mut output = source.decoder();
        source.controls.update(0.75, true);
        assert!(output.by_ref().take(128).all(|x| x == 0.));
        assert_eq!(output.frame, 0);
        source.controls.update(1., false);
        assert_eq!(output.next(), Some(0.25));
        source.controls.update(0., true);
        assert_eq!(output.next(), Some(0.25));
        for level in [0.0, 1.0, 0.5] {
            source.controls.update(level, true);
            assert!(output.by_ref().take(128).all(|x| x == 0.));
            assert_eq!(output.frame, 1);
        }
        source.controls.update(0.5, false);
        for _ in 1..BEAT {
            assert_eq!(output.next(), Some(0.));
            assert_eq!(output.next(), Some(0.125));
        }
        assert_eq!(output.next(), Some(0.25));
        assert_eq!(output.next(), Some(0.125));
        let mut reset = source.decoder();
        assert_eq!(reset.next(), Some(0.25));
        assert_eq!(reset.next(), Some(0.125));
        source.controls.ended.store(true, Ordering::Relaxed);
        assert_eq!(reset.next(), None);
    }

    #[test]
    fn a_buffered_player_preserves_both_stems_through_a_late_game_frame() {
        let source = fixture(0);
        let (player, queue) = rodio::Player::new();
        let decoder = source.decoder();
        let (mixer, mut out) = rodio::mixer::mixer(decoder.channels(), decoder.sample_rate());
        player.append(decoder);
        mixer.add(queue);
        // Compare an independent layer switched by the next game update.
        let (control, mut dry) = rodio::Player::new();
        control.set_volume(0.);
        control.append(rodio::buffer::SamplesBuffer::new(
            ChannelCount::new(1).unwrap(),
            SampleRate::new(48_000).unwrap(),
            (0..BEAT * 2)
                .map(|i| if i.is_multiple_of(BEAT) { 0.25 } else { 0.125 })
                .collect::<Vec<_>>(),
        ));
        let mut first_dry = None;
        for frame in 0..BEAT + 1920 {
            if frame == BEAT - 960 {
                source.controls.update(1., false);
            }
            if frame == BEAT + 960 {
                control.set_volume(1.);
            }
            if dry.next().unwrap() > 0. {
                first_dry.get_or_insert(frame);
            }
            let left = out.next().unwrap();
            let right = out.next().unwrap();
            let mark = frame.is_multiple_of(BEAT);
            assert_eq!(left, if mark { 0.25 } else { 0. }, "frame {frame}");
            let level = if frame < BEAT {
                0.
            } else if mark {
                0.25
            } else {
                0.125
            };
            assert_eq!(right, level, "frame {frame}");
        }
        assert!(first_dry.is_some_and(|frame| frame >= BEAT + 960));
    }

    #[test]
    fn a_late_request_does_not_steal_a_committed_beat() {
        let source = fixture(0);
        let mut output = source.decoder();
        for frame in 0..=2 * BEAT {
            if frame == BEAT - 240 {
                source.controls.update(1., false);
            }
            if frame == BEAT - 239 {
                source.controls.update(0.5, false);
            }
            if frame == BEAT - 1 {
                source.controls.update(0.25, false);
            }
            output.next().unwrap();
            let right = output.next().unwrap();
            if frame == BEAT {
                assert_eq!(right, 0.25);
            }
            if frame == 2 * BEAT {
                assert_eq!(right, 0.0625);
            }
        }
        assert_eq!(source.controls.late.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn two_buttons_share_one_player_stop_restarts_only_on_an_explicit_request() {
        let mut app = App::new();
        bevy::tasks::IoTaskPool::get_or_init(bevy::tasks::TaskPool::new);
        app.add_plugins(bevy::asset::AssetPlugin::default());
        let (_tx, rx) = std::sync::mpsc::channel();
        let mut engine = Engine::new(rx, Mode::TwoD);
        engine.project.world.soundscape.score = Some(Score::default());
        engine.running = true;
        let mut sound = SoundState::default();
        sound.mixer.master_volume = 0.5;
        sound.mixer.music_volume = 0.25;
        sound.score.prep = Preparation::Ready(fixture(0).stems);
        app.insert_engine(engine);
        app.insert_resource(sound).init_resource::<PendingEffects>();
        register(&mut app);

        fn tick(app: &mut App, effects: Vec<Effect>) -> Vec<Entity> {
            app.world_mut().resource_mut::<PendingEffects>().0 = effects;
            app.world_mut().run_schedule(FixedUpdate);
            app.update();
            let world = app.world_mut();
            world
                .query_filtered::<Entity, With<AudioPlayer<ScoreSource>>>()
                .iter(world)
                .collect()
        }
        let request = |intensity| Effect::SetScoreIntensity { intensity };
        let players = tick(&mut app, vec![request(0.5), request(1.)]);
        assert_eq!(players.len(), 1);
        let old = players[0];
        let settings = app.world().get::<PlaybackSettings>(old).unwrap();
        assert_eq!(settings.volume, Volume::Linear(0.125));
        let handle = app.world().get::<AudioPlayer<ScoreSource>>(old).unwrap();
        let mut output = app
            .world()
            .resource::<Assets<ScoreSource>>()
            .get(&handle.0)
            .unwrap()
            .decoder();
        assert_eq!(output.next(), Some(0.25));
        assert_eq!(output.next(), Some(0.25));
        assert_eq!(tick(&mut app, vec![request(0.25)]), [old]);
        assert!(
            tick(
                &mut app,
                vec![Effect::StopSound {
                    actor: "x".into(),
                    sound: String::new()
                }]
            )
            .is_empty()
        );
        assert_eq!(output.next(), None);
        assert!(tick(&mut app, vec![]).is_empty());
        let restarted = tick(&mut app, vec![request(0.75)]);
        assert_eq!(restarted.len(), 1);
        assert_ne!(old, restarted[0]);
        assert!(tick(&mut app, vec![Effect::Stopped]).is_empty());
    }
}
