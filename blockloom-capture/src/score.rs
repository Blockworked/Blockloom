//! Holds a result against shots that nothing was made from: how much of what
//! they saw is there, how far off it is, and whether anything stands where
//! they saw nothing.

use crate::draw::{NOTHING, draw, plain};
use crate::spec::Region;
use crate::view::View;
use crate::work::Piece;
use glam::{DVec2, DVec3, Vec3};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Score {
    pub id: String,
    /// How many spots its depth says something about. With none, only its
    /// colors were compared.
    pub spots: u32,
    /// Share of what the shot saw that something was made of.
    pub there: f32,
    /// How far off that is, for half of it and for nine in ten, in metres.
    pub half: f32,
    pub most: f32,
    /// Share that is there within three cells.
    pub right: f32,
    /// Share where something stands in air the shot looked through.
    pub false_solid: f32,
    /// Share of what the shot saw that is its author's word here. Nothing
    /// above counts it, for nobody claimed to have seen it.
    pub word: f32,
    /// How far off half of that is, in metres.
    pub word_half: f32,
    /// How close the colors are, in decibels, where it was seen. 0 is no
    /// photo.
    pub color: f32,
    /// The same if every pixel were the photo's own middle color.
    pub blank: f32,
}

/// Every triangle of pieces that are in the scene, and whose it is.
pub fn all(pieces: &[Piece]) -> (Vec<[Vec3; 3]>, Vec<(u32, u32)>) {
    let (mut triangles, mut of) = (Vec::new(), Vec::new());
    for (n, piece) in pieces.iter().enumerate().filter(|(_, p)| !p.skip) {
        for t in 0..piece.model.triangles.len() {
            triangles.push(piece.model.corners(t));
            of.push((n as u32, t as u32));
        }
    }
    (triangles, of)
}

/// The color a piece has at a spot of one of its triangles.
pub fn color(piece: &Piece, t: usize, [u, v]: [f32; 2]) -> [f32; 3] {
    if let Some(rgb) = paint(&piece.paint) {
        return rgb;
    }
    let [w, h] = piece.texture.size;
    if piece.texture.rgb.is_empty() {
        return [150.0; 3];
    }
    let [a, b, c] = piece.model.triangles[t].map(|i| piece.model.uvs[i as usize]);
    let at = a + (b - a) * u + (c - a) * v;
    let x = ((at.x * w as f32) as u32).min(w - 1);
    let y = ((at.y * h as f32) as u32).min(h - 1);
    piece.texture.rgb[(y * w + x) as usize].map(f32::from)
}

/// `#RRGGBB` as numbers from 0 to 255.
pub fn paint(text: &str) -> Option<[f32; 3]> {
    let hex = text.strip_prefix('#').filter(|h| h.len() == 6)?;
    let v = u32::from_str_radix(hex, 16).ok()?;
    Some([(v >> 16) as f32, ((v >> 8) & 255) as f32, (v & 255) as f32])
}

