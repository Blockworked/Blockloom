//! Lightning in 2D, as desktop's `lightning` systems run it: `strike
//! lightning` and the storm's own strikes flash the background towards the
//! flash's color, and each strike's thunder is heard once the sound has had
//! time to arrive from it. The storm steps on the fixed tick, so one seed
//! throws the same storm however the frames fall; strikes play out on the
//! drawn frames, as desktop's do.

use blockloom_core::lightning::{Lightning, SPEED_OF_SOUND, StormDirector, thunder_wav};
use blockloom_core::scene::PIXELS_PER_METRE;

struct Strike {
    at: [f32; 2],
    /// Seconds since it struck.
    since: f32,
    /// Seconds until its thunder is heard, once worked out.
    thunder: Option<f32>,
    heard: bool,
}

#[derive(Default)]
pub struct Storm {
    director: StormDirector,
    /// `set lightning storm` this run: strikes a minute, over the world's.
    rate: Option<f32>,
    /// Strikes from blocks and the storm, for the next frame to carry out.
    queued: Vec<[f32; 3]>,
    strikes: Vec<Strike>,
    /// The flash the page last got, so it hears once when it ends.
    shown: bool,
    level: f32,
    /// The seed whose thunder the page has, and whether it needs it.
    sound: Option<u32>,
    sound_wanted: bool,
}

impl Storm {
    /// `strike lightning` and `set lightning storm`. Desktop takes both
    /// paused too: the strike waits for the world to run again.
    pub fn strike(&mut self, at: [f32; 3]) {
        if at.iter().all(|v| v.is_finite()) {
            self.queued.push(at);
        }
    }

    pub fn set_rate(&mut self, rate: f32) {
        if rate.is_finite() {
            self.rate = Some(rate.clamp(0., 600.));
        }
    }

    /// A new scene starts the run's storm rate over, as desktop forgets
    /// `StormRun` when it rebuilds the world.
    pub fn enter_scene(&mut self) {
        self.rate = None;
    }

    /// One fixed tick of the running world's storm.
    pub fn direct(&mut self, lightning: &Lightning, dt: f32) {
        let rate = self
            .rate
            .unwrap_or(if lightning.storm { lightning.rate } else { 0. });
        self.queued.extend(self.director.step(lightning, rate, dt));
    }

    /// Carries the queued strikes out and plays the flash `dt` seconds on,
    /// 0 while paused. `camera` is the 2D camera's centre in pixels. Gives
    /// the gain of each thunder heard this frame, before the mixer's master
    /// and effects volumes.
    pub fn step(&mut self, lightning: &Lightning, dt: f32, camera: [f32; 2]) -> Vec<f32> {
        let distance = |at: [f32; 2]| (camera[0] - at[0]).hypot(camera[1] - at[1]);
        for [x, y, _] in self.queued.drain(..) {
            let at = [x, y];
            self.strikes.push(Strike {
                at,
                since: 0.,
                thunder: lightning
                    .thunder
                    .then(|| distance(at) / PIXELS_PER_METRE / SPEED_OF_SOUND),
                heard: false,
            });
        }
        let mut level = 0f32;
        let mut heard = Vec::new();
        self.strikes.retain_mut(|strike| {
            strike.since += dt;
            level = level.max(lightning.flash(strike.since));
            if let Some(delay) = strike.thunder
                && !strike.heard
                && strike.since >= delay
            {
                strike.heard = true;
                // Far thunder is quieter, but never silent.
                let fade = 1. / (1. + distance(strike.at) / 1500.);
                heard.push((lightning.thunder_volume / 100. * fade).max(0.));
            }
            let flashing = strike.since < lightning.decay * 1.5;
            let waiting = strike.thunder.is_some() && !strike.heard;
            flashing || waiting
        });
        self.level = level;
        if !heard.is_empty() && self.sound != Some(lightning.seed) {
            self.sound = Some(lightning.seed);
            self.sound_wanted = true;
        }
        heard
    }

    /// The flash as JSON `[level, pulse, color]` while it lasts, once more
    /// as 0 when it ends, and nothing otherwise.
    pub fn snapshot(&mut self, lightning: &Lightning) -> Option<String> {
        if self.level <= 0. && !self.shown {
            return None;
        }
        self.shown = self.level > 0.;
        serde_json::to_string(&(self.level, lightning.sky_pulse, &lightning.color)).ok()
    }

    /// The built-in thunder as mono 16-bit samples at 22050 a second, once
    /// for each seed the page has not heard yet.
    pub fn take_sound(&mut self) -> Option<Vec<i16>> {
        if !std::mem::take(&mut self.sound_wanted) {
            return None;
        }
        let wav = thunder_wav(self.sound?);
        Some(
            wav.get(44..)?
                .chunks_exact(2)
                .map(|b| i16::from_le_bytes([b[0], b[1]]))
                .collect(),
        )
    }
}
