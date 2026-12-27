//! At capacity, keep the current player until its replacement can be submitted.
use super::*;

// Waiting requests own a handle, never an entity, player, mixer slot or permanent cache entry.
const MAX_WAITING: usize = 16;
const MAX_WAITING_PER_FILE: usize = 4;
const ONE_SHOT_WINDOW: std::time::Duration = std::time::Duration::from_millis(250);

pub(super) struct Waiting {
    pub voice: NewVoice,
    handle: Handle<AudioSource>,
    queued_at: std::time::Duration,
    verified: Option<std::sync::Weak<[u8]>>,
}

impl Waiting {
    fn expired(&self, clock: std::time::Duration) -> bool {
        !self.voice.looped
            && self.voice.bus != SoundBus::Music
            && clock.saturating_sub(self.queued_at) >= ONE_SHOT_WINDOW
    }
}

impl SoundState {
    // A failed reload can leave old bytes in Assets. They cannot start a replacement.
    pub(super) fn load_failed(
        cache: &mut HashMap<String, Handle<AudioSource>>,
        checked: &mut HashMap<String, std::sync::Weak<[u8]>>,
        assets: &AssetServer,
        handle: &Handle<AudioSource>,
        path: &str,
        owner: &str,
    ) -> bool {
        if !matches!(assets.load_state(handle), bevy::asset::LoadState::Failed(_)) {
            return false;
        }
        if cache.get(path) == Some(handle) {
            cache.remove(path);
            checked.remove(path);
        }
        bridge::send(&RuntimeMessage::Error {
            actor: owner.into(),
            message: format!("Couldn't load sound {path}: check the asset path and file format"),
        });
        true
    }

    /// Reclaim dead slots before choosing a live victim, even without a listener.
    pub(super) fn retire_invalid(
        &mut self,
        commands: &mut Commands,
        engine: &Engine,
        assets: &AssetServer,
        loaded: &Assets<AudioSource>,
        finished: impl Fn(Entity) -> bool,
    ) {
        let mut retired = Vec::new();
        for (&id, v) in &self.voices {
            if v.at
                .as_ref()
                .is_some_and(|(name, entity)| engine.entities.get(name) != Some(entity))
            {
                retired.push(id);
                continue;
            }
            let Some(handle) = &v.pending else {
                if finished(v.entity) {
                    retired.push(id);
                }
                continue;
            };
            if Self::load_failed(
                &mut self.cache,
                &mut self.checked,
                assets,
                handle,
                &v.asset,
                &v.owner,
            ) || loaded.get(handle).is_some_and(|file| {
                !Self::check_source(&mut self.checked, file, &v.asset, &v.owner)
            }) {
                if v.weather.is_some() {
                    self.failed.insert(v.asset.clone());
                }
                retired.push(id);
            }
        }
        for id in retired {
            self.drop_voice(commands, id);
        }
    }

    /// Bevy loads bytes without opening the decoder and unwraps decoder errors on play.
    pub(super) fn check_source(
        checked: &mut HashMap<String, std::sync::Weak<[u8]>>,
        file: &AudioSource,
        path: &str,
        owner: &str,
    ) -> bool {
        let bytes = Arc::downgrade(&file.bytes);
        if checked.get(path).is_some_and(|old| old.ptr_eq(&bytes)) {
            return true;
        }
        if !Self::decodable(file, path, owner) {
            checked.remove(path);
            return false;
        }
        checked.insert(path.into(), bytes);
        true
    }

    fn decodable(file: &AudioSource, path: &str, owner: &str) -> bool {
        let decoder = rodio::Decoder::builder()
            .with_byte_len(file.bytes.len() as u64)
            .with_data(std::io::Cursor::new(file.clone()))
            .build();
        if !decoder.is_ok_and(|mut stream| stream.next().is_some()) {
            bridge::send(&RuntimeMessage::Error {
                actor: owner.into(),
                message: format!(
                    "Unreadable sound {path}: choose a nonempty WAV, OGG, FLAC or MP3"
                ),
            });
            return false;
        }
        true
    }

    fn file_count(&self, asset: &str) -> usize {
        self.voices.values().filter(|v| v.asset == asset).count()
    }

    pub(super) fn full(&self, asset: &str) -> bool {
        self.voices.len() >= MAX_VOICES || self.file_count(asset) >= MAX_VOICES_PER_SOUND
    }

    // At both caps, removing one eligible voice of the same file satisfies both.
    fn victim(&self, asset: &str) -> Option<u64> {
        let same_file = self.file_count(asset) >= MAX_VOICES_PER_SOUND;
        let mut first = None;
        for &id in &self.order {
            let voice = &self.voices[&id];
            if voice.weather.is_some() || same_file && voice.asset != asset {
                continue;
            }
            if !self.soundscape.finish_room_echo || voice.fx.draining() {
                return Some(id);
            }
            first.get_or_insert(id);
        }
        first
    }

