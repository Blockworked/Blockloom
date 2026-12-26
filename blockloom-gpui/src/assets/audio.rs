//! Keep stream setup, decoding and device teardown off the UI thread.
use super::{Assets, thumbnails::open_media};
use blockloom_app::sfx::Recipe;
use blockloom_core::assets::{AssetKind, kind_of};
use gpui::{Context, Task};
use rodio::{Decoder, DeviceSinkBuilder, Player, Source, mixer::Mixer};
use std::{
    fs::File,
    io::{BufReader, Cursor},
    path::Path,
    sync::mpsc::{self, Receiver, RecvTimeoutError},
    time::Duration,
};

pub(super) struct Playback {
    _cancel_on_drop: mpsc::Sender<()>,
    _completion: Task<()>,
}

fn decode(root: &Path, path: &str) -> Result<Decoder<BufReader<File>>, &'static str> {
    if kind_of(path) != AssetKind::Audio {
        return Err("Select a WAV, OGG, FLAC or MP3 file to preview.");
    }
    let (file, _) = open_media(root, path).map_err(|_| "Cannot open audio. Refresh the assets.")?;
    Decoder::try_from(file).map_err(|_| "Cannot decode this sound. Check its format and contents.")
}

fn audition(mixer: &Mixer, clip: impl Source + Send + 'static) -> Player {
    // Rodio reads the channel count and rate when the queue joins the mixer.
    let (player, output) = Player::new();
    // Device buffers can still hold the last frames when Rodio's queue empties.
    let drain = rodio::source::Zero::new(clip.channels(), clip.sample_rate())
        .take_duration(Duration::from_millis(150));
    player.append(clip);
    player.append(drain);
    mixer.add(output);
    player
}

