//! The runtime's sound: voices, buses and the listener.
//!
//! Blocks speak in [`Effect`]s; this module turns them into Bevy audio.
//! Every `play` spawns a voice entity carrying an [`AudioPlayer`], so rapid
//! replays overlap rather than cut each other off. A voice is either global
//! (music, UI) or positional: it follows an actor around, panned by where it
//! stands relative to the camera and quieter with distance. Bevy's spatial
//! audio is stereo panning only, so the falloff is computed here, per frame,
//! from the same distance model [`blockloom_core::sound`] describes.
//!
//! The mix has three buses - master, music and effects - seeded from the
//! saved [`SoundMixer`](blockloom_core::sound::SoundMixer) on every rebuild
//! and moved by `set bus volume` without touching the document, the same
//! split world gravity has. The effective gain of a voice is always
//! `master * bus * voice * distance`.

mod admission;
mod impulse;
#[cfg(test)]
mod mono;
#[cfg(all(test, not(any(target_arch = "wasm32", target_os = "android"))))]
mod paths;
#[cfg(test)]
mod phase;
#[cfg(test)]
mod phrase;
#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
pub(crate) mod physical;
#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
pub(crate) mod propagation;

use bevy::audio::{
    AudioPlayer, AudioSink, AudioSinkPlayback, AudioSource, PlaybackSettings, SpatialAudioSink,
    Volume,
};
use bevy::prelude::*;
use blockloom_core::sound::{
    MAX_VOICES, MAX_VOICES_PER_SOUND, SoundBus, SoundMixer, clamp_gain, clamp_pitch, distance_gain,
    gain_to_user,
};
use blockloom_core::soundscape::{
    Acoustics, DuckTrigger, PathEffect, ReverbSpec, SoundZoneSpec, Soundscape, WeatherSource,
    cutoff_for,
};
use std::sync::Arc;

use crate::sound_fx::{FxSource, RawIr, VoiceFx};
use blockloom_core::vm::Effect;
use blockloom_protocol::RuntimeMessage;
use std::collections::{HashMap, VecDeque};

use crate::bridge;
use crate::engine::{Dimension, Engine, PendingEffects};
use crate::world::WorldCamera;

/// Marks a spawned voice entity, so a rebuild can find every voice even
/// though none of them is an actor.
#[derive(Component)]
pub struct VoiceTag(pub u64);

/// One live voice: what to play, how loud, and where.
#[derive(Debug)]
struct Voice {
    #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
    binding: Option<physical::Binding>,
    /// Who asked, for the run log when its file won't load.
    owner: String,
    asset: String,
    bus: SoundBus,
    volume: f32,
    pitch: f32,
    /// The actor a positional voice follows, if any.
    at: Option<(String, Entity)>,
    position: Option<Vec3>,
    /// The soundscape weather loop driving this voice's volume, if any.
    weather: Option<usize>,
    entity: Entity,
    /// The file, until it has loaded and the voice can start playing.
    pending: Option<Handle<AudioSource>>,
    looped: bool,
    /// What the main thread asks of the voice's effects each frame.
    fx: Arc<VoiceFx>,
    /// What walls between the voice and the listener do to it.
    path: PathEffect,
    /// Where the probe last said `path` should be; the voice eases to it.
    path_goal: PathEffect,
    /// Where the sound seems to come from when it bends round an edge: a
    /// direction from the listener, and how far the voice has turned to it.
    bend_dir: Vec3,
    bend: f32,
    /// What the probe last said of the bend.
    bend_goal: Option<Vec3>,
}

impl Voice {
    fn has_input(&self) -> bool {
        #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
        if let Some(binding) = &self.binding {
            return !binding.finished();
        }
        true
    }
}

/// What a new voice is made of.
struct NewVoice {
    owner: String,
    asset: String,
    bus: SoundBus,
    volume: f32,
    pitch: f32,
    looped: bool,
    at: Option<(String, Entity)>,
    position: Option<Vec3>,
    weather: Option<usize>,
    /// Where a positional voice starts, if it is one.
    start: Option<Vec3>,
}

/// Everything about the run's audio that isn't an entity.
#[derive(Resource, Default)]
pub struct SoundState {
    #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
    profile: physical::Profile,
    pub(crate) score: crate::score::ScoreState,
    tails: crate::sound_fx::TailBudget,
    waiting: VecDeque<admission::Waiting>,
    clock: std::time::Duration,
    checked: HashMap<String, std::sync::Weak<[u8]>>,
    next: u64,
    /// Voice ids oldest-first, for stealing when a file is overplayed.
    order: VecDeque<u64>,
    voices: HashMap<u64, Voice>,
    /// Asset handles by project-relative path, so a file played twice loads
    /// once.
    cache: HashMap<String, Handle<AudioSource>>,
    /// The live gains, seeded from the saved mix on every rebuild.
    pub mixer: SoundMixer,
    /// The saved rules, reseeded on every rebuild.
    soundscape: Soundscape,
    /// One 0-1 duck level per rule, and the underwater muffle's.
    duck_levels: Vec<f32>,
    muffle_level: f32,
    /// Files that failed to load, so a weather loop isn't respawned at one.
    failed: std::collections::HashSet<String>,
    /// The listener's reverb and muffle after every zone, and the buses
    /// they reach.
    acoustics: [Acoustics; SoundBus::ALL.len()],
    ir_cache: impulse::Responses,
    /// The recorded room in force right now, if any.
    ir: [Option<Arc<RawIr>>; SoundBus::ALL.len()],
    /// `set reverb to`, for the rest of the run.
    reverb_override: Option<ReverbSpec>,
    /// Where the listener is, for the occlusion probe.
    listener: Option<Vec3>,
    warned_missing: bool,
}

