//! Desktop's 2D rain, snow and leaves over the view: core's stateless motes
//! from the weather blend and the wind, laid out as desktop's UI nodes are.
use blockloom_core::director::WeatherValues;
use blockloom_core::weather2d::{MoteKind, count, leaf_intensity, mote};

#[derive(Default)]
pub(super) struct Motes {
    /// Seconds of drawn frames, paused or not, as desktop's real clock.
    clock: f32,
    /// Seven floats a mote: kind (0 rain, 1 snow, 2 leaf, 3 splash), left
    /// and top as screen fractions, width and height in pixels, clockwise
    /// radians and alpha.
    list: Vec<f32>,
    shown: bool,
}

impl Motes {
    pub fn step(&mut self, real: f32, now: &WeatherValues, wind_x: f32) {
        self.clock += real.max(0.);
        self.list.clear();
        let time = self.clock;
        // Leaves only blow in the rain-free air.
        let leaf = leaf_intensity(now.wind_speed) * (1. - now.precipitation.clamp(0., 1.));
        for (kind, intensity) in [
            (MoteKind::Rain, now.precipitation),
            (MoteKind::Snow, now.snow),
            (MoteKind::Leaf, leaf),
        ] {
            for i in 0..count(intensity) {
                let m = mote(kind, i, time, wind_x);
                let [code, width, height, turn, alpha] = match (kind, m.splash) {
                    (_, Some(ring)) => {
                        let w = 6. + 14. * ring;
                        [3., w, w * 0.3, 0., m.alpha * 0.6]
                    }
                    (MoteKind::Rain, None) => {
                        [0., 1.5, m.size, -(wind_x * 0.1).clamp(-0.6, 0.6), m.alpha]
                    }
                    (MoteKind::Snow, None) => [1., m.size, m.size, 0., m.alpha],
                    (MoteKind::Leaf, None) => {
                        [2., m.size, m.size * 0.6, time * 2. + i as f32, m.alpha]
                    }
                };
                self.list
                    .extend([code, m.x, m.y, width, height, turn, alpha]);
            }
        }
    }

    /// This frame's motes, then once an empty list when they stop.
    pub fn snapshot(&mut self) -> Option<Vec<f32>> {
        if self.list.is_empty() {
            return std::mem::take(&mut self.shown).then(Vec::new);
        }
        self.shown = true;
        Some(self.list.clone())
    }
}
