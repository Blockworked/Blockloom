//! Keep audio state in the VM's clock. Only voice parameters cross to Web Audio.
use blockloom_core::{
    audibility::{Route, try_hear_in_world},
    project::Project,
    sense::{self, Sensors},
    sound::{
        MAX_VOICES_PER_SOUND, SoundBus, SoundMixer, distance_gain, gain_to_user,
        max_audible_distance,
    },
    soundscape::{Occlusion, ReverbSpec},
    vm::Effect,
};
use std::collections::{HashMap, HashSet};

const VOICES: usize = 32;
const SAMPLE_RATE: f64 = 22050.;
/// Ask about every sixth tick: about ten times a second at 60 fps.
const LISTEN_EVERY: u64 = 6;
/// Voices asked about per round. Twelve rays each keeps a round well inside
/// the per-tick query budget the blocks also draw on.
const ASKS_PER_ROUND: usize = 16;

struct Voice {
    serial: u32,
    name: String,
    remaining: f64,
    /// Unwrapped source time, integrating the pitch in effect on each step.
    cursor: f64,
    gain: f32,
    pitch: f32,
    looping: bool,
    bus: SoundBus,
    at: Option<String>,
    /// The last answer from the shared audibility query, if asked yet.
    heard: Option<Heard>,
    /// The first enabled 3D tick on which this voice should be sampled again.
    due: Option<u64>,
}

impl Voice {
    fn follows(&self, actor: &str, sound: &str) -> bool {
        self.at.as_deref() == Some(actor) && (sound.is_empty() || self.name == sound)
    }
}

/// What walls and openings do to one voice, on top of straight falloff.
#[derive(Clone, Copy)]
struct Heard {
    factor: f32,
    /// Where a bent route arrives from, unit length from the ear.
    bend: Option<[f32; 3]>,
}

/// Positional voices to ask about this round, answered where the physics
/// queries are installed (inside the simulation's service scope).
pub(crate) struct Asks {
    frame: u64,
    occlusion: Occlusion,
    ear: [f32; 3],
    probes: Vec<Probe>,
}

struct Probe {
    due: u64,
    serial: Option<u32>,
    source: [f32; 3],
    answer: Option<Heard>,
}

impl Asks {
    /// Spend only spare slots on starts. An existing probe at the same position
    /// can cover an entire group without delaying any overdue voice.
    pub fn include_starts(
        &mut self,
        mixer: &Mixer,
        effects: &[Effect],
        skip: impl Fn(usize) -> bool,
    ) {
        if self.probes.len() == ASKS_PER_ROUND || effects.is_empty() {
            return;
        }
        sense::read(|sensors| {
            for (i, effect) in effects.iter().enumerate() {
                let Effect::PlaySound {
                    at: Some(id),
                    sound,
                    ..
                } = effect
                else {
                    continue;
                };
                if skip(i) || !mixer.clips.contains_key(sound) {
                    continue;
                }
                let Some(actor) = sensors.actors.get(id) else {
                    continue;
                };
                let source = actor.position;
                if self.probes.iter().all(|probe| probe.source != source) {
                    self.probes.push(Probe {
                        due: self.frame,
                        serial: None,
                        source,
                        answer: None,
                    });
                    if self.probes.len() == ASKS_PER_ROUND {
                        break;
                    }
                }
            }
        });
    }

    fn initial(&self, project: &Project, actor: &str) -> Option<Heard> {
        if self.ear != project.world.camera.position {
            return None;
        }
        let position = project.actor(actor)?.placement().position;
        self.probes.iter().find(|p| p.source == position)?.answer
    }

    pub fn answer(&mut self) {
        for probe in &mut self.probes {
            let Some(heard) = try_hear_in_world(probe.source, self.ear, true, &self.occlusion)
            else {
                continue;
            };
            let straight = rapier3d::math::Vector::from(probe.source)
                .distance(rapier3d::math::Vector::from(self.ear));
            probe.answer = Some(Heard {
                factor: heard.path_factor(straight, true),
                bend: (heard.route == Route::Bent).then_some(heard.direction),
            });
        }
    }
}