impl SoundState {
    pub(crate) fn bounce(
        &mut self,
        commands: &mut Commands,
        assets: &AssetServer,
        dir: Option<&std::path::Path>,
        path: &str,
        position: Vec3,
    ) {
        self.request(
            commands,
            assets,
            dir,
            NewVoice {
                owner: "debris".into(),
                asset: path.into(),
                bus: SoundBus::Sfx,
                volume: 1.0,
                pitch: 1.0,
                looped: false,
                at: None,
                position: Some(position),
                weather: None,
                start: Some(position),
            },
        );
    }

    pub(crate) fn play_gait(
        &mut self,
        commands: &mut Commands,
        assets: &AssetServer,
        dir: Option<&std::path::Path>,
        actor: &str,
        path: &str,
        position: Vec3,
        entity: Entity,
    ) {
        self.request(
            commands,
            assets,
            dir,
            NewVoice {
                owner: actor.into(),
                asset: path.into(),
                bus: SoundBus::Sfx,
                volume: 1.0,
                pitch: 1.0,
                looped: false,
                at: Some((actor.into(), entity)),
                position: None,
                weather: None,
                start: Some(position),
            },
        );
    }

    /// Spawns the voice's entity and records it. The sound itself starts
    /// once its file has loaded, through its own effects.
    fn add_voice(&mut self, commands: &mut Commands, handle: Handle<AudioSource>, new: NewVoice) {
        let id = self.next;
        self.next += 1;
        let mut spawn = commands.spawn(VoiceTag(id));
        if let Some(start) = new.start {
            spawn.insert(Transform::from_translation(start));
        }
        let entity = spawn.id();
        self.order.push_back(id);
        self.voices.insert(
            id,
            Voice {
                #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
                binding: None,
                owner: new.owner,
                asset: new.asset,
                bus: new.bus,
                volume: new.volume,
                pitch: new.pitch,
                at: new.at,
                position: new.position,
                weather: new.weather,
                entity,
                pending: Some(handle),
                looped: new.looped,
                fx: Arc::new(VoiceFx::new(
                    self.soundscape.finish_room_echo.then_some(&self.tails),
                )),
                path: PathEffect {
                    gain: 1.0,
                    muffle: 0.0,
                },
                path_goal: PathEffect {
                    gain: 1.0,
                    muffle: 0.0,
                },
                bend_dir: Vec3::ZERO,
                bend: 0.0,
                bend_goal: None,
            },
        );
    }

    /// The cached handle for a project-relative sound, loading it once.
    fn handle_for(
        &mut self,
        assets: &AssetServer,
        dir: Option<&std::path::Path>,
        path: &str,
    ) -> Handle<AudioSource> {
        self.cache
            .entry(path.to_string())
            .or_insert_with(|| admission::load_sound(assets, dir, path))
            .clone()
    }

    /// Forgets every voice and reseeds the mix from the document. A rebuild
    /// starts from silence at the saved levels.
    pub fn reset(&mut self, mixer: SoundMixer, soundscape: Soundscape) {
        #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
        {
            self.profile = Default::default();
        }
        self.score = Default::default();
        self.tails = Default::default();
        self.waiting.clear();
        self.next = 0;
        self.order.clear();
        self.voices.clear();
        self.cache.clear();
        self.checked.clear();
        self.mixer = mixer;
        self.failed.clear();
        self.ir_cache.clear();
        self.ir = Default::default();
        self.reverb_override = None;
        self.acoustics = Default::default();
        self.listener = None;
        self.warned_missing = false;
        self.duck_levels = vec![0.0; soundscape.ducking.len()];
        self.muffle_level = 0.0;
        self.soundscape = soundscape;
    }

    /// The soundscape's say over one bus right now: every duck aimed at it
    /// and the underwater muffle, multiplied.
    pub(crate) fn bus_factor(&self, bus: SoundBus) -> f32 {
        let ducks: f32 = self
            .soundscape
            .ducking
            .iter()
            .zip(&self.duck_levels)
            .filter(|(rule, _)| rule.target == SoundBus::Master || rule.target == bus)
            .map(|(rule, level)| rule.factor(*level))
            .product();
        ducks * self.soundscape.underwater.factor(bus, self.muffle_level)
    }

    /// Every asset path with a live voice, for the `is playing` reporter.
    pub fn playing(&self) -> std::collections::HashSet<String> {
        self.voices
            .values()
            .filter(|voice| voice.has_input())
            .map(|voice| voice.asset.clone())
            .chain(self.waiting.iter().map(|w| w.voice.asset.clone()))
            .collect()
    }

    /// The live gains in 0-100 block scale, for the `bus volume` reporter.
    pub fn bus_volumes(&self) -> HashMap<SoundBus, f32> {
        SoundBus::ALL
            .iter()
            .map(|bus| (*bus, gain_to_user(self.mixer.gain(*bus)) as f32))
            .collect()
    }

    /// Buses, ducking and the underwater mix are shared across voices.
    fn bus_gain(&self, bus: SoundBus) -> f32 {
        self.mixer.output_gain(bus) * self.bus_factor(bus)
    }

    fn drop_voice(&mut self, commands: &mut Commands, id: u64) {
        if let Some(voice) = self.voices.remove(&id)
            && let Ok(mut entity) = commands.get_entity(voice.entity)
        {
            entity.despawn();
        }
        self.order.retain(|candidate| *candidate != id);
    }

    fn stop(&mut self, commands: &mut Commands, path: &str, emitter: Option<(&str, Entity)>) {
        let matches = |asset: &str, at: &Option<(String, Entity)>| {
            (path.is_empty() || path == asset)
                && emitter.is_none_or(|(name, id)| {
                    at.as_ref()
                        .is_some_and(|(actor, entity)| actor == name && *entity == id)
                })
        };
        self.waiting
            .retain(|w| !matches(&w.voice.asset, &w.voice.at));
        let ids: Vec<_> = self
            .voices
            .iter()
            .filter_map(|(&id, v)| (v.weather.is_none() && matches(&v.asset, &v.at)).then_some(id))
            .collect();
        for id in ids {
            self.drop_voice(commands, id);
        }
    }
}

