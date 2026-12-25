//! Spread summit uplift along spurs, then cut the valleys back from their channels.
use super::{Keep, Landmarks, Rivers, blend, field, ramp, relief};

const N: usize = 513;
const GAP: f32 = 32.;
pub(super) struct Massifs {
    lift: Vec<f32>,
    land: Vec<f32>,
    fault: Vec<f32>,
}

impl Massifs {
    pub(super) fn new(seed: u32, foothills: bool, marks: &Landmarks) -> (Self, Rivers) {
        let mut coast = Vec::new();
        let mut fault = Vec::new();
        let mut lift = vec![0.; N * N];
        let mut drain = vec![0.; N * N];
        for (i, h) in lift.iter_mut().enumerate() {
            let x = ((i % N) as f32 - 256.) * GAP;
            let z = ((i / N) as f32 - 256.) * GAP;
            let (land, m) = relief(marks, seed, x, z);
            if foothills {
                coast.push(land);
                fault.push(m);
            }
            let away = x.hypot(z);
            let rain = field(seed ^ 9128, x, z, 718.);
            let ridge = 1. - field(seed ^ 3381, x, z, 290.).abs();
            let crest = 1. - field(seed ^ 982, x, z, 172.).abs();
            let strength = ramp(-0.3, 0.48, rain) * ramp(430., 1100., away);
            *h =
                m * m * (34. + m * (0.18 + 0.82 * strength) * (135. + 132. * ridge + 171. * crest));
        }
        // A summit supports its lower slopes, but water has the last word at the valley floor.
        if foothills {
            // Let lower spurs reach farther than the steep cirques near a summit.
            let mut skirt: Vec<_> = lift.iter().map(|h| h * 0.43).collect();
            spread(&mut skirt, 0.181);
            spread(&mut lift, 0.49);
            for (h, foot) in lift.iter_mut().zip(skirt) {
                let overlap = (32. - (*h - foot).abs()).max(0.).min(foot);
                *h = h.max(foot) + overlap * overlap / 128.;
            }
        } else {
            spread(&mut lift, 0.83);
        }
        let mut hills = Self {
            lift,
            land: coast,
            fault,
        };
        let rivers = Rivers::new(marks, seed, foothills.then_some(&hills));
        for (i, cell) in drain.iter_mut().enumerate() {
            let x = ((i % N) as f32 - 256.) * GAP;
            let z = ((i / N) as f32 - 256.) * GAP;
            let land = if foothills {
                hills.land[i]
            } else {
                relief(marks, seed, x, z).0
            };
            let (river, high, rise) = rivers.channel(x, z);
            *cell = if land < 0. || river < 18. {
                0.
            } else if high < 18. {
                f32::from(rise)
            } else if marks.clears(Keep::Peaks, x, z, 0.) {
                4.
            } else {
                600.
            };
        }
        for h in &mut drain {
            *h = -*h;
        }
        spread(&mut drain, if foothills { 0.805 } else { 1.46 });
        for (h, d) in hills.lift.iter_mut().zip(drain) {
            if foothills {
                // Shallow valley floors widen toward the mouth, steeper gullies stay uphill.
                let cap = -d * (0.64 + 0.36 * ramp(18., 354., -d));
                *h = h.min(cap);
            } else {
                *h = h.min(-d);
            }
        }
        (hills, rivers)
    }
    pub(super) fn at(&self, x: f32, z: f32) -> f32 {
        Self::sample(&self.lift, x, z)
    }
    pub(super) fn relief(&self, x: f32, z: f32) -> (f32, f32) {
        (
            Self::sample(&self.land, x, z),
            Self::sample(&self.fault, x, z),
        )
    }
    fn sample(values: &[f32], x: f32, z: f32) -> f32 {
        let ix = (x / GAP + 256.).clamp(0., 511.999);
        let iz = (z / GAP + 256.).clamp(0., 511.999);
        let k = iz as usize * N + ix as usize;
        let row = |i: usize| blend(values[i], values[i + 1], ix.fract());
        blend(row(k), row(k + N), iz.fract())
    }
}

// Include the 2:1 diagonals so a lone summit doesn't cast an octagonal footprint.
fn spread(a: &mut [f32], grade: f32) {
    let step = GAP * grade;
    for _ in 0..2 {
        for i in 0..a.len() {
            let x = i % N;
            let mut h = a[i];
            if x > 0 {
                h = h.max(a[i - 1] - step);
            }
            if i >= N {
                h = h.max(a[i - N] - step);
                for sign in [-1isize, 1] {
                    let at = |row: usize, n: isize| a[(i - row * N).wrapping_add_signed(sign * n)];
                    if x.wrapping_add_signed(sign) < N {
                        h = h.max(at(1, 1) - step * std::f32::consts::SQRT_2);
                        if i >= 2 * N {
                            h = h.max(at(2, 1) - step * 2.236068);
                        }
                        if x.wrapping_add_signed(2 * sign) < N {
                            h = h.max(at(1, 2) - step * 2.236068);
                        }
                    }
                }
            }
            a[i] = h;
        }
        a.reverse();
    }
}
