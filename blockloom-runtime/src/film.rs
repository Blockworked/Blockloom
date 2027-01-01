//! A run filmed frame by frame, as steadily on a slow machine as on a fast
//! one.
//!
//! With `BLOCKLOOM_FILM=<folder>` set, every frame stands for the same slice
//! of time, `1 / BLOCKLOOM_FILM_FPS` seconds (24 by default), and is saved as
//! a numbered picture. Nothing is skipped and nothing slips, whatever a
//! frame takes to draw. It stops after `BLOCKLOOM_FILM_SECONDS` of film (10
//! by default). `BLOCKLOOM_FILM_KEY` presses a letter on the first frame, and
//! `BLOCKLOOM_FILM_WARMUP` lets that many frames go by before it. The clock
//! stands still until then. `BLOCKLOOM_FILM_SIZE` is the picture, `1280x720`
//! by default.

use bevy::prelude::*;
use bevy::render::view::window::screenshot::{Screenshot, save_to_disk};
use bevy::time::TimeUpdateStrategy;
use bevy::window::PrimaryWindow;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Resource)]
pub struct Film {
    folder: PathBuf,
    frame: Duration,
    frames: u32,
    warmup: u32,
    size: [f32; 2],
    key: Option<KeyCode>,
    at: u32,
}

fn env<T: std::str::FromStr>(name: &str, otherwise: T) -> T {
    let set = std::env::var(name).ok().and_then(|v| v.parse().ok());
    set.unwrap_or(otherwise)
}

impl Film {
    pub fn from_env() -> Option<Film> {
        let folder = PathBuf::from(std::env::var_os("BLOCKLOOM_FILM")?);
        let fps = env("BLOCKLOOM_FILM_FPS", 24.0f64).clamp(1.0, 240.0);
        let seconds = env("BLOCKLOOM_FILM_SECONDS", 10.0f64).max(0.0);
        let size: String = env("BLOCKLOOM_FILM_SIZE", String::new());
        let key: String = env("BLOCKLOOM_FILM_KEY", String::new());
        let key = key.chars().next().map(|c| c.to_ascii_lowercase());
        Some(Film {
            folder,
            frame: Duration::from_secs_f64(1.0 / fps),
            frames: (seconds * fps).ceil() as u32,
            warmup: env("BLOCKLOOM_FILM_WARMUP", 30),
            size: pixels(&size).unwrap_or([1280.0, 720.0]),
            key: key.and_then(letter),
            at: 0,
        })
    }

    pub fn install(self, app: &mut App) {
        if let Err(why) = std::fs::create_dir_all(&self.folder) {
            error!("No film: {} can't be made: {why}", self.folder.display());
            return;
        }
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO))
            .insert_resource(self)
            .add_systems(Startup, frame)
            .add_systems(PreUpdate, press.after(bevy::input::InputSystems))
            .add_systems(Last, roll);
    }
}

/// `1280x720` as two lengths.
fn pixels(text: &str) -> Option<[f32; 2]> {
    let (wide, tall) = text.split_once('x')?;
    let size = [wide.trim().parse().ok()?, tall.trim().parse().ok()?];
    size.iter()
        .all(|v: &f32| (16.0..=8192.0).contains(v))
        .then_some(size)
}

fn frame(film: Res<Film>, mut windows: Query<&mut Window, With<PrimaryWindow>>) {
    for mut window in &mut windows {
        window.resolution.set_scale_factor_override(Some(1.0));
        window.resolution.set(film.size[0], film.size[1]);
    }
}

fn letter(c: char) -> Option<KeyCode> {
    use KeyCode::*;
    const LETTERS: [KeyCode; 26] = [
        KeyA, KeyB, KeyC, KeyD, KeyE, KeyF, KeyG, KeyH, KeyI, KeyJ, KeyK, KeyL, KeyM, KeyN, KeyO,
        KeyP, KeyQ, KeyR, KeyS, KeyT, KeyU, KeyV, KeyW, KeyX, KeyY, KeyZ,
    ];
    let index = (c as usize).checked_sub('a' as usize)?;
    LETTERS.get(index).copied()
}

fn press(film: Res<Film>, mut keys: ResMut<ButtonInput<KeyCode>>) {
    let Some(key) = film.key else { return };
    if film.at == film.warmup {
        keys.press(key);
    } else if film.at == film.warmup + 2 {
        keys.release(key);
    }
}

fn roll(
    mut film: ResMut<Film>,
    mut clock: ResMut<TimeUpdateStrategy>,
    mut commands: Commands,
    mut exit: MessageWriter<AppExit>,
) {
    film.at += 1;
    if film.at < film.warmup {
        return;
    }
    *clock = TimeUpdateStrategy::ManualDuration(film.frame);
    let shown = film.at - film.warmup;
    if shown < film.frames {
        let path = film.folder.join(format!("{shown:06}.png"));
        commands
            .spawn(Screenshot::primary_window())
            .observe(save_to_disk(path));
    } else if shown > film.frames + 8 {
        // The last pictures take a few frames to come back.
        exit.write(AppExit::Success);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_are_keys_and_nothing_else_is() {
        assert_eq!(letter('a'), Some(KeyCode::KeyA));
        assert_eq!(letter('t'), Some(KeyCode::KeyT));
        assert_eq!(letter('z'), Some(KeyCode::KeyZ));
        assert_eq!(letter('{'), None);
        assert_eq!(letter('A'), None);
    }

    #[test]
    fn a_size_is_two_sane_lengths() {
        assert_eq!(pixels("1920x1080"), Some([1920.0, 1080.0]));
        for wrong in ["", "1920", "0x0", "axb", "1920x-4"] {
            assert_eq!(pixels(wrong), None, "{wrong}");
        }
    }
}
