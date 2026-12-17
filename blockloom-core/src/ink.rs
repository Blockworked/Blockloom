//! Pen-and-ink surfaces (study 032): hatching anchored to the surface's UVs,
//! so strokes ride the mesh through animation and zoom.
//!
//! Strokes sit on a nested lattice in UV space. Level `j` draws lines at every
//! `1 / (density * 2^j)` along each hatch direction, so a denser level keeps
//! every line of the sparser one and only adds lines between them: getting
//! closer adds strokes at fixed anchors and never moves one (the nesting of
//! tonal art maps, Praun et al. 2001). Which level a pixel draws comes from
//! how far the UV lattice is squeezed on screen, so the gap between strokes
//! stays near [`InkLook::gap`] pixels, and each stroke's width is measured in
//! pixels too. Darker tones add hatch layers at other angles.
//!
//! [`coverage`] is the same math as the runtime's `ink_pbr.wesl`, kept here so
//! the study's oracles (phase lock, steady width and gap through a dolly, no
//! popping) run as plain tests.

use blockloom_schema_derive::Schema;
use serde::{Deserialize, Serialize};

/// Most tone layers, and most UV regions left uninked.
pub const MAX_LAYERS: usize = 4;
/// Most levels the lattice can add above its coarsest.
pub const MAX_LEVEL: f32 = 8.0;
/// Half the width, in levels, of the fade that brings a level's new strokes in.
pub const BAND: f32 = 0.1;

/// Where strokes are anchored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default, Schema)]
pub enum InkMode {
    /// To the surface's UVs, with pen width and stroke gap held in pixels.
    #[default]
    Anchored,
    /// To the UVs at one fixed density, so strokes grow and shrink with zoom.
    Plain,
    /// To the screen, so the surface slides under them.
    Screen,
}

/// A pen-and-ink look laid over a surface.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
#[serde(default)]
pub struct InkLook {
    /// Stroke color.
    pub ink: String,
    /// Color between strokes.
    pub paper: String,
    /// Stroke width in pixels.
    pub width: f32,
    /// Roughly how many pixels apart strokes sit, at any distance.
    pub gap: f32,
    /// Strokes per UV unit at the sparsest level. Closer views add levels.
    pub density: f32,
    /// One threshold per hatch layer, lightest first: a pixel darker than a
    /// threshold draws that layer. 1 to 4 of them, each 0 to 1.
    pub tones: Vec<f32>,
    /// Hatch angle of each layer in degrees, in the order of `tones`. Short
    /// lists repeat.
    pub angles: Vec<f32>,
    /// How much strokes waver along their length, 0 to 1.
    pub wobble: f32,
    /// Metres beyond which the ink fades out. 0 never fades.
    pub fade: f32,
    pub mode: InkMode,
    /// Model material or mesh names that keep their own look, such as a face.
    pub skip: Vec<String>,
    /// UV rectangles `[min u, min v, max u, max v]` left uninked, up to 4.
    pub skip_regions: Vec<[f32; 4]>,
}

impl Default for InkLook {
    fn default() -> Self {
        Self {
            ink: "#1C1A1A".to_string(),
            paper: "#F2EDE1".to_string(),
            width: 1.2,
            gap: 6.0,
            density: 16.0,
            tones: vec![0.75, 0.5, 0.25],
            angles: vec![45.0, -45.0, 0.0],
            wobble: 0.0,
            fade: 0.0,
            mode: InkMode::Anchored,
            skip: Vec::new(),
            skip_regions: Vec::new(),
        }
    }
}

fn finite_or(v: f32, fallback: f32) -> f32 {
    if v.is_finite() { v } else { fallback }
}

