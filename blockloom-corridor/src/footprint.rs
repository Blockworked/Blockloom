//! What a corridor asks of the ground under it, for whoever makes the ground.
//! It only answers questions: carving, filling and painting are done by the
//! terrain or world generator that asks, in its own way.
//!
//! Every answer depends on the corridor and the place alone, so any piece of a
//! world can be made without its neighbours and still meet them.

use crate::track::Track;
use std::collections::BTreeSet;

/// How far a corridor reaches into the ground beside it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FootprintRule {
    /// Metres either side of the path that are the corridor's own, at the
    /// width it was drawn. `None` is as wide as its profile.
    pub half: Option<f64>,
    /// Metres past that over which its hold fades out.
    pub fade: f64,
    /// Metres above the path the ground should come to.
    pub height: f64,
}

impl Default for FootprintRule {
    fn default() -> Self {
        Self {
            half: None,
            fade: 4.0,
            height: 0.0,
        }
    }
}

/// How a corridor bears on one spot of ground.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Influence {
    /// Metres along the corridor.
    pub along: f64,
    /// Metres to the right of its path.
    pub right: f64,
    /// The height the ground should have here.
    pub height: f64,
    /// 1 under the corridor, down to 0 where it fades out.
    pub weight: f64,
    /// The way it runs here, over the ground.
    pub forward: [f64; 2],
}

/// One flat piece, seen from above.
#[derive(Debug, Clone)]
struct Piece {
    a: [f64; 2],
    b: [f64; 2],
    /// Along, height, half width and slope across, at each end.
    ends: [[f64; 4]; 2],
    lo: [f64; 2],
    hi: [f64; 2],
}

#[derive(Debug, Clone)]
pub struct Footprint {
    pieces: Vec<Piece>,
    fade: f64,
    lo: [f64; 2],
    hi: [f64; 2],
    /// Pieces by square, so a spot looks at the few near it.
    cells: std::collections::HashMap<[i32; 2], Vec<u32>>,
    cell: f64,
}