/// Turns this tick's sound effects into voices. Runs in the fixed-step chain
/// rather than in `apply_common` because sounds ignore the pause freeze: a
/// pause menu's click still clicks, and the soundtrack plays on.
pub fn apply_sound_effects(
    mut commands: Commands,
    effects: Res<PendingEffects>,
    hearing: Option<Res<crate::hearing::Hearing>>,
    engine: NonSend<Engine>,
    mut sound: ResMut<SoundState>,
    assets: Res<AssetServer>,
    transforms: Query<&Transform, Without<VoiceTag>>,
    cameras: Query<&Transform, With<WorldCamera>>,
    loaded: Res<Assets<AudioSource>>,
    fx_assets: Option<Res<Assets<FxSource>>>,
    sinks: Query<&AudioSink>,
    spatial_sinks: Query<&SpatialAudioSink>,
    time: Option<Res<Time<Real>>>,
) {
    if let Some(time) = time {
        sound.clock = time.elapsed();
    }
    let mut checked_older = false;
    for (index, effect) in effects.0.iter().enumerate() {
        if hearing.as_ref().is_some_and(|ear| ear.rejected(index)) {
            continue;
        }
        match effect {
            Effect::PlaySound {
                actor,
                sound: path,
                volume,
                pitch,
                loop_,
                bus,
                at,
            } => {
                let follows = at.as_ref().and_then(|target| {
                    engine
                        .entities
                        .get(target)
                        .map(|&entity| (target.clone(), entity))
                });
                // Older projects deliberately play globally after same-tick deletion.
                if sound.soundscape.strict_emitters && at.is_some() && follows.is_none() {
                    if !std::mem::replace(&mut sound.warned_missing, true) {
                        bridge::send(&RuntimeMessage::Error {
                            actor: actor.clone(),
                            message: "Sound source is gone: keep the actor alive or use play sound"
                                .into(),
                        });
                    }
                    continue;
                }
                let position = follows
                    .as_ref()
                    .and_then(|(_, entity)| transforms.get(*entity).ok())
                    .map(|t| t.translation);
                let new = NewVoice {
                    owner: actor.clone(),
                    asset: path.clone(),
                    bus: *bus,
                    volume: clamp_gain(*volume),
                    pitch: clamp_pitch(*pitch),
                    looped: *loop_,
                    start: follows.as_ref().map(|_| position.unwrap_or_default()),
                    at: follows,
                    position: None,
                    weather: None,
                };
                let pressure = sound.full(path) || !sound.waiting.is_empty();
                // Give earlier eligible requests their turn before accepting a fresh cue.
                if pressure && !checked_older {
                    sound.retire_invalid(&mut commands, &engine, &assets, &loaded, |entity| {
                        sinks.get(entity).is_ok_and(AudioSinkPlayback::empty)
                            || spatial_sinks
                                .get(entity)
                                .is_ok_and(AudioSinkPlayback::empty)
                    });
                    sound.promote(
                        &mut commands,
                        &assets,
                        &loaded,
                        &engine,
                        &transforms,
                        cameras.iter().next().map(|t| t.translation),
                        fx_assets.is_some(),
                    );
                    checked_older = true;
                }
                if pressure
                    && fx_assets.is_some()
                    && let Some(handle) = sound.resident(path).cloned()
                    && let Some(file) = loaded.get(&handle)
                    && (new.at.is_none() || (position.is_some() && !cameras.is_empty()))
                {
                    let sound = &mut *sound;
                    if !SoundState::load_failed(
                        &mut sound.cache,
                        &mut sound.checked,
                        &assets,
                        &handle,
                        path,
                        actor,
                    ) && SoundState::check_source(&mut sound.checked, file, path, actor)
                    {
                        sound.admit(&mut commands, handle, new);
                    }
                } else {
                    sound.request(&mut commands, &assets, engine.project_dir.as_deref(), new);
                    if !pressure {
                        checked_older = false;
                    }
                }
            }
            Effect::StopSound { sound: wanted, .. } => sound.stop(&mut commands, wanted, None),
            Effect::StopEmitterSound { actor, sound: path } => {
                if let Some(&entity) = engine.entities.get(actor) {
                    sound.stop(&mut commands, path, Some((actor, entity)));
                }
            }
            Effect::RetuneEmitterSound {
                actor,
                sound: path,
                volume,
                pitch,
            } => {
                let Some(&entity) = engine.entities.get(actor) else {
                    continue;
                };
                let matches = |asset: &str, at: &Option<(String, Entity)>| {
                    (path.is_empty() || path == asset)
                        && at
                            .as_ref()
                            .is_some_and(|(id, e)| id == actor && *e == entity)
                };
                for voice in sound.voices.values_mut() {
                    if matches(&voice.asset, &voice.at) {
                        voice.volume = clamp_gain(*volume);
                        voice.pitch = clamp_pitch(*pitch);
                    }
                }
                for w in &mut sound.waiting {
                    if matches(&w.voice.asset, &w.voice.at) {
                        w.voice.volume = clamp_gain(*volume);
                        w.voice.pitch = clamp_pitch(*pitch);
                    }
                }
            }
            Effect::SetSoundVolume {
                sound: wanted,
                volume,
                ..
            } => {
                for voice in sound.voices.values_mut() {
                    if voice.asset == *wanted {
                        voice.volume = clamp_gain(*volume);
                    }
                }
                for w in &mut sound.waiting {
                    if w.voice.asset == *wanted {
                        w.voice.volume = clamp_gain(*volume);
                    }
                }
            }
            Effect::SetSoundPitch {
                sound: wanted,
                pitch,
                ..
            } => {
                for voice in sound.voices.values_mut() {
                    if voice.asset == *wanted {
                        voice.pitch = clamp_pitch(*pitch);
                    }
                }
                for w in &mut sound.waiting {
                    if w.voice.asset == *wanted {
                        w.voice.pitch = clamp_pitch(*pitch);
                    }
                }
            }
            Effect::SetBusVolume { bus, volume } => {
                sound.mixer.set_gain(*bus, *volume);
            }
            Effect::SetReverb { preset } => match ReverbSpec::preset(preset) {
                Some(spec) => sound.reverb_override = Some(spec),
                None => bridge::send(&RuntimeMessage::Error {
                    actor: String::new(),
                    message: format!("there's no reverb preset called \"{preset}\""),
                }),
            },
            Effect::SetUnderwaterMuffle { bus, enabled } => {
                let buses = &mut sound.soundscape.underwater.buses;
                buses.retain(|b| b != bus);
                if *enabled {
                    buses.push(*bus);
                }
            }
            Effect::Stopped => {
                sound.waiting.clear();
                let ids: Vec<u64> = sound.voices.keys().copied().collect();
                for id in ids {
                    sound.drop_voice(&mut commands, id);
                }
            }
            _ => {}
        }
    }
}