struct Room {
    epoch: u32,
    spec: [f32; 5],
    sends: Vec<(u32, f32)>,
}

pub(crate) struct Mixer {
    clips: HashMap<String, f64>,
    bus: SoundMixer,
    voices: Vec<Voice>,
    serial: u32,
    sent: bool,
    frame: u64,
    warned_missing: bool,
    reverb: Option<ReverbSpec>,
    room_epoch: u32,
    last_room: Option<Room>,
}

impl Mixer {
    pub fn new(project: &Project) -> Self {
        let mut clips = HashMap::new();
        if let Some(entries) = project
            .plugin_resources
            .iter()
            .find(|r| r.plugin == "com.blockworked.loom" && r.type_id == "Library")
            .and_then(|r| r.payload.as_object())
        {
            for (id, entry) in entries {
                if !id.starts_with("audio-") {
                    continue;
                }
                let (Some(name), Some(chunks)) =
                    (entry["name"].as_str(), entry["audio"].as_array())
                else {
                    continue;
                };
                // Studio supplies byte counts instead of copying the PCM into the VM.
                let samples = if chunks.first().and_then(|v| v.as_str()) == Some("media1") {
                    chunks.get(2).and_then(|v| v.as_u64()).unwrap_or(0) as usize / 4
                } else {
                    chunks
                        .iter()
                        .filter_map(|v| v.as_str())
                        .map(str::len)
                        .sum::<usize>()
                        / 4
                };
                if !name.is_empty() && name.len() <= 256 && (1..=220500).contains(&samples) {
                    clips.insert(name.to_owned(), samples as f64 / SAMPLE_RATE);
                }
            }
        }
        Self {
            clips,
            bus: project.settings.sound,
            voices: Vec::new(),
            serial: 0,
            sent: false,
            frame: 0,
            warned_missing: false,
            reverb: None,
            room_epoch: 0,
            last_room: None,
        }
    }

    pub fn reset(&mut self, project: &Project) {
        // Thunder rolls on through a scene switch, as desktop's does.
        self.voices.retain(|v| v.name.is_empty());
        self.bus = project.settings.sound;
        self.warned_missing = false;
        self.reverb = None;
        self.room_epoch = self.room_epoch.wrapping_add(1);
    }

    /// Send only changed rooms and routing. A new generation discards the
    /// old tail even if the next scene uses the same preset.
    pub fn room_snapshot(&mut self, project: &Project) -> Option<String> {
        let scape = &project.world.soundscape;
        let mut room = self.reverb.unwrap_or(scape.reverb);
        room.normalize();
        let epoch = self.room_epoch;
        if room.is_off() || (scape.reverb_buses.is_empty() && self.reverb.is_none()) {
            self.last_room.take()?;
            return Some(serde_json::json!([1, epoch, null, []]).to_string());
        }
        let spec = [
            room.mix,
            room.size,
            room.decay,
            room.damping,
            room.excursion,
        ];
        let sends = self.voices.iter().map(|v| {
            let wet = if scape.reverb_affects(v.bus, self.reverb.is_some()) {
                room.mix
            } else {
                0.
            };
            (v.serial, wet)
        });
        if let Some(last) = &self.last_room
            && last.epoch == epoch
            && last.spec == spec
            && last.sends.iter().copied().eq(sends.clone())
        {
            return None;
        }
        let sends = sends.collect::<Vec<_>>();
        let update = serde_json::to_string(&(1, epoch, spec, &sends)).ok()?;
        self.last_room = Some(Room { epoch, spec, sends });
        Some(update)
    }