fn play(audio: impl Source + Send + 'static, stop: Receiver<()>) -> Result<(), &'static str> {
    let mut device = DeviceSinkBuilder::open_default_sink()
        .map_err(|_| "No audio output available. Check the default sound device.")?;
    device.log_on_drop(false);
    if stop
        .try_recv()
        .is_err_and(|e| e == mpsc::TryRecvError::Empty)
    {
        let player = audition(device.mixer(), audio);
        while !player.empty()
            && stop.recv_timeout(Duration::from_millis(50)) == Err(RecvTimeoutError::Timeout)
        {
        }
        player.stop();
    }
    Ok(())
}

impl Assets {
    pub(super) fn toggle_audio(&mut self, cx: &mut Context<Self>) {
        self.error = None;
        if self.playback.take().is_some() {
            cx.notify();
            return;
        }
        self.preview(None, cx);
    }

    pub(super) fn preview(&mut self, effect: Option<(Recipe, u8)>, cx: &mut Context<Self>) {
        self.playback = None;
        self.error = None;
        let root = self.thumbnails.root().to_owned();
        let path = self.selected.clone();
        let (cancel, stop) = mpsc::channel();
        let (report, result) = async_channel::bounded(1);
        if std::thread::Builder::new()
            .name("asset-preview".into())
            .spawn(move || {
                let result = match effect {
                    Some((recipe, variant)) => recipe
                        .wav(variant)
                        .and_then(|wav| {
                            Decoder::new(Cursor::new(wav))
                                .map_err(|_| "Cannot decode this preview: try a different preset")
                        })
                        .and_then(|clip| play(clip, stop)),
                    None => decode(&root, &path).and_then(|clip| play(clip, stop)),
                };
                let _ = report.try_send(result);
            })
            .is_err()
        {
            self.error = Some("Cannot start audio. Close other previews and retry.".into());
        } else {
            let task = cx.spawn(async move |this, cx| {
                let outcome = result
                    .recv()
                    .await
                    .unwrap_or(Err("Audio preview stopped unexpectedly."));
                let _ = this.update(cx, |this, cx| {
                    this.playback = None;
                    if let Err(error) = outcome {
                        this.error = Some(error.into());
                    }
                    cx.notify();
                });
            });
            self.playback = Some(Playback {
                _cancel_on_drop: cancel,
                _completion: task,
            });
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{audition, decode};
    use blockloom_app::sfx::{Preset, Recipe, VARIANTS};
    use rodio::{buffer::SamplesBuffer, mixer::mixer};
    use std::{io::Cursor, num::NonZero};

    #[test]
    fn audition_keeps_the_first_stereo_frames_in_their_own_channels() {
        let stereo = NonZero::new(2).unwrap();
        for hz in [44_100, 48_000] {
            let rate = NonZero::new(hz).unwrap();
            let (mix, mut samples) = mixer(stereo, rate);
            let clip = [0.5, -0.25, 0.0, 0.125].repeat(160);
            let player = audition(&mix, SamplesBuffer::new(stereo, rate, clip.clone()));
            assert_eq!(samples.by_ref().take(clip.len()).collect::<Vec<_>>(), clip);
            assert!(!player.empty());
            assert!(samples.by_ref().take(hz as usize * 2 / 5).all(|v| v == 0.));
            assert!(player.empty());
        }
    }

    #[test]
    fn sound_effect_preview_matches_baked_mono_in_both_channels() {
        for preset in [Preset::Pickup, Preset::Landing] {
            for id in 1..=VARIANTS {
                let wav = Recipe::new(preset).wav(id).unwrap();
                let source = rodio::Decoder::new(Cursor::new(wav.clone())).unwrap();
                let (mix, mut samples) =
                    mixer(NonZero::new(2).unwrap(), NonZero::new(48_000).unwrap());
                let player = audition(&mix, source);
                for &pair in wav[44..].as_chunks::<2>().0 {
                    let mono = f32::from(i16::from_le_bytes(pair)) / 32_768.;
                    assert_eq!(samples.next(), Some(mono));
                    assert_eq!(samples.next(), Some(mono));
                }
                // Keep the stream alive through 100 ms of device buffering.
                assert!(samples.by_ref().take(9_600).all(|v| v == 0.));
                assert!(!player.empty());
                assert!(samples.by_ref().take(9_600).all(|v| v == 0.));
                assert!(player.empty());
            }
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "requires scripts/check-audio-output.py --sfx"]
    fn isolated_sound_effect_output() {
        assert_eq!(
            std::env::var("BLOCKLOOM_TEST_SINK").as_deref(),
            Ok("blockloom-test-output"),
            "Private sink missing: run scripts/check-audio-output.py --sfx"
        );
        let root = std::path::PathBuf::from(std::env::var_os("HOME").unwrap()).join("sfx");
        std::fs::create_dir(&root).unwrap();
        for preset in [Preset::Pickup, Preset::Landing] {
            for id in 1..=VARIANTS {
                let wav = Recipe::new(preset).wav(id).unwrap();
                std::fs::write(root.join(format!("{preset:?}-{id}.wav")), &wav).unwrap();
                let clip = rodio::Decoder::new(Cursor::new(wav)).unwrap();
                let (_cancel, stop) = std::sync::mpsc::channel();
                super::play(clip, stop).unwrap();
            }
        }
    }

    #[test]
    fn preview_opens_a_real_wav_but_rejects_broken_or_unlisted_audio() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("jump.wav");
        let mut bytes = b"RIFF\x28\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data\x04\0\0\0".to_vec();
        bytes.extend([0, 0, 0, 64]);
        std::fs::write(&file, &bytes).unwrap();
        let samples: Vec<_> = decode(dir.path(), "jump.wav").unwrap().collect();
        assert_eq!(samples.len(), 2);
        assert!((samples[1] - 0.5).abs() < 0.001);
        std::fs::write(&file, b"broken").unwrap();
        assert!(decode(dir.path(), "jump.wav").is_err());
        assert!(decode(dir.path(), "../jump.wav").is_err());
        std::fs::write(dir.path().join("other.txt"), bytes).unwrap();
        assert!(decode(dir.path(), "other.txt").is_err());
    }
}
