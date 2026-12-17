//! Keep audio state in the VM's clock. Only voice parameters cross to Web Audio.
use blockloom_core::{
    project::Project,
    sense::Sensors,
    soundscape::{ReverbSpec, bus_is_affected},
    sound::{
        MAX_VOICES_PER_SOUND, SoundBus, SoundMixer, distance_gain, gain_to_user,
        max_audible_distance,
    },
    vm::Effect,
};
use std::collections::HashMap;

const VOICES: usize = 32;
const SAMPLE_RATE: f64 = 22050.;

struct Voice {
    serial: u32,
    name: String,
    remaining: f64,
    gain: f32,
    pitch: f32,
    looping: bool,
    bus: SoundBus,
    at: Option<String>,
}

pub(crate) struct Mixer {
    clips: HashMap<String, f64>,
    bus: SoundMixer,
    voices: Vec<Voice>,
    serial: u32,
    sent: bool,
    /// `set reverb to`, for the rest of the scene, as desktop's override.
    reverb: Option<ReverbSpec>,
    /// The room Web Audio last heard of.
    room_sent: Option<ReverbSpec>,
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
            reverb: None,
            room_sent: None,
        }
    }

    pub fn reset(&mut self, project: &Project) {
        // Thunder rolls on through a scene switch, as desktop's does.
        self.voices.retain(|v| v.name.is_empty());
        self.bus = project.settings.sound;
        self.reverb = None;
    }

    /// The room the project and `set reverb to` make, as desktop's base
    /// acoustics with no zones: a preset replaces the project's reverb.
    fn room(&self, project: &Project) -> ReverbSpec {
        self.reverb.unwrap_or(project.world.soundscape.reverb)
    }

    /// The room's mix, size, decay, damping and wander when it changed
    /// since Web Audio last heard. Loom builds its own tail from them.
    pub fn room_change(&mut self, project: &Project) -> Option<Vec<f32>> {
        let room = self.room(project);
        if self.room_sent == Some(room) || (self.room_sent.is_none() && room.is_off()) {
            return None;
        }
        self.room_sent = Some(room);
        Some(vec![
            room.mix.clamp(0., 1.),
            room.size.clamp(0., 1.),
            room.decay.clamp(0.1, 20.),
            room.damping.clamp(0., 1.),
            room.excursion.clamp(0., 1.),
        ])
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
            gain,
            pitch: 1.,
            looping: false,
            bus: SoundBus::Sfx,
            at: None,
        });
    }

    pub fn tick(&mut self, dt: f64, sensors: &mut Sensors) {
        self.voices.retain_mut(|voice| {
            voice.remaining -= dt * f64::from(voice.pitch);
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

    pub fn apply(&mut self, effect: &Effect) {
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
                let Some(&remaining) = self.clips.get(sound) else {
                    return;
                };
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
                    gain: *volume,
                    pitch: *pitch,
                    looping: *loop_,
                    bus: *bus,
                    at: at.clone(),
                });
            }
            Stopped => self.voices.clear(),
            StopSound { sound, .. } => self
                .voices
                .retain(|v| v.name.is_empty() || (!sound.is_empty() && *sound != v.name)),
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
            // The exporter refuses names that aren't presets.
            SetReverb { preset } => {
                if let Some(spec) = ReverbSpec::preset(preset) {
                    self.reverb = Some(spec);
                }
            }
            _ => {}
        }
    }

    pub fn snapshot(&mut self, project: &Project) -> Option<String> {
        if self.voices.is_empty() && !self.sent {
            return None;
        }
        self.sent = !self.voices.is_empty();
        let three = project.world.mode.is_3d();
        let room = self.room(project);
        let scape = &project.world.soundscape;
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
        let voices: Vec<_> = self
            .voices
            .iter()
            .map(|v| {
                let mut gain = v.gain * self.bus.master_volume * self.bus.gain(v.bus);
                let mut pan = 0.;
                if let Some(at) = &v.at
                    && let Some(actor) = project.actors.iter().find(|a| a.id == *at)
                {
                    let mut delta = Vector::from(actor.placement().position) - eye;
                    if !three {
                        delta.z = 0.;
                    }
                    gain *= distance_gain(delta.length(), three);
                    pan = (delta.dot(right) / max_audible_distance(three)).clamp(-1., 1.);
                }
                // Desktop adds the tail over the dry sound at the room's mix
                // for the buses the project reverb reaches.
                let wet = if !room.is_off() && bus_is_affected(&scape.reverb_buses, v.bus) {
                    room.mix.clamp(0., 1.)
                } else {
                    0.
                };
                (v.serial, &v.name, gain, v.pitch, v.looping, pan, wet)
            })
            .collect();
        serde_json::to_string(&voices).ok()
    }
}