fn smooth(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl Footprint {
    /// `place` takes a point from the corridor's own frame to the world.
    pub fn new(track: &Track, rule: FootprintRule, place: impl Fn([f64; 3]) -> [f64; 3]) -> Self {
        let (lo, hi) = track.section();
        let half = rule.half.unwrap_or(lo[0].abs().max(hi[0].abs())).max(0.0);
        let fade = rule.fade.max(0.0);
        let pieces: Vec<Piece> = track
            .each_piece()
            .map(|(a, b)| {
                let end = |p: &crate::track::Pose| {
                    let up = place(p.beside(0.0, rule.height).to_array());
                    let side = place(p.beside(1.0, rule.height).to_array());
                    let (dx, dz) = (side[0] - up[0], side[2] - up[2]);
                    let flat = libm::hypot(dx, dz);
                    // One metre across the profile covers `flat` metres of ground.
                    (
                        [up[0], up[2]],
                        [
                            p.along,
                            up[1],
                            half * p.width * flat,
                            (side[1] - up[1]) / flat.max(1e-6),
                        ],
                    )
                };
                let ((a, first), (b, last)) = (end(&a), end(&b));
                let out = first[2].max(last[2]) + fade;
                Piece {
                    a,
                    b,
                    ends: [first, last],
                    lo: [a[0].min(b[0]) - out, a[1].min(b[1]) - out],
                    hi: [a[0].max(b[0]) + out, a[1].max(b[1]) + out],
                }
            })
            .collect();
        let mut out = Self {
            fade,
            lo: [f64::INFINITY; 2],
            hi: [f64::NEG_INFINITY; 2],
            cells: Default::default(),
            cell: 16.0,
            pieces,
        };
        let mut widest = 0.0f64;
        for p in &out.pieces {
            for a in 0..2 {
                out.lo[a] = out.lo[a].min(p.lo[a]);
                out.hi[a] = out.hi[a].max(p.hi[a]);
                widest = widest.max(p.hi[a] - p.lo[a]);
            }
        }
        out.cell = widest.max(1.0);
        for (i, p) in out.pieces.iter().enumerate() {
            for cell in squares(p.lo, p.hi, out.cell) {
                out.cells.entry(cell).or_default().push(i as u32);
            }
        }
        out
    }

    /// The ground it bears on, as `(x, z)` corners.
    pub fn bounds(&self) -> ([f64; 2], [f64; 2]) {
        (self.lo, self.hi)
    }

    /// Every way the corridor bears on a spot, lowest first: two where it
    /// passes over itself. The hold of one pass is that of its nearest piece.
    pub fn at(&self, x: f64, z: f64) -> Vec<Influence> {
        let cell = [
            (x / self.cell).floor() as i32,
            (z / self.cell).floor() as i32,
        ];
        let Some(near) = self.cells.get(&cell) else {
            return Vec::new();
        };
        // Pieces come in order along the corridor, so one pass is one run.
        let mut runs: Vec<(u32, f64, Influence)> = Vec::new();
        for &i in near {
            let p = &self.pieces[i as usize];
            if x < p.lo[0] || x > p.hi[0] || z < p.lo[1] || z > p.hi[1] {
                continue;
            }
            let d = [p.b[0] - p.a[0], p.b[1] - p.a[1]];
            let long = d[0] * d[0] + d[1] * d[1];
            if long < 1e-12 {
                continue;
            }
            let off = [x - p.a[0], z - p.a[1]];
            let t = ((off[0] * d[0] + off[1] * d[1]) / long).clamp(0.0, 1.0);
            let gap = libm::hypot(off[0] - d[0] * t, off[1] - d[1] * t);
            let mix = |k: usize| p.ends[0][k] * (1.0 - t) + p.ends[1][k] * t;
            let half = mix(2);
            if gap > half + self.fade {
                continue;
            }
            let side = if d[0] * off[1] - d[1] * off[0] >= 0.0 {
                gap
            } else {
                -gap
            };
            let weight = if gap <= half {
                1.0
            } else {
                1.0 - smooth((gap - half) / self.fade)
            };
            let long = long.sqrt();
            let found = Influence {
                along: mix(0),
                right: side,
                height: mix(1) + mix(3) * side.clamp(-half, half),
                weight,
                forward: [d[0] / long, d[1] / long],
            };
            match runs.last_mut() {
                Some((last, best, kept)) if *last + 1 == i => {
                    *last = i;
                    if gap < *best {
                        (*best, *kept) = (gap, found);
                    }
                }
                _ => runs.push((i, gap, found)),
            }
        }
        let mut out: Vec<Influence> = runs
            .into_iter()
            .map(|(_, _, found)| found)
            .filter(|found| found.weight > 0.0)
            .collect();
        out.sort_by(|a, b| a.height.total_cmp(&b.height));
        out
    }

    /// The squares of a world cut every `size` metres that it touches.
    pub fn tiles(&self, size: f64) -> BTreeSet<[i32; 2]> {
        self.pieces
            .iter()
            .flat_map(|p| squares(p.lo, p.hi, size))
            .collect()
    }

    /// The squares to make again when a corridor changes from `was` to `now`.
    /// Where it was counts as much as where it is.
    pub fn changed(was: Option<&Self>, now: Option<&Self>, size: f64) -> BTreeSet<[i32; 2]> {
        was.into_iter()
            .chain(now)
            .flat_map(|f| f.tiles(size))
            .collect()
    }
}

fn squares(lo: [f64; 2], hi: [f64; 2], size: f64) -> Vec<[i32; 2]> {
    let at = |v: f64| (v / size).floor() as i32;
    (at(lo[1])..=at(hi[1]))
        .flat_map(|z| (at(lo[0])..=at(hi[0])).map(move |x| [x, z]))
        .collect()
}
