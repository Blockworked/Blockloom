//! Load the listener's recorded rooms without delaying an update.
use crate::bridge;
use crate::sound_fx::RawIr;
use blockloom_core::sound::SoundBus;
use blockloom_core::soundscape::Acoustics;
use blockloom_core::{assets, vfs};
use blockloom_protocol::RuntimeMessage;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const BUSES: usize = SoundBus::ALL.len();
const CACHE_SIZE: usize = 2 * BUSES;
type Selection<'a> = [Option<&'a str>; BUSES];

#[derive(Default)]
pub(super) struct Responses {
    root: Option<PathBuf>,
    // Keep enough room for the current and previous zones, including failed reads.
    recent: Vec<(String, Option<Arc<RawIr>>)>,
    #[cfg(not(target_arch = "wasm32"))]
    loading: Vec<Load>,
}

#[cfg(not(target_arch = "wasm32"))]
struct Load {
    // Retired reads keep their slot until they finish, but cannot publish.
    path: Option<String>,
    task: bevy::tasks::Task<Result<RawIr, String>>,
}

impl Responses {
    pub(super) fn clear(&mut self) {
        self.recent.clear();
        #[cfg(not(target_arch = "wasm32"))]
        for load in &mut self.loading {
            load.path = None;
        }
    }

    pub(super) fn select(
        &mut self,
        root: Option<&Path>,
        rooms: &[Acoustics; BUSES],
    ) -> [Option<Arc<RawIr>>; BUSES] {
        if self.root.as_deref() != root {
            self.clear();
            self.root = root.map(Path::to_owned);
        }
        let wanted = rooms.each_ref().map(|room| {
            (!room.reverb.is_off() && !room.impulse.is_empty()).then_some(room.impulse.as_str())
        });

        #[cfg(not(target_arch = "wasm32"))]
        self.collect(&wanted);
        for &path in wanted.iter().flatten() {
            if self.recent.iter().any(|(key, _)| key == path) {
                continue;
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                if self.loading.len() == BUSES
                    || self
                        .loading
                        .iter()
                        .any(|job| job.path.as_deref() == Some(path))
                {
                    continue;
                }
                let dir = self.root.clone();
                let name = path.to_owned();
                let task = bevy::tasks::IoTaskPool::get()
                    .spawn(async move { load_impulse(dir.as_deref(), &name) });
                self.loading.push(Load {
                    path: Some(path.to_owned()),
                    task,
                });
            }
            #[cfg(target_arch = "wasm32")]
            self.remember(path.to_owned(), load_impulse(root, path), &wanted);
        }

        wanted.map(|path| {
            let path = path?;
            self.recent.iter().find(|(key, _)| key == path)?.1.clone()
        })
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn collect(&mut self, wanted: &Selection<'_>) {
        let mut i = 0;
        while i < self.loading.len() {
            let load = &mut self.loading[i];
            if !wanted.contains(&load.path.as_deref()) {
                load.path = None;
            }
            let Some(result) = bevy::tasks::futures::check_ready(&mut load.task) else {
                i += 1;
                continue;
            };
            if let Some(path) = self.loading.swap_remove(i).path {
                self.remember(path, result, wanted);
            }
        }
    }

    fn remember(&mut self, path: String, result: Result<RawIr, String>, wanted: &Selection<'_>) {
        if self.recent.len() == CACHE_SIZE {
            let old = self
                .recent
                .iter()
                .position(|(p, _)| !wanted.contains(&Some(p)))
                .unwrap_or(0);
            self.recent.remove(old);
        }
        let ir = match result {
            Ok(ir) => Some(Arc::new(ir)),
            Err(why) => {
                bridge::send(&RuntimeMessage::Error {
                    actor: String::new(),
                    message: format!(
                        "Couldn't load reverb impulse \"{path}\" ({why}): use a mono or stereo WAV with its first two seconds in the first 4 MiB"
                    ),
                });
                None
            }
        };
        self.recent.push((path, ir));
    }
}

fn load_impulse(dir: Option<&Path>, path: &str) -> Result<RawIr, String> {
    let path = match dir {
        Some(_) => assets::normalize(path).ok_or("invalid project path")?,
        None => path.to_owned(),
    };
    let resolved = dir.unwrap_or_else(|| Path::new("")).join(&path);
    if let Some(bytes) = vfs::mounted(&resolved) {
        return RawIr::from_wav(&bytes);
    }
    // The APK's whole-file hook would copy the entire recording.
    #[cfg(target_os = "android")]
    if let Some(app) = bevy_android::ANDROID_APP.get()
        && let Ok(name) = std::ffi::CString::new(vfs::key(&resolved))
        && let Some(asset) = app.asset_manager().open(&name)
    {
        return RawIr::from_reader(asset);
    }
    let file = match dir {
        Some(dir) if !dir.as_os_str().is_empty() && assets::is_audio_asset(&path) => {
            assets::audio_file(dir, &path)?.ok_or("missing file")?
        }
        _ if resolved.is_file() => resolved,
        _ => return Err("missing file".into()),
    };
    RawIr::from_reader(std::fs::File::open(file).map_err(|e| e.to_string())?)
}

#[cfg(all(test, not(any(target_arch = "wasm32", target_os = "android"))))]
mod tests {
    use super::*;
    use bevy::tasks::{IoTaskPool, TaskPool};
    use std::time::{Duration, Instant};