impl InkLook {
    /// Clamp every dial into its live range, in place.
    pub fn normalize(&mut self) {
        let base = Self::default();
        self.ink = self.ink.trim().to_string();
        self.paper = self.paper.trim().to_string();
        self.width = finite_or(self.width, base.width).clamp(0.25, 8.0);
        self.gap = finite_or(self.gap, base.gap).clamp(2.0, 64.0);
        self.density = finite_or(self.density, base.density).clamp(1.0, 4096.0);
        self.tones.retain(|t| t.is_finite());
        for t in &mut self.tones {
            *t = t.clamp(0.0, 1.0);
        }
        self.tones.sort_by(|a, b| b.total_cmp(a));
        self.tones.truncate(MAX_LAYERS);
        if self.tones.is_empty() {
            self.tones = base.tones;
        }
        self.angles.retain(|a| a.is_finite());
        for a in &mut self.angles {
            *a = a.rem_euclid(180.0);
        }
        self.angles.truncate(MAX_LAYERS);
        if self.angles.is_empty() {
            self.angles = base.angles;
        }
        self.wobble = finite_or(self.wobble, 0.0).clamp(0.0, 1.0);
        self.fade = finite_or(self.fade, 0.0).max(0.0);
        self.skip = self
            .skip
            .iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        self.skip_regions
            .retain(|r| r.iter().all(|v| v.is_finite()));
        for r in &mut self.skip_regions {
            *r = [
                r[0].min(r[2]),
                r[1].min(r[3]),
                r[0].max(r[2]),
                r[1].max(r[3]),
            ];
        }
        self.skip_regions.truncate(MAX_LAYERS);
    }

    /// Whether a model part by this material or mesh name keeps its own look.
    pub fn skips(&self, name: &str) -> bool {
        self.skip.iter().any(|s| s.eq_ignore_ascii_case(name))
    }

    /// The angle of layer `k` in radians.
    pub fn angle(&self, k: usize) -> f32 {
        if self.angles.is_empty() {
            return 0.0;
        }
        self.angles[k % self.angles.len()].to_radians()
    }
}

/// One pixel's view of the surface, as the fragment shader has it.
#[derive(Debug, Clone, Copy)]
pub struct Fragment {
    pub uv: [f32; 2],
    /// How far `uv` moves one pixel right and one pixel down.
    pub duv_dx: [f32; 2],
    pub duv_dy: [f32; 2],
    /// The pixel's own position on screen, for [`InkMode::Screen`].
    pub screen: [f32; 2],
    /// Lighting on a white surface times albedo brightness, 0 dark to 1 lit.
    pub tone: f32,
    /// Metres from the camera.
    pub distance: f32,
}

