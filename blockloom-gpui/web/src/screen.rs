//! The web player's `shake camera`, letterbox bars and screen fade, stepped
//! on the drawn-frame clock the way desktop's `step_cutscene` steps them.

use blockloom_core::cinematic::normalize_fade;
use blockloom_core::vm::Effect;
use blockloom_core::wind::gradient_noise;

pub struct Screen {
    trauma: f32,
    letterbox: bool,
    bar: f32,
    fade: String,
    fade_alpha: f32,
    clock: f32,
    shown: bool,
}

impl Default for Screen {
    fn default() -> Self {
        Self {
            trauma: 0.,
            letterbox: false,
            bar: 0.,
            fade: "none".to_string(),
            fade_alpha: 0.,
            clock: 0.,
            shown: false,
        }
    }
}

impl Screen {
    /// Takes the screen blocks; any other effect is left for the caller.
    pub fn apply(&mut self, effect: &Effect) -> bool {
        match effect {
            Effect::CameraShake { amount } => {
                if amount.is_finite() {
                    self.trauma = (self.trauma + amount.clamp(0., 1.)).min(1.);
                }
            }
            Effect::SetLetterbox { on } => {
                if on.is_finite() {
                    self.letterbox = *on != 0.;
                }
            }
            Effect::FadeScreen { color } => self.fade = normalize_fade(color),
            _ => return false,
        }
        true
    }

    /// Settles the trauma and eases the bars and the wash toward their
    /// targets at desktop's rates. Runs paused and in a hitstop, as desktop
    /// steps these on the real clock.
    pub fn step(&mut self, dt: f32) {
        let dt = dt.max(0.);
        self.clock += dt;
        self.trauma = (self.trauma - dt * 0.9).max(0.);
        let bars = if self.letterbox { 1. } else { -1. };
        self.bar = (self.bar + dt * 5. * bars).clamp(0., 1.);
        let wash = if self.fade == "none" { -1. } else { 1. };
        self.fade_alpha = (self.fade_alpha + dt * 4. * wash).clamp(0., 1.);
    }

    /// The trauma shake: three noise lanes for the offset and three for the
    /// spin, by the square of the trauma, as desktop's `shake_camera`. The
    /// offset is in the camera's own axes.
    pub fn shake(&self) -> ([f32; 3], [f32; 3]) {
        if self.trauma <= 0.001 {
            return ([0.; 3], [0.; 3]);
        }
        let kick = self.trauma * self.trauma;
        let lane = |i: u32| gradient_noise(0xC1E4, i, self.clock * 9.);
        (
            [lane(0), lane(1), lane(2)].map(|n| n * 0.45 * kick),
            [lane(3), lane(4), lane(5)].map(|n| n * 0.08 * kick),
        )
    }

    /// `[bar, wash alpha, white, x, y, z, spin x, y, z]` while anything
    /// shows, once more as all zeros when it clears, and `None` after. The
    /// bar is 0..1 of desktop's 10% band; 2D sends no shake, which the view
    /// already carries.
    pub fn snapshot(&mut self, three_d: bool) -> Option<[f32; 9]> {
        let (offset, spin) = if three_d {
            self.shake()
        } else {
            ([0.; 3], [0.; 3])
        };
        let showing = self.bar > 0.
            || self.fade_alpha > 0.
            || offset.iter().chain(&spin).any(|n| *n != 0.);
        if !showing && !std::mem::replace(&mut self.shown, false) {
            return None;
        }
        self.shown = showing;
        let white = if self.fade == "white" { 1. } else { 0. };
        Some([
            self.bar,
            self.fade_alpha,
            white,
            offset[0],
            offset[1],
            offset[2],
            spin[0],
            spin[1],
            spin[2],
        ])
    }
}