    fn room(path: &str) -> Acoustics {
        let mut room = Acoustics {
            impulse: path.into(),
            ..Default::default()
        };
        room.reverb.mix = 1.0;
        room
    }

    fn write(file: &Path) {
        let mut wav = hound::WavWriter::create(
            file,
            hound::WavSpec {
                channels: 1,
                sample_rate: 44_100,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )
        .unwrap();
        wav.write_sample(8192_i16).unwrap();
        wav.finalize().unwrap();
    }

    fn settle(
        cache: &mut Responses,
        dir: &Path,
        rooms: &[Acoustics; BUSES],
    ) -> [Option<Arc<RawIr>>; BUSES] {
        let start = Instant::now();
        loop {
            let current = cache.select(Some(dir), rooms);
            if cache.loading.is_empty() {
                return current;
            }
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "room read stalled"
            );
            std::thread::yield_now();
        }
    }

    #[test]
    fn a_room_is_loaded_once_then_shared_only_by_buses_still_using_it() {
        IoTaskPool::get_or_init(TaskPool::new);
        let dir = std::env::temp_dir().join(format!("blockloom-rooms-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("assets")).unwrap();
        let first = "assets/a.wav";
        let next = "assets/b.wav";
        write(&dir.join(first));
        write(&dir.join(next));
        let mut cache = Responses::default();
        let mut rooms = [room(first), room(first), room(next)];
        rooms[2].reverb.mix = 0.0;
        assert!(cache.select(Some(&dir), &rooms).iter().all(Option::is_none));
        assert_eq!(cache.loading.len(), 1);
        let [Some(a), Some(b), None] = settle(&mut cache, &dir, &rooms) else {
            panic!("room missing")
        };
        assert!(Arc::ptr_eq(&a, &b));
        std::fs::remove_file(dir.join(first)).unwrap();
        rooms[1] = room(next);
        let [Some(cached), None, None] = cache.select(Some(&dir), &rooms) else {
            panic!("stale response")
        };
        assert!(Arc::ptr_eq(&a, &cached));
        let [Some(a), Some(b), None] = settle(&mut cache, &dir, &rooms) else {
            panic!("new room missing")
        };
        assert!(!Arc::ptr_eq(&a, &b));

        cache.clear();
        let [None, Some(_), None] = settle(&mut cache, &dir, &rooms) else {
            panic!("reset kept a cached file")
        };
        write(&dir.join(first));
        assert!(cache.select(Some(&dir), &rooms)[0].is_none());
        assert!(cache.loading.is_empty(), "failed room was resubmitted");
        cache.clear();
        assert!(settle(&mut cache, &dir, &rooms)[0].is_some());
        assert!(load_impulse(Some(&dir), "../a.wav").is_err());
        assert!(load_impulse(Some(&dir), "assets\\a.wav").is_ok());
        write(&dir.join("legacy.wav"));
        assert!(load_impulse(Some(&dir), "legacy.wav").is_ok());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.join(first), dir.join("assets/linked.wav")).unwrap();
            assert!(load_impulse(Some(&dir), "assets/linked.wav").is_err());
            assert!(load_impulse(Some(&dir), "assets//linked.wav").is_err());
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn switching_or_resetting_retires_in_flight_results_even_if_the_same_name_returns() {
        let pool = IoTaskPool::get_or_init(TaskPool::new);
        for reset in [false, true] {
            let mut cache = Responses::default();
            cache.loading.push(Load {
                path: Some("hall.wav".into()),
                task: pool.spawn(async { Ok(RawIr::new(8_000, vec![vec![0.25]])) }),
            });
            if reset {
                cache.clear();
            } else {
                cache.collect(&[Some("yard.wav"); BUSES]);
            }
            let start = Instant::now();
            while !cache.loading.is_empty() {
                cache.collect(&[Some("hall.wav"); BUSES]);
                assert!(start.elapsed() < Duration::from_secs(5));
                std::thread::yield_now();
            }
            assert!(cache.recent.is_empty());
        }
    }

    #[test]
    fn rapid_room_changes_bound_in_flight_and_cached_responses() {
        let pool = IoTaskPool::get_or_init(TaskPool::new);
        let mut cache = Responses::default();
        for i in 0..BUSES {
            cache.loading.push(Load {
                path: Some(format!("{i}.wav")),
                task: pool.spawn(std::future::pending()),
            });
        }
        for i in 0..100 {
            cache.clear();
            let rooms = std::array::from_fn(|_| room(&format!("room{i}.wav")));
            assert!(cache.select(None, &rooms).iter().all(Option::is_none));
            assert_eq!(cache.loading.len(), BUSES);
            assert!(cache.loading.iter().all(|job| job.path.is_none()));
        }
        for i in 0..100 {
            let name = format!("{i}.wav");
            cache.remember(
                name.clone(),
                Ok(RawIr::new(8_000, vec![vec![0.75]])),
                &[Some("0.wav"), Some(&name), None],
            );
            assert!(cache.recent.len() <= CACHE_SIZE);
            assert_eq!(cache.recent[0].0, "0.wav");
        }
    }
}
