//! Keep audio state in the VM's clock. Only voice parameters cross to Web Audio.
use blockloom_core::{
    audibility::{Route, hear_in_world},
    project::Project,
    sense::Sensors,
    sound::{
        MAX_VOICES_PER_SOUND, SoundBus, SoundMixer, distance_gain, gain_to_user,
        max_audible_distance,
    },
    soundscape::Occlusion,
    vm::Effect,
};
use std::collections::HashMap;

const VOICES: usize = 32;
const SAMPLE_RATE: f64 = 22050.;
/// Ask about every sixth tick: about ten times a second at 60 fps.
const LISTEN_EVERY: u32 = 6;
/// Voices asked about per round. Twelve rays each keeps a round well inside
/// the per-tick query budget the blocks also draw on.
const ASKS_PER_ROUND: usize = 16;

struct Voice {
    serial: u32,
    name: String,
    remaining: f64,
    gain: f32,
    pitch: f32,
    looping: bool,
    bus: SoundBus,
    at: Option<String>,
    /// The last answer from the shared audibility query, if asked yet.
    heard: Option<Heard>,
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
    occlusion: Occlusion,
    asks: Vec<(u32, [f32; 3], [f32; 3])>,
    answers: Vec<(u32, Heard)>,
}

impl Asks {
    pub fn answer(&mut self) {
        let occlusion = self.occlusion;
        self.answers = self
            .asks
            .iter()
            .map(|&(serial, source, ear)| {
                let heard = hear_in_world(source, ear, true, &occlusion);
                let straight = rapier3d::math::Vector::from(source)
                    .distance(rapier3d::math::Vector::from(ear));
                let bend = (heard.route == Route::Bent).then_some(heard.direction);
                (
                    serial,
                    Heard {
                        factor: heard.path_factor(straight, true),
                        bend,
                    },
                )
            })
            .collect();
    }
}

pub(crate) struct Mixer {
    clips: HashMap<String, f64>,
    bus: SoundMixer,
    voices: Vec<Voice>,
    serial: u32,
    sent: bool,
    frame: u32,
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
        }
    }

    pub fn reset(&mut self, project: &Project) {
        // Thunder rolls on through a scene switch, as desktop's does.
        self.voices.retain(|v| v.name.is_empty());
        self.bus = project.settings.sound;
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
            heard: None,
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
                    heard: None,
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
            _ => {}
        }
    }

    /// Which positional voices to ask about this tick, if any. New voices are
    /// asked about at once so they never start clear through a wall. Only 3D
    /// asks: the web listener for 2D sits at the origin, not the camera.
    pub fn asks(&mut self, project: &Project) -> Option<Asks> {
        let occlusion = project.world.soundscape.occlusion;
        if !project.world.mode.is_3d() || !occlusion.enabled {
            for voice in &mut self.voices {
                voice.heard = None;
            }
            return None;
        }
        self.frame = self.frame.wrapping_add(1);
        let round = self.frame.is_multiple_of(LISTEN_EVERY);
        let ear = project.world.camera.position;
        let asks: Vec<_> = self
            .voices
            .iter_mut()
            .filter_map(|voice| {
                let Some(actor) = voice
                    .at
                    .as_ref()
                    .and_then(|at| project.actors.iter().find(|a| a.id == *at))
                else {
                    voice.heard = None;
                    return None;
                };
                (round || voice.heard.is_none())
                    .then(|| (voice.serial, actor.placement().position, ear))
            })
            .take(ASKS_PER_ROUND)
            .collect();
        (!asks.is_empty()).then_some(Asks {
            occlusion,
            asks,
            answers: Vec::new(),
        })
    }

    pub fn heard(&mut self, asks: Asks) {
        for (serial, heard) in asks.answers {
            if let Some(voice) = self.voices.iter_mut().find(|v| v.serial == serial) {
                voice.heard = Some(heard);
            }
        }
    }

    pub fn snapshot(&mut self, project: &Project) -> Option<String> {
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
                (v.serial, &v.name, gain, v.pitch, v.looping, pan)
            })
            .collect();
        serde_json::to_string(&voices).ok()
    }
}
