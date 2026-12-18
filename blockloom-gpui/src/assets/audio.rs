//! Keep stream setup, decoding and device teardown off the UI thread.
use super::{Assets, thumbnails::open_media};
use blockloom_core::assets::{AssetKind, kind_of};
use gpui::{Context, Task};
use rodio::{Decoder, DeviceSinkBuilder, Player};
use std::{
    fs::File,
    io::BufReader,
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

fn play(root: &Path, path: &str, stop: Receiver<()>) -> Result<(), &'static str> {
    let audio = decode(root, path)?;
    let mut device = DeviceSinkBuilder::open_default_sink()
        .map_err(|_| "No audio output available. Check the default sound device.")?;
    device.log_on_drop(false);
    if stop
        .try_recv()
        .is_err_and(|e| e == mpsc::TryRecvError::Empty)
    {
        let player = Player::connect_new(device.mixer());
        player.append(audio);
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
        let root = self.thumbnails.root().to_owned();
        let path = self.selected.clone();
        let (cancel, stop) = mpsc::channel();
        let (report, result) = async_channel::bounded(1);
        if std::thread::Builder::new()
            .name("asset-preview".into())
            .spawn(move || {
                let _ = report.try_send(play(&root, &path, stop));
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
    use super::decode;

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