/// Steps the soundscape: duck and muffle levels, the listener's zones, and
/// the weather loops' voices and volumes. Runs on the real clock so a pause
/// still ducks.
pub fn drive_soundscape(
    mut commands: Commands,
    engine: NonSend<Engine>,
    mut sound: ResMut<SoundState>,
    assets: Res<AssetServer>,
    time: Res<Time<Real>>,
    loaded: Res<Assets<AudioSource>>,
    fx_assets: Option<Res<Assets<FxSource>>>,
    dimension: Res<Dimension>,
    atmosphere: Option<Res<crate::atmosphere::Atmosphere>>,
    water: Option<Res<crate::water::WaterSample>>,
    cameras: Query<&Transform, With<WorldCamera>>,
    placed: Query<(&crate::engine::ActorId, &Transform), Without<WorldCamera>>,
) {
    let dt = time.delta_secs();
    let sound = &mut *sound;
    let eye = cameras.iter().next().map(|t| t.translation);
    sound.listener = eye;

    // Zones: the project's ambience with each zone laid over it by how far
    // the listener is inside.
    let base = Acoustics {
        reverb: sound.reverb_override.unwrap_or(sound.soundscape.reverb),
        muffle: 0.0,
        // A `set reverb to` preset is parametric and replaces the recording.
        impulse: if sound.reverb_override.is_some() {
            String::new()
        } else {
            sound.soundscape.reverb_impulse.clone()
        },
    };
    let mut zones = Vec::new();
    let default_zone = SoundZoneSpec::default();
    if let Some(eye) = eye {
        let flat = !dimension.0.is_3d();
        for (id, transform) in &placed {
            if !engine.has_component(&id.0, "SoundZone") {
                continue;
            }
            let zone = engine
                .actor(&id.0)
                .and_then(|actor| actor.components.sound_zone())
                .unwrap_or(&default_zone);
            if !zone.enabled {
                continue;
            }
            let pose = blockloom_core::volume::VolumePose {
                position: transform.translation.to_array(),
                rotation: transform.rotation.to_array(),
                scale: transform.scale.to_array(),
            };
            let weight = zone.coverage(&pose, eye.to_array(), flat);
            if weight > 0.0 {
                zones.push((weight, &id.0, zone));
            }
        }
    }
    zones.sort_unstable_by(|a, b| {
        a.2.priority
            .total_cmp(&b.2.priority)
            .then_with(|| a.1.cmp(b.1))
    });
    for (i, &bus) in SoundBus::ALL.iter().enumerate() {
        let mut room = if sound
            .soundscape
            .reverb_affects(bus, sound.reverb_override.is_some())
        {
            base.clone()
        } else {
            Acoustics::default()
        };
        for &(weight, _, zone) in &zones {
            room.apply_zone(bus, weight, zone);
        }
        sound.acoustics[i] = room;
    }
    sound.ir = sound
        .ir_cache
        .select(engine.project_dir.as_deref(), &sound.acoustics);

    if sound.soundscape.is_empty() {
        return;
    }
    for (i, rule) in sound.soundscape.ducking.iter().enumerate() {
        let active = match &rule.trigger {
            DuckTrigger::Paused => engine.running && engine.paused,
            DuckTrigger::Sound(path) => sound.voices.values().any(|voice| {
                voice.weather.is_none()
                    && voice.pending.is_none()
                    && voice.asset == *path
                    && voice.has_input()
            }),
        };
        if let Some(level) = sound.duck_levels.get_mut(i) {
            *level = rule.step(*level, active, dt);
        }
    }
    let under = match (&water, eye) {
        (Some(water), Some(eye)) => water.0.underwater(eye.to_array()),
        _ => false,
    };
    sound.muffle_level = sound
        .soundscape
        .underwater
        .step(sound.muffle_level, under, dt);

    if !engine.running {
        return;
    }

    // Compute every incumbent's current gain before deciding which row is silent.
    let gains: Vec<_> = sound
        .soundscape
        .weather
        .iter()
        .map(|spec| {
            let value = atmosphere.as_ref().map_or(0.0, |a| match spec.source {
                WeatherSource::Wind => a.0.wind_speed,
                WeatherSource::Rain => a.0.rain,
                WeatherSource::Snow => a.0.snow,
                WeatherSource::Storm => a.0.storm,
            });
            spec.gain(value)
        })
        .collect();
    for voice in sound.voices.values_mut() {
        if let Some(i) = voice.weather {
            voice.volume = gains[i];
        }
    }
    for (i, gain) in gains.into_iter().enumerate() {
        let spec = &sound.soundscape.weather[i];
        if spec.sound.is_empty()
            || sound.failed.contains(&spec.sound)
            || sound.voices.values().any(|v| v.weather == Some(i))
        {
            continue;
        }
        let blocked = sound.voices.len() >= MAX_VOICES - 1
            || sound
                .voices
                .values()
                .filter(|v| v.asset == spec.sound)
                .count()
                >= MAX_VOICES_PER_SOUND - 1;
        let victim = if blocked {
            if !sound.soundscape.prioritize_audible_weather || gain <= 0.0 || fx_assets.is_none() {
                continue;
            }
            let Some(id) = sound.weather_victim(&spec.sound) else {
                continue;
            };
            Some(id)
        } else {
            None
        };
        let spec = spec.clone();
        let handle = sound.handle_for(&assets, engine.project_dir.as_deref(), &spec.sound);
        if let Some(id) = victim {
            if SoundState::load_failed(
                &mut sound.cache,
                &mut sound.checked,
                &assets,
                &handle,
                &spec.sound,
                "soundscape",
            ) {
                sound.failed.insert(spec.sound.clone());
                continue;
            }
            let Some(file) = loaded.get(&handle) else {
                continue;
            };
            if !SoundState::check_source(&mut sound.checked, file, &spec.sound, "soundscape") {
                sound.failed.insert(spec.sound.clone());
                continue;
            }
            sound.drop_voice(&mut commands, id);
        }
        sound.add_voice(
            &mut commands,
            handle,
            NewVoice {
                owner: "soundscape".into(),
                asset: spec.sound.clone(),
                bus: spec.bus,
                volume: gain,
                pitch: 1.0,
                looped: true,
                at: None,
                position: None,
                weather: Some(i),
                start: None,
            },
        );
    }
}