    pub(super) fn request(
        &mut self,
        commands: &mut Commands,
        assets: &AssetServer,
        dir: Option<&std::path::Path>,
        new: NewVoice,
    ) {
        let path = &new.asset;
        self.waiting.retain(|w| !w.expired(self.clock));
        // No competition with another file below the global cap.
        if !self.full(path) && !self.waiting.iter().any(|w| w.voice.asset == *path) {
            let handle = self.handle_for(assets, dir, path);
            self.add_voice(commands, handle, new);
            return;
        }
        let same = self
            .waiting
            .iter()
            .filter(|w| w.voice.asset == *path)
            .count();
        if same >= MAX_WAITING_PER_FILE {
            // Keep the newest repetition, like the ordinary per-file FIFO.
            let oldest = self
                .waiting
                .iter()
                .position(|w| w.voice.asset == *path)
                .unwrap();
            self.waiting.remove(oldest);
        } else if self.waiting.len() >= MAX_WAITING {
            return;
        }
        let handle = self
            .resident(path)
            .cloned()
            .unwrap_or_else(|| load_sound(assets, dir, path));
        self.waiting.push_back(Waiting {
            voice: new,
            handle,
            queued_at: self.clock,
            verified: None,
        });
    }

    pub(super) fn promote(
        &mut self,
        commands: &mut Commands,
        assets: &AssetServer,
        loaded: &Assets<AudioSource>,
        engine: &Engine,
        transforms: &Query<&Transform, Without<VoiceTag>>,
        listener: Option<Vec3>,
        can_submit: bool,
    ) {
        for _ in 0..self.waiting.len() {
            let mut waiting = self.waiting.pop_front().unwrap();
            if waiting.expired(self.clock) {
                continue;
            }
            let new = &mut waiting.voice;
            let ready = if let Some((id, entity)) = &new.at {
                if engine.entities.get(id) != Some(entity) {
                    continue;
                }
                new.start = transforms.get(*entity).ok().map(|t| t.translation);
                new.start.is_some() && listener.is_some()
            } else {
                new.position.is_none() || listener.is_some()
            };
            if Self::load_failed(
                &mut self.cache,
                &mut self.checked,
                assets,
                &waiting.handle,
                &new.asset,
                &new.owner,
            ) {
                continue;
            }
            if let Some(file) = loaded.get(&waiting.handle) {
                // Weak references to an Arc slice retain its allocation. Keep cold
                // checks with the request until a slot is actually available.
                let bytes = Arc::downgrade(&file.bytes);
                if !waiting
                    .verified
                    .as_ref()
                    .or_else(|| self.checked.get(&new.asset))
                    .is_some_and(|old| old.ptr_eq(&bytes))
                {
                    if !Self::decodable(file, &new.asset, &new.owner) {
                        continue;
                    }
                    waiting.verified = Some(bytes);
                }
                if can_submit && ready {
                    if let Some(bytes) = waiting.verified {
                        self.checked.insert(new.asset.clone(), bytes);
                    }
                    self.admit(commands, waiting.handle, waiting.voice);
                    continue;
                }
            }
            self.waiting.push_back(waiting);
        }
    }

    /// The source and spatial binding must have passed their checks.
    pub(super) fn admit(
        &mut self,
        commands: &mut Commands,
        handle: Handle<AudioSource>,
        new: NewVoice,
    ) {
        if self.full(&new.asset) {
            let Some(id) = self.victim(&new.asset) else {
                if !self.cache.contains_key(&new.asset) {
                    self.checked.remove(&new.asset);
                }
                return;
            };
            self.drop_voice(commands, id);
        }
        self.cache
            .entry(new.asset.clone())
            .or_insert_with(|| handle.clone());
        self.add_voice(commands, handle, new);
    }

    /// An earlier, blocked positional request can hold the only handle.
    pub(super) fn resident(&self, path: &str) -> Option<&Handle<AudioSource>> {
        self.cache.get(path).or_else(|| {
            self.waiting
                .iter()
                .find(|w| w.voice.asset == path)
                .map(|w| &w.handle)
        })
    }

    /// Silent weather slots remain resident unless the project opts into restarts.
    pub(super) fn weather_victim(&self, path: &str) -> Option<u64> {
        let count = self.file_count(path);
        // Even after one removal we must leave one slot for gameplay.
        if self.voices.len() >= MAX_VOICES || count >= MAX_VOICES_PER_SOUND {
            return None;
        }
        self.voices
            .iter()
            .filter_map(|(&id, voice)| {
                let index = voice.weather?;
                (voice.volume == 0.0 && (count < MAX_VOICES_PER_SOUND - 1 || voice.asset == path))
                    .then_some((index, id))
            })
            .min()
            .map(|(_, id)| id)
    }
}

pub(super) fn load_sound(
    assets: &AssetServer,
    dir: Option<&std::path::Path>,
    path: &str,
) -> Handle<AudioSource> {
    let resolved = dir
        .and_then(|root| blockloom_core::assets::resolve(root, path))
        .map(|file| file.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string());
    assets.load::<AudioSource>(resolved)
}