fn rotate(v: [f32; 2], angle: f32) -> [f32; 2] {
    let (s, c) = angle.sin_cos();
    [v[0] * c - v[1] * s, v[0] * s + v[1] * c]
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Ink on a line set: `x` is the line coordinate (lines at integers), `per_px`
/// how many lines it crosses per pixel, `width` the pen in pixels.
fn line(x: f32, per_px: f32, width: f32) -> f32 {
    let d = (x - x.round()).abs();
    (0.5 * width + 0.5 - d / per_px.max(1e-6)).clamp(0.0, 1.0)
}

/// Which lattice level a pixel draws, fractional: the level where strokes sit
/// `gap` pixels apart, given `per_px` lines per pixel at the sparsest level.
pub fn level(per_px: f32, gap: f32) -> f32 {
    (1.0 / (gap * per_px.max(1e-9)))
        .log2()
        .clamp(0.0, MAX_LEVEL)
}

/// How much one hatch layer at `angle` inks this pixel, 0 to 1.
pub fn layer(look: &InkLook, f: &Fragment, angle: f32, phase: f32) -> f32 {
    if look.mode == InkMode::Screen {
        let x = rotate(f.screen, -angle)[0] / look.gap + phase;
        return line(x, 1.0 / look.gap, look.width);
    }
    let along = |v: [f32; 2]| rotate(v, -angle);
    let u = along(f.uv);
    let wobble = look.wobble * 0.25 * (u[1] * look.density * 0.37).sin();
    let x0 = u[0] * look.density + wobble + phase;
    let gx = along(f.duv_dx)[0] * look.density;
    let gy = along(f.duv_dy)[0] * look.density;
    let per_px = (gx * gx + gy * gy).sqrt();
    if look.mode == InkMode::Plain {
        // A fixed share of the period, so pen width follows the zoom.
        let d = (x0 - x0.round()).abs();
        let half = 0.08 * look.width;
        return (0.5 + (half - d) / per_px.max(1e-6)).clamp(0.0, 1.0);
    }
    let j = level(per_px, look.gap);
    let lo = j.floor();
    let scale = lo.exp2();
    let x = x0 * scale;
    let per = per_px * scale;
    let kept = line(x, per, look.width);
    // The next level's strokes fall halfway between this level's.
    let fade = smoothstep(0.5 - BAND, 0.5 + BAND, j - lo);
    let added = line(x + 0.5, per, look.width) * fade;
    kept.max(added)
}

/// How much ink covers this pixel, 0 (paper) to 1.
pub fn coverage(look: &InkLook, f: &Fragment) -> f32 {
    let [u, v] = f.uv;
    if look
        .skip_regions
        .iter()
        .any(|r| u >= r[0] && u <= r[2] && v >= r[1] && v <= r[3])
    {
        return 0.0;
    }
    let mut paper = 1.0;
    for (k, threshold) in look.tones.iter().enumerate() {
        let dark = smoothstep(threshold + 0.05, threshold - 0.05, f.tone);
        if dark <= 0.0 {
            continue;
        }
        let phase = 0.37 * k as f32;
        paper *= 1.0 - layer(look, f, look.angle(k), phase) * dark;
    }
    let mut ink = 1.0 - paper;
    if look.fade > 0.0 {
        ink *= 1.0 - smoothstep(look.fade, look.fade * 1.5, f.distance);
    }
    ink
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A flat UV patch filling the screen: `px_per_uv` pixels per UV unit,
    /// turned by `turn`, shifted by `pan` pixels.
    fn view(px_per_uv: f32, turn: f32, pan: [f32; 2]) -> impl Fn([f32; 2], f32) -> Fragment {
        move |screen: [f32; 2], tone: f32| {
            let p = [screen[0] - pan[0], screen[1] - pan[1]];
            let uv = rotate([p[0] / px_per_uv, p[1] / px_per_uv], turn);
            Fragment {
                uv,
                duv_dx: rotate([1.0 / px_per_uv, 0.0], turn),
                duv_dy: rotate([0.0, 1.0 / px_per_uv], turn),
                screen,
                tone,
                distance: 3.0,
            }
        }
    }

    fn one_layer(mode: InkMode) -> InkLook {
        InkLook {
            tones: vec![0.5],
            angles: vec![0.0],
            mode,
            ..InkLook::default()
        }
    }

    /// Ink runs along a row of pixels: (stroke widths, gaps between them).
    fn runs(look: &InkLook, at: impl Fn([f32; 2], f32) -> Fragment) -> (Vec<f32>, Vec<f32>) {
        let mut widths = Vec::new();
        let mut centres = Vec::new();
        let (mut inked, mut weighted) = (0.0, 0.0);
        for x in 0..2000 {
            let c = coverage(look, &at([x as f32 + 0.5, 0.5], 0.0));
            if c > 0.0 {
                inked += c;
                weighted += c * x as f32;
            } else if inked > 0.0 {
                widths.push(inked);
                centres.push(weighted / inked);
                (inked, weighted) = (0.0, 0.0);
            }
        }
        let gaps = centres.windows(2).map(|w| w[1] - w[0]).collect();
        (widths, gaps)
    }

    fn median(mut v: Vec<f32>) -> f32 {
        v.sort_by(f32::total_cmp);
        v[v.len() / 2]
    }

    #[test]
    fn a_denser_level_keeps_every_stroke_of_the_sparser_one() {
        let look = one_layer(InkMode::Anchored);
        // On a sparse-level stroke, ink is full at both ends of a level.
        for per_px in [0.05, 0.026, 0.014, 0.0072] {
            let f = Fragment {
                uv: [3.0 / look.density, 0.2],
                duv_dx: [per_px / look.density, 0.0],
                duv_dy: [0.0, per_px / look.density],
                screen: [0.0; 2],
                tone: 0.0,
                distance: 1.0,
            };
            assert_eq!(coverage(&look, &f), 1.0, "at {per_px} lines a pixel");
        }
    }

    #[test]
    fn pen_width_and_gap_hold_from_one_and_a_half_to_six_metres() {
        // Four times farther squeezes the UVs four times: two whole levels.
        let look = one_layer(InkMode::Anchored);
        let near = runs(&look, view(900.0, 0.0, [0.0; 2]));
        let far = runs(&look, view(225.0, 0.0, [0.0; 2]));
        let within = |a: f32, b: f32| (a - b).abs() <= 0.15 * a;
        assert!(
            within(median(near.0.clone()), median(far.0.clone())),
            "{near:?} {far:?}"
        );
        assert!(
            within(median(near.1.clone()), median(far.1.clone())),
            "{near:?} {far:?}"
        );
        // Plain UV strokes do not: their gap grows fourfold.
        let plain = one_layer(InkMode::Plain);
        let near = median(runs(&plain, view(900.0, 0.0, [0.0; 2])).1);
        let far = median(runs(&plain, view(225.0, 0.0, [0.0; 2])).1);
        assert!(near / far > 3.5, "plain {near} {far}");
    }

    #[test]
    fn strokes_stay_on_the_surface_as_it_slides_and_only_screen_strokes_slip() {
        let look = one_layer(InkMode::Anchored);
        let screen = one_layer(InkMode::Screen);
        let still = view(600.0, 0.3, [0.0; 2]);
        let moved = view(600.0, 0.3, [37.25, -11.5]);
        let mut slips = (0, 0);
        for i in 0..400 {
            let p = [i as f32 * 1.7 % 300.0 + 50.0, i as f32 * 0.9 % 200.0 + 50.0];
            // The same surface point, wherever the pan put it on screen.
            let q = [p[0] + 37.25, p[1] - 11.5];
            let a = coverage(&look, &still(p, 0.0));
            let b = coverage(&look, &moved(q, 0.0));
            slips.0 += usize::from((a - b).abs() > 1e-3);
            let a = coverage(&screen, &still(p, 0.0));
            let b = coverage(&screen, &moved(q, 0.0));
            slips.1 += usize::from((a - b).abs() > 1e-3);
        }
        assert_eq!(slips.0, 0);
        assert!(slips.1 > 100, "screen strokes should slide: {}", slips.1);
    }

    #[test]
    fn a_dolly_never_pops_a_stroke() {
        // 240 frames from 1.5 m to 6 m: per frame, ink on any surface point
        // changes by at most a small step, never a whole stroke at once.
        let look = InkLook::default();
        let mut worst: f32 = 0.0;
        let points: Vec<[f32; 2]> = (0..500)
            .map(|i| [(i as f32 * 0.6180339) % 1.0, (i as f32 * 0.4142135) % 1.0])
            .collect();
        let at = |frame: usize, uv: [f32; 2]| {
            let distance = 1.5 * 4f32.powf(frame as f32 / 239.0);
            let per_uv = 900.0 * 1.5 / distance;
            Fragment {
                uv,
                duv_dx: [1.0 / per_uv, 0.0],
                duv_dy: [0.0, 1.0 / per_uv],
                screen: [0.0; 2],
                tone: 0.1,
                distance,
            }
        };
        for frame in 1..240 {
            for uv in &points {
                let step =
                    (coverage(&look, &at(frame, *uv)) - coverage(&look, &at(frame - 1, *uv))).abs();
                worst = worst.max(step);
            }
        }
        assert!(worst < 0.15, "a stroke popped: {worst}");
    }

    #[test]
    fn darker_tones_add_layers_and_regions_stay_clean() {
        let mut look = InkLook::default();
        let at = view(600.0, 0.0, [0.0; 2]);
        let ink_at = |look: &InkLook, tone: f32| {
            (0..300)
                .map(|i| {
                    coverage(
                        look,
                        &at([i as f32 * 1.3 + 0.5, i as f32 * 0.7 + 0.5], tone),
                    )
                })
                .sum::<f32>()
        };
        let (lit, mid, dark) = (ink_at(&look, 0.95), ink_at(&look, 0.6), ink_at(&look, 0.1));
        assert_eq!(lit, 0.0);
        assert!(mid > 0.0 && dark > mid, "{lit} {mid} {dark}");
        look.skip_regions = vec![[0.0, 0.0, 1.0, 1.0]];
        assert_eq!(ink_at(&look, 0.1), 0.0);
    }

    #[test]
    fn normalize_sorts_tones_and_clamps_dials() {
        let mut look = InkLook {
            width: f32::NAN,
            gap: 1000.0,
            tones: vec![0.2, 1.5, 0.6, 0.1, 0.9],
            angles: vec![],
            skip: vec!["  face ".into(), " ".into()],
            skip_regions: vec![[0.5, 0.5, 0.25, 0.75]],
            ..InkLook::default()
        };
        look.normalize();
        assert_eq!(look.width, 1.2);
        assert_eq!(look.gap, 64.0);
        assert_eq!(look.tones, vec![1.0, 0.9, 0.6, 0.2]);
        assert_eq!(look.angles, InkLook::default().angles);
        assert_eq!(look.skip, vec!["face".to_string()]);
        assert!(look.skips("FACE"));
        assert_eq!(look.skip_regions, vec![[0.25, 0.5, 0.5, 0.75]]);
    }
}