/// What walls do to each positional voice on its way to the listener: asks
/// the shared audibility query (`blockloom_core::audibility`) a few times a
/// second, so a voice behind a corner is quieter, duller and heard from the
/// opening it comes through.
pub fn probe_occlusion(
    engine: NonSend<Engine>,
    mut sound: ResMut<SoundState>,
    dimension: Res<Dimension>,
    queries: crate::queries::QueryAccess,
    transforms: Query<&Transform, Without<VoiceTag>>,
    mut frame: Local<u32>,
) {
    let occlusion = sound.soundscape.occlusion;
    if !occlusion.enabled || !engine.running {
        return;
    }
    // About ten probes a second at 60 fps; voices move slowly next to that.
    *frame = frame.wrapping_add(1);
    if !frame.is_multiple_of(6) {
        return;
    }
    let Some(ear) = sound.listener else {
        return;
    };
    let is_3d = dimension.0.is_3d();
    let sound = &mut *sound;
    queries.scope(0, || {
        let mut paths = ProbePaths::default();
        let (mut sources, mut solves, mut rays) = (0u32, 0u32, 0u32);
        for voice in sound.voices.values_mut() {
            let source = voice.position.or_else(|| {
                voice
                    .at
                    .as_ref()
                    .and_then(|(target, id)| {
                        engine.entities.get(target).filter(|entity| *entity == id)
                    })
                    .and_then(|entity| transforms.get(*entity).ok())
                    .map(|transform| transform.translation)
            });
            let Some(source) = source else {
                voice.path_goal = PathEffect {
                    gain: 1.0,
                    muffle: 0.0,
                };
                voice.bend_goal = None;
                continue;
            };
            sources += 1;
            (voice.path_goal, voice.bend_goal) = paths.resolve(source, is_3d, || {
                let (goal, casts) = heard(&occlusion, source, ear, is_3d);
                solves += 1;
                rays += casts;
                goal
            });
        }
        if sources > 0 {
            tracing::debug!(target: "blockloom::occlusion", sources, solves, rays);
        }
    });
}

type Goal = (PathEffect, Option<Vec3>);

/// A single probe has one ear, scene, dimension and occlusion rule.
/// Only the projected endpoints are shared. Each voice still eases independently.
#[derive(Default)]
struct ProbePaths {
    first: Option<([u32; 3], Goal)>,
    rest: bevy::platform::collections::HashMap<[u32; 3], Goal>,
}

impl ProbePaths {
    fn resolve(&mut self, source: Vec3, is_3d: bool, solve: impl FnOnce() -> Goal) -> Goal {
        let point = if is_3d { source } else { source.with_z(0.0) };
        if !point.is_finite() {
            return solve();
        }
        let key = point.to_array().map(f32::to_bits);
        match self.first {
            Some((p, goal)) if p == key => goal,
            Some(_) => *self.rest.entry(key).or_insert_with(solve),
            None => {
                let goal = solve();
                self.first = Some((key, goal));
                goal
            }
        }
    }
}

/// The path's effect on top of straight-line falloff, and the direction a
/// bent route arrives from. A 2D camera's height is not part of the plane.
fn heard(
    occlusion: &blockloom_core::soundscape::Occlusion,
    source: Vec3,
    ear: Vec3,
    is_3d: bool,
) -> (Goal, u32) {
    use blockloom_core::audibility::{Route, hear_in_world};
    let (source, ear) = if is_3d {
        (source, ear)
    } else {
        (source.with_z(0.0), ear.with_z(0.0))
    };
    let heard = hear_in_world(source.to_array(), ear.to_array(), is_3d, occlusion);
    let effect = PathEffect {
        gain: heard.path_factor(source.distance(ear), is_3d),
        muffle: heard.muffle,
    };
    let bend = (heard.route == Route::Bent).then(|| Vec3::from_array(heard.direction));
    ((effect, bend), heard.rays)
}