    /// One clap of the built-in thunder: five seconds on the effects bus,
    /// as desktop's `Thunder`. Its voice has an empty name, which no sound
    /// in the Library has, so no sound block can stop or reshape it.
    pub fn thunder(&mut self, gain: f32) {
        if self.voices.len() == VOICES {
            self.voices.remove(0);
        }
        self.serial = self.serial.wrapping_add(1);
        self.voices.push(Voice {
            serial: self.serial,
            name: String::new(),
            remaining: 5.,
            cursor: 0.,
            gain,
            pitch: 1.,
            looping: false,
            bus: SoundBus::Sfx,
            at: None,
            heard: None,
            due: None,
        });
    }

    pub fn tick(&mut self, dt: f64, sensors: &mut Sensors) {
        self.voices.retain_mut(|voice| {
            let played = dt * f64::from(voice.pitch);
            voice.cursor += played;
            voice.remaining -= played;
            voice.looping || voice.remaining > 0.
        });
        sensors.sounds.extend(
            self.voices
                .iter()
                .filter(|v| !v.name.is_empty())
                .map(|v| v.name.clone()),
        );
        for &bus in SoundBus::ALL {
            sensors
                .bus_volumes
                .insert(bus, gain_to_user(self.bus.gain(bus)) as f32);
        }
    }