/// Holds a shot against the pieces, as far as the part that was worked on
/// goes.
pub fn score(view: &View, pieces: &[Piece], cell: f32, part: &Region) -> Score {
    let (triangles, of) = all(pieces);
    let mut out = Score {
        id: view.id.clone(),
        ..Score::default()
    };
    if let Some(depth) = &view.depth
        && view.deep.kind == crate::camera::LensKind::Flat
    {
        let lens = plain(&view.deep);
        let canvas = draw(&lens, &view.pose, &triangles, false);
        let (mut offs, mut words) = (vec![], vec![]);
        let (mut seen, mut right, mut wrong) = (0u32, 0u32, 0u32);
        for y in 0..lens.size[1] {
            for x in 0..lens.size[0] {
                // The same way through a lens that bends and one that doesn't.
                let px = DVec2::new(f64::from(x) + 0.5, f64::from(y) + 0.5);
                let Some(bent) = lens.ray(px).and_then(|r| view.deep.see(r)) else {
                    continue;
                };
                let Some((truth, jump)) = depth.around(bent) else {
                    continue;
                };
                if jump > truth * 0.1 {
                    continue;
                }
                let spot = lens.ray(px).map(|r| view.pose.out(r * f64::from(truth)));
                let inside = |p: DVec3| (0..3).all(|a| p[a] > part.lo[a] && p[a] < part.hi[a]);
                if !spot.is_some_and(inside) {
                    continue;
                }
                seen += 1;
                let n = (y * lens.size[0] + x) as usize;
                let made = canvas.deep[n];
                if made == 0.0 {
                    continue;
                }
                let (p, t) = of[canvas.which[n] as usize];
                let slack = 3.0 * (cell + view.doubt(truth.into()) as f32);
                let off = (made - truth).abs();
                if pieces[p as usize].model.authored[t as usize] {
                    words.push(off);
                    continue;
                }
                offs.push(off);
                right += u32::from(off < slack);
                wrong += u32::from(made < truth - slack);
            }
        }
        let claimed = seen - words.len() as u32;
        let share = |n: usize| n as f32 / claimed.max(1) as f32;
        let at = |all: &mut Vec<f32>, q: f32| {
            all.sort_by(f32::total_cmp);
            let n = ((all.len().max(1) - 1) as f32 * q) as usize;
            all.get(n).copied().unwrap_or(0.0)
        };
        out.spots = seen;
        out.there = share(offs.len());
        (out.right, out.false_solid) = (share(right as usize), share(wrong as usize));
        (out.half, out.most) = (at(&mut offs, 0.5), at(&mut offs, 0.9));
        out.word = words.len() as f32 / seen.max(1) as f32;
        out.word_half = at(&mut words, 0.5);
    }
    if let Some(photo) = &view.photo {
        let lens = plain(&view.lens.sized(view.lens.size.map(|v| (v / 2).max(1))));
        let canvas = draw(&lens, &view.pose, &triangles, false);
        let mut pairs: Vec<([f32; 3], [f32; 3])> = Vec::new();
        for y in 0..lens.size[1] {
            for x in 0..lens.size[0] {
                let n = (y * lens.size[0] + x) as usize;
                if canvas.which[n] == NOTHING {
                    continue;
                }
                let (p, t) = of[canvas.which[n] as usize];
                let piece = &pieces[p as usize];
                if piece.model.authored[t as usize] {
                    continue;
                }
                let px = DVec2::new(f64::from(x) + 0.5, f64::from(y) + 0.5);
                let bent = lens.ray(px).and_then(|r| view.lens.see(r));
                let Some(bent) = bent.filter(|b| view.lens.holds(*b)) else {
                    continue;
                };
                pairs.push((color(piece, t as usize, canvas.part[n]), photo.near(bent)));
            }
        }
        if pairs.len() > 100 {
            let count = pairs.len() as f32;
            let mean = |second: bool| {
                let mut sum = [0.0f32; 3];
                for (a, b) in &pairs {
                    let c = if second { b } else { a };
                    for k in 0..3 {
                        sum[k] += c[k] / count;
                    }
                }
                sum
            };
            let (made, truth) = (mean(false), mean(true));
            // One shutter was open longer than another. That is no fault.
            let gain = [0, 1, 2].map(|k| truth[k] / made[k].max(1.0));
            let error = |of: &dyn Fn(&[f32; 3]) -> [f32; 3]| {
                let sum: f32 = pairs
                    .iter()
                    .map(|(m, t)| {
                        let m = of(m);
                        (0..3).map(|k| (m[k] - t[k]).powi(2)).sum::<f32>() / 3.0
                    })
                    .sum();
                10.0 * (255.0f32 * 255.0 / (sum / count).max(1e-3)).log10()
            };
            out.color = error(&|m| [0, 1, 2].map(|k| m[k] * gain[k]));
            out.blank = error(&|_| truth);
        }
    }
    out
}