fn span(source: Vec3, ear: Vec3, is_3d: bool) -> f32 {
    if is_3d {
        source.distance(ear)
    } else {
        source.truncate().distance(ear.truncate())
    }
}

/// Where a voice is placed for panning: its emitter, turned by `bend` toward
/// `bend_dir` at the same distance from the ear.
fn apparent(emitter: Vec3, ear: Vec3, bend_dir: Vec3, bend: f32, is_3d: bool) -> Vec3 {
    if bend <= 0.0 || bend_dir == Vec3::ZERO {
        return emitter;
    }
    let span = if is_3d {
        emitter - ear
    } else {
        (emitter - ear).with_z(0.0)
    };
    let mut turned = ear + bend_dir * span.length();
    if !is_3d {
        turned.z = emitter.z;
    }
    emitter.lerp(turned, bend.clamp(0.0, 1.0))
}

/// Follows positional targets, applies per-frame gains, and reaps finished
/// and failed voices before replacements enter the mixer.
pub fn maintain_voices(
    #[cfg(not(any(target_arch = "wasm32", target_os = "android")))] mut env: physical::Environment,
    mut commands: Commands,
    engine: NonSend<Engine>,
    mut sound: ResMut<SoundState>,
    assets: Res<AssetServer>,
    dimension: Res<Dimension>,
    // Voices excluded: they are moved through `voice_transforms` below, and
    // two queries may not share `Transform` with one of them mutable.
    transforms: Query<&Transform, Without<VoiceTag>>,
    // The listener, which is never a voice for the same reason.
    cameras: Query<(Entity, &Transform), (With<WorldCamera>, Without<VoiceTag>)>,
    mut sinks: Query<&mut AudioSink>,
    mut spatial_sinks: Query<&mut SpatialAudioSink>,
    mut voice_transforms: Query<(&mut Transform, &VoiceTag)>,
    loaded: Res<Assets<AudioSource>>,
    mut fx_assets: Option<ResMut<Assets<FxSource>>>,
    time: Option<Res<Time<Real>>>,
) {
    // Probes are sampled; the voices glide between their answers so a wall
    // appearing or a corner turning never clicks.
    sound.clock = time.as_ref().map_or_else(
        || sound.clock + std::time::Duration::from_millis(16),
        |t| t.elapsed(),
    );
    let dt = time.map_or(0.016, |t| t.delta_secs());
    let ease = 1.0 - (-dt * 10.0).exp();
    for voice in sound.voices.values_mut() {
        voice.path.gain += (voice.path_goal.gain - voice.path.gain) * ease;
        voice.path.muffle += (voice.path_goal.muffle - voice.path.muffle) * ease;
        match voice.bend_goal {
            Some(goal) => {
                voice.bend_dir = if voice.bend <= 0.0 {
                    goal
                } else {
                    voice.bend_dir.lerp(goal, ease).normalize_or(goal)
                };
                voice.bend += (1.0 - voice.bend) * ease;
            }
            None => voice.bend -= voice.bend * ease,
        }
    }
    let is_3d = dimension.0.is_3d();
    let listener = cameras
        .iter()
        .next()
        .map(|(_, transform)| transform.translation);
    sound.retire_invalid(&mut commands, &engine, &assets, &loaded, |entity| {
        sinks.get(entity).is_ok_and(AudioSinkPlayback::empty)
            || spatial_sinks
                .get(entity)
                .is_ok_and(AudioSinkPlayback::empty)
    });
    sound.promote(
        &mut commands,
        &assets,
        &loaded,
        &engine,
        &transforms,
        listener,
        fx_assets.is_some(),
    );
    let sound = &mut *sound;
    #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
    sound.profile.refresh(&engine, &env, &transforms);
    let bus_gains =
        [SoundBus::Master, SoundBus::Music, SoundBus::Sfx].map(|bus| sound.bus_gain(bus));
    for (id, voice) in &mut sound.voices {
        let bus = match voice.bus {
            SoundBus::Master => 0,
            SoundBus::Music => 1,
            SoundBus::Sfx => 2,
        };
        // Effects: what the listener's zones, the water and the walls in
        // the way ask of this voice's bus.
        {
            let sunk = 1.0
                - sound
                    .soundscape
                    .underwater
                    .factor(voice.bus, sound.muffle_level);
            let room = &sound.acoustics[bus];
            let total = 1.0 - (1.0 - sunk) * (1.0 - room.muffle) * (1.0 - voice.path.muffle);
            voice.fx.set_pitch(voice.pitch);
            voice.fx.set_cutoff(cutoff_for(total));
            voice.fx.set_impulse(sound.ir[bus].as_ref());
            let reverb = room.reverb;
            voice.fx.set_reverb(
                reverb.mix,
                reverb.size,
                reverb.decay,
                reverb.damping,
                reverb.excursion,
            );
        }
        let mut gain = bus_gains[bus] * voice.volume * voice.path.gain;
        if let Some(position) = voice.position {
            let Some(ear) = listener else { continue };
            gain *= distance_gain(span(position, ear, is_3d), is_3d);
            if let Ok((mut transform, _)) = voice_transforms.get_mut(voice.entity) {
                transform.translation = apparent(position, ear, voice.bend_dir, voice.bend, is_3d);
            }
        }
        if let Some((target, _)) = &voice.at {
            let (emitter, ear) = match (
                engine
                    .entities
                    .get(target)
                    .and_then(|entity| transforms.get(*entity).ok()),
                listener,
            ) {
                (Some(emitter), Some(ear)) => (emitter.translation, ear),
                _ => {
                    #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
                    if let Some(binding) = &mut voice.binding {
                        binding.silence();
                    }
                    continue;
                }
            };
            gain *= distance_gain(span(emitter, ear, is_3d), is_3d);
            if let Ok((mut transform, tag)) = voice_transforms.get_mut(voice.entity) {
                debug_assert_eq!(tag.0, *id);
                transform.translation = apparent(emitter, ear, voice.bend_dir, voice.bend, is_3d);
            }
            #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
            if sound.profile.enabled()
                && let Some(cues) = env.cues.as_mut()
            {
                if let Ok((listener_id, camera)) = cameras.single()
                    && let Ok((id, ears)) = env.listeners.single()
                    && id == listener_id
                    && camera.scale == Vec3::ONE
                    && ears.left_ear_offset == Vec3::NEG_X * 2.
                    && ears.right_ear_offset == Vec3::X * 2.
                    && camera.translation.is_finite()
                    && camera.rotation.is_normalized()
                    && emitter.is_finite()
                    && engine.running
                    && !engine.rebuild
                {
                    let file = voice.pending.as_ref().and_then(|handle| loaded.get(handle));
                    let sunk = 1.
                        - sound
                            .soundscape
                            .underwater
                            .factor(voice.bus, sound.muffle_level);
                    if let Some(cue) = sound.profile.update(
                        voice,
                        emitter,
                        listener_id,
                        camera,
                        &sound.acoustics[bus],
                        sunk,
                        file,
                    ) {
                        commands.entity(voice.entity).insert((
                            AudioPlayer(cues.add(cue)),
                            PlaybackSettings {
                                volume: Volume::Linear((bus_gains[bus] * voice.volume).max(0.)),
                                ..PlaybackSettings::ONCE
                            },
                        ));
                        voice.pending = None;
                    }
                } else if let Some(binding) = &mut voice.binding {
                    binding.silence();
                }
                if voice.binding.is_some() {
                    gain = bus_gains[bus] * voice.volume;
                }
            }
        }
        // Only a loaded voice with a complete spatial binding reaches the mixer.
        if let Some(handle) = &voice.pending
            && let Some(file) = loaded.get(handle)
            && let Some(fx_assets) = fx_assets.as_mut()
        {
            let source = fx_assets.add(FxSource {
                source: file.clone(),
                fx: voice.fx.clone(),
                looped: voice.looped,
            });
            commands.entity(voice.entity).insert((
                AudioPlayer(source),
                PlaybackSettings {
                    volume: Volume::Linear(gain.max(0.0)),
                    speed: voice.pitch,
                    spatial: voice.at.is_some() || voice.position.is_some(),
                    ..PlaybackSettings::ONCE
                },
            ));
            voice.pending = None;
        }
        if let Ok(mut sink) = sinks.get_mut(voice.entity) {
            sink.set_volume(Volume::Linear(gain.max(0.0)));
            sink.set_speed(voice.pitch);
        } else if let Ok(mut sink) = spatial_sinks.get_mut(voice.entity) {
            sink.set_volume(Volume::Linear(gain.max(0.0)));
            sink.set_speed(voice.pitch);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::InsertEngine;
    use blockloom_core::scene::Mode;

    mod pressure;
    #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
    mod targets;

    fn app() -> App {
        // Asset loads run on the IO pool, which the test harness sets up the
        // way the plugins would in a running game.
        bevy::tasks::IoTaskPool::get_or_init(bevy::tasks::TaskPool::new);
        let (_sender, incoming) = std::sync::mpsc::channel();
        let engine = Engine::new(incoming, Mode::TwoD);
        let mut app = App::new();
        app.add_plugins(bevy::asset::AssetPlugin::default());
        app.init_asset::<AudioSource>();
        app.insert_resource(Time::<()>::default());
        app.insert_resource(Dimension(Mode::TwoD));
        app.init_resource::<PendingEffects>();
        app.init_resource::<SoundState>();
        app.insert_engine(engine);
        app
    }

    fn play(actor: &str) -> Effect {
        Effect::PlaySound {
            actor: actor.to_string(),
            sound: "assets/sounds/kick.wav".to_string(),
            volume: 0.8,
            pitch: 1.0,
            loop_: false,
            bus: SoundBus::Sfx,
            at: None,
        }
    }

    #[test]
    fn the_sound_systems_run_with_nothing_to_do() {
        // Headless schedule check: conflicting queries panic when the system
        // runs, not when it is added.
        let mut app = app();
        app.add_systems(Update, (apply_sound_effects, maintain_voices).chain());
        app.update();
        app.update();
    }

    #[test]
    fn a_play_spawns_a_voice_and_a_stop_clears_it() {
        let mut app = app();
        app.add_systems(Update, apply_sound_effects);

        app.world_mut()
            .resource_mut::<PendingEffects>()
            .0
            .push(play("a1"));
        app.update();
        let sound = app.world().resource::<SoundState>();
        assert_eq!(sound.voices.len(), 1);
        assert_eq!(sound.playing().len(), 1);
        let entity = sound.voices.values().next().expect("one voice").entity;
        assert!(app.world().get::<VoiceTag>(entity).is_some());

        app.world_mut()
            .resource_mut::<PendingEffects>()
            .0
            .push(Effect::StopSound {
                actor: "a1".to_string(),
                sound: String::new(),
            });
        app.update();
        assert!(app.world().resource::<SoundState>().voices.is_empty());
    }

    #[test]
    fn a_bus_move_rescales_the_reported_gains() {
        let mut app = app();
        app.add_systems(Update, apply_sound_effects);

        app.world_mut()
            .resource_mut::<PendingEffects>()
            .0
            .push(Effect::SetBusVolume {
                bus: SoundBus::Music,
                volume: 0.5,
            });
        app.update();
        let sound = app.world().resource::<SoundState>();
        assert_eq!(sound.bus_volumes().get(&SoundBus::Music), Some(&50.0));
        assert_eq!(sound.bus_volumes().get(&SoundBus::Master), Some(&100.0));
    }

    fn scape() -> Soundscape {
        use blockloom_core::soundscape::{DuckRule, WeatherLoop};
        Soundscape {
            weather: vec![WeatherLoop {
                sound: "assets/sounds/rain.ogg".into(),
                source: WeatherSource::Rain,
                from: 0.0,
                to: 1.0,
                max_gain: 1.0,
                bus: SoundBus::Sfx,
            }],
            ducking: vec![DuckRule {
                trigger: DuckTrigger::Paused,
                target: SoundBus::Music,
                amount: 0.5,
                attack: 0.0,
                release: 0.0,
            }],
            underwater: Default::default(),
            ..Soundscape::default()
        }
    }

    #[test]
    fn a_weather_loop_starts_with_the_run_and_survives_stop_sound() {
        let mut app = app();
        app.init_resource::<Time<Real>>();
        app.world_mut()
            .resource_mut::<SoundState>()
            .reset(SoundMixer::default(), scape());
        app.world_mut().non_send_mut::<Engine>().running = true;
        app.add_systems(Update, (drive_soundscape, apply_sound_effects).chain());
        app.update();
        assert_eq!(app.world().resource::<SoundState>().voices.len(), 1);

        app.world_mut()
            .resource_mut::<PendingEffects>()
            .0
            .push(Effect::StopSound {
                actor: "a".into(),
                sound: String::new(),
            });
        app.update();
        assert_eq!(app.world().resource::<SoundState>().voices.len(), 1);
    }

    #[test]
    fn weather_leaves_room_for_gameplay_voices_and_skips_unfinished_rows() {
        let mut app = app();
        let mut scape = scape();
        let weather = &mut scape.weather[0];
        weather.sound = "assets/sounds/kick.wav".into();
        let mut blank = weather.clone();
        blank.sound.clear();
        scape.weather = vec![weather.clone(); MAX_VOICES_PER_SOUND + 1];
        scape.weather.insert(0, blank);
        app.init_resource::<Time<Real>>();
        app.world_mut()
            .resource_mut::<SoundState>()
            .reset(SoundMixer::default(), scape);
        app.world_mut().non_send_mut::<Engine>().running = true;
        app.init_asset::<FxSource>();
        pressure::warm(&mut app, "assets/sounds/kick.wav");
        app.add_systems(
            Update,
            (drive_soundscape, apply_sound_effects, maintain_voices).chain(),
        );

        app.update();
        assert_eq!(
            app.world().resource::<SoundState>().voices.len(),
            MAX_VOICES_PER_SOUND - 1
        );
        app.world_mut()
            .resource_mut::<PendingEffects>()
            .0
            .extend([play("a"), play("b")]);
        app.update();
        let sound = app.world().resource::<SoundState>();
        assert_eq!(sound.voices.len(), MAX_VOICES_PER_SOUND);
        assert!(sound.voices.values().any(|voice| voice.owner == "b"));
        assert!(sound.voices.values().all(|voice| !voice.asset.is_empty()));
    }

    #[test]
    fn pausing_ducks_the_target_bus() {
        let mut app = app();
        app.init_resource::<Time<Real>>();
        app.world_mut()
            .resource_mut::<SoundState>()
            .reset(SoundMixer::default(), scape());
        {
            let mut engine = app.world_mut().non_send_mut::<Engine>();
            engine.running = true;
            engine.paused = true;
        }
        app.add_systems(Update, drive_soundscape);
        app.update();
        let sound = app.world().resource::<SoundState>();
        assert!((sound.bus_factor(SoundBus::Music) - 0.5).abs() < 1e-6);
        assert_eq!(sound.bus_factor(SoundBus::Sfx), 1.0);
    }

    #[test]
    fn a_bent_voice_pans_from_the_opening_at_the_same_distance() {
        let (emitter, ear) = (Vec3::new(-6.0, 0.0, 0.0), Vec3::ZERO);
        let toward = Vec3::new(-0.6, 0.0, 0.8);
        assert_eq!(apparent(emitter, ear, toward, 0.0, true), emitter);
        let turned = apparent(emitter, ear, toward, 1.0, true);
        assert!((turned - Vec3::new(-3.6, 0.0, 4.8)).length() < 1e-5);
        // 2D keeps the emitter's draw depth and ignores the camera's height.
        let flat = apparent(
            Vec3::new(-600.0, 0.0, 3.0),
            Vec3::new(0.0, 0.0, 999.0),
            Vec3::new(-0.6, 0.8, 0.0),
            1.0,
            false,
        );
        assert!((flat - Vec3::new(-360.0, 480.0, 3.0)).length() < 1e-3);
    }

    #[test]
    fn set_reverb_and_underwater_muffle_land_in_the_state() {
        let mut app = app();
        app.init_resource::<Time<Real>>();
        app.world_mut()
            .resource_mut::<SoundState>()
            .soundscape
            .reverb_buses
            .clear();
        app.add_systems(Update, (apply_sound_effects, drive_soundscape).chain());
        {
            let mut fx = app.world_mut().resource_mut::<PendingEffects>();
            fx.0.push(Effect::SetReverb {
                preset: "Cave".into(),
            });
            fx.0.push(Effect::SetUnderwaterMuffle {
                bus: SoundBus::Music,
                enabled: true,
            });
        }
        app.update();
        let sound = app.world().resource::<SoundState>();
        assert!(sound.reverb_override.is_some_and(|r| r.decay > 3.0));
        for (bus, room) in SoundBus::ALL.iter().zip(&sound.acoustics) {
            assert_eq!(!room.reverb.is_off(), *bus == SoundBus::Sfx);
        }
        assert_eq!(sound.soundscape.underwater.buses, vec![SoundBus::Music]);
    }
}