    pub fn apply(
        &mut self,
        effect: &Effect,
        project: &Project,
        deleting: &HashSet<String>,
        sampled: Option<&Asks>,
    ) -> Option<&'static str> {
        use Effect::*;
        match effect {
            PlaySound {
                sound,
                volume,
                pitch,
                loop_,
                bus,
                at,
                ..
            } => {
                // A disappearing source cannot evict another cue before being dropped.
                if project.world.soundscape.strict_emitters
                    && at
                        .as_ref()
                        .is_some_and(|id| deleting.contains(id) || project.actor(id).is_none())
                {
                    return (!std::mem::replace(&mut self.warned_missing, true))
                        .then_some("Sound source is gone: keep the actor alive or use play sound");
                }
                let &remaining = self.clips.get(sound)?;
                let heard = sampled
                    .filter(|asks| asks.frame == self.frame)
                    .and_then(|asks| asks.initial(project, at.as_deref()?));
                if self.voices.iter().filter(|v| v.name == *sound).count() >= MAX_VOICES_PER_SOUND {
                    if let Some(i) = self.voices.iter().position(|v| v.name == *sound) {
                        self.voices.remove(i);
                    }
                } else if self.voices.len() == VOICES {
                    self.voices.remove(0);
                }
                self.serial = self.serial.wrapping_add(1);
                self.voices.push(Voice {
                    serial: self.serial,
                    name: sound.clone(),
                    remaining,
                    cursor: 0.,
                    gain: *volume,
                    pitch: *pitch,
                    looping: *loop_,
                    bus: *bus,
                    at: at.clone(),
                    heard,
                    due: heard.map(|_| self.frame.saturating_add(LISTEN_EVERY)),
                });
            }
            Stopped => {
                self.voices.clear();
                self.room_epoch = self.room_epoch.wrapping_add(1);
            }
            SetReverb { preset } => {
                if let Some(spec) = ReverbSpec::preset(preset) {
                    self.reverb = Some(spec);
                }
            }
            DeleteActor { actor } if project.world.soundscape.strict_emitters => {
                self.voices.retain(|v| !v.follows(actor, ""));
            }
            StopEmitterSound { actor, sound } => {
                self.voices.retain(|v| !v.follows(actor, sound));
            }
            RetuneEmitterSound {
                actor,
                sound,
                volume,
                pitch,
            } => {
                for voice in self.voices.iter_mut().filter(|v| v.follows(actor, sound)) {
                    voice.gain = *volume;
                    voice.pitch = *pitch;
                }
            }
            StopSound { sound, .. } => {
                self.voices
                    .retain(|v| v.name.is_empty() || (!sound.is_empty() && *sound != v.name));
                if sound.is_empty() {
                    self.room_epoch = self.room_epoch.wrapping_add(1);
                }
            }
            SetSoundVolume { sound, volume, .. } => {
                for voice in self.voices.iter_mut().filter(|v| v.name == *sound) {
                    voice.gain = *volume;
                }
            }
            SetSoundPitch { sound, pitch, .. } => {
                for voice in self.voices.iter_mut().filter(|v| v.name == *sound) {
                    voice.pitch = *pitch;
                }
            }
            SetBusVolume { bus, volume } => self.bus.set_gain(*bus, *volume),
            _ => {}
        }
        None
    }

    /// Probe the oldest deadlines first. Keep an enabled batch open until
    /// the VM has run so new sounds can use any remaining slots.
    pub fn asks(&mut self, project: &Project) -> Option<Asks> {
        let occlusion = project.world.soundscape.occlusion;
        let enabled = project.world.mode.is_3d() && occlusion.enabled;
        self.frame = self.frame.saturating_add(1);
        let mut probes = Vec::new();
        for voice in &mut self.voices {
            let Some(actor) = voice
                .at
                .as_ref()
                .filter(|_| enabled)
                .and_then(|id| project.actor(id))
            else {
                voice.heard = None;
                voice.due = None;
                continue;
            };
            let due = *voice.due.get_or_insert(self.frame);
            if due <= self.frame {
                probes.push(Probe {
                    due,
                    serial: Some(voice.serial),
                    source: actor.placement().position,
                    answer: None,
                });
            }
        }
        if !enabled {
            return None;
        }
        // Stable ties preserve insertion order without disturbing FIFO eviction.
        probes.sort_by_key(|p| p.due);
        probes.truncate(ASKS_PER_ROUND);
        Some(Asks {
            frame: self.frame,
            occlusion,
            ear: project.world.camera.position,
            probes,
        })
    }

    pub fn heard(&mut self, asks: &Asks) {
        if asks.frame != self.frame {
            return;
        }
        for probe in &asks.probes {
            let Some(serial) = probe.serial else { continue };
            if let Some(voice) = self.voices.iter_mut().find(|v| v.serial == serial) {
                let delay = if let Some(answer) = probe.answer {
                    voice.heard = Some(answer);
                    LISTEN_EVERY
                } else {
                    // Keep the last valid path. Other overdue voices get a turn first.
                    1
                };
                voice.due = Some(asks.frame.saturating_add(delay));
            }
        }
    }

    pub fn snapshot(&mut self, project: &Project, timed: bool) -> Option<String> {
        if self.voices.is_empty() && !self.sent {
            return None;
        }
        self.sent = !self.voices.is_empty();
        let three = project.world.mode.is_3d();
        let camera = &project.world.camera;
        use rapier3d::math::Vector;
        let eye = if three {
            Vector::from(camera.position)
        } else {
            Vector::ZERO
        };
        let right = if three {
            (Vector::from(camera.look_at) - eye)
                .cross(Vector::Y)
                .normalize_or_zero()
        } else {
            Vector::X
        };
        let voices = self.voices.iter().map(|v| {
            let mut gain = v.gain * self.bus.output_gain(v.bus);
            let mut pan = 0.;
            if let Some(at) = &v.at
                && let Some(actor) = project.actors.iter().find(|a| a.id == *at)
            {
                let mut delta = Vector::from(actor.placement().position) - eye;
                if !three {
                    delta.z = 0.;
                }
                let distance = delta.length();
                gain *= distance_gain(distance, three);
                if let Some(heard) = v.heard {
                    gain *= heard.factor;
                    // A bent route pans from the opening, at the same distance.
                    if let Some(bend) = heard.bend {
                        delta = Vector::from(bend) * distance;
                    }
                }
                pan = (delta.dot(right) / max_audible_distance(three)).clamp(-1., 1.);
            }
            (v.serial, &v.name, gain, v.pitch, v.looping, pan, v.cursor)
        });
        if timed {
            serde_json::to_string(&(2, voices.collect::<Vec<_>>())).ok()
        } else {
            let legacy: Vec<_> = voices
                .map(|(id, name, gain, pitch, looping, pan, _)| {
                    (id, name, gain, pitch, looping, pan)
                })
                .collect();
            serde_json::to_string(&legacy).ok()
        }
    }
}
