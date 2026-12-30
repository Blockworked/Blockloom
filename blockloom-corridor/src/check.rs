//! Whether rings make a surface that can be used: no ring runs into the next
//! one, and no far part of the corridor runs into another.

use crate::compile::{Ring, Trouble, TroubleKind};
use crate::profile::Line;
use glam::DVec3;
use std::collections::HashMap;

/// Every line moves on by at least this share of what the middle does.
const LEAST_STEP: f64 = 0.02;
/// Turning less than this in all, a path can't come back to itself.
const RETURNS: f64 = 2.6;
const MOST_PAIRS: usize = 20_000_000;

pub(crate) struct Reach {
    pub lo: [f64; 2],
    pub hi: [f64; 2],
}

/// The box around the whole cross-section at one width.
pub(crate) fn reach(lines: &[Line], width: f64) -> Reach {
    let mut out = Reach {
        lo: [f64::INFINITY; 2],
        hi: [f64::NEG_INFINITY; 2],
    };
    for line in lines {
        for i in 0..line.points.len() {
            let p = line.point(i, width);
            for a in 0..2 {
                out.lo[a] = out.lo[a].min(p[a]);
                out.hi[a] = out.hi[a].max(p[a]);
            }
        }
    }
    out
}

/// How far the cross-section reaches from the path at one width.
pub(crate) fn radius(lines: &[Line], width: f64) -> f64 {
    lines
        .iter()
        .flat_map(|line| (0..line.points.len()).map(move |i| line.point(i, width)))
        .map(|p| libm::hypot(p[0], p[1]))
        .fold(0.0, f64::max)
}

pub(crate) fn rings(rings: &[Ring], lines: &[Line]) -> Result<(), Trouble> {
    for pair in rings.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        let chord = b.place - a.place;
        let long = chord.length();
        let along = chord / long;
        for line in lines {
            for i in 0..line.points.len() {
                let step = b.point(line, i) - a.point(line, i);
                if step.dot(along) >= LEAST_STEP * long {
                    continue;
                }
                let side = if line.point(i, a.width)[0].abs() >= line.point(i, a.width)[1].abs() {
                    "narrower"
                } else {
                    "lower"
                };
                return Err(Trouble::new(
                    TroubleKind::Tight,
                    format!(
                        "The bend at {:.1} m is too tight for how far the profile reaches: open the bend up, or make the profile {side}",
                        a.along
                    ),
                )
                .place(a));
            }
        }
    }
    Ok(())
}

/// A straight box round the cross-section between two rings.
struct Block {
    middle: DVec3,
    axes: [DVec3; 3],
    half: DVec3,
}

impl Block {
    fn new(a: &Ring, b: &Ring, lines: &[Line]) -> Block {
        let (from, to) = (reach(lines, a.width), reach(lines, b.width));
        let lo = [from.lo[0].min(to.lo[0]), from.lo[1].min(to.lo[1])];
        let hi = [from.hi[0].max(to.hi[0]), from.hi[1].max(to.hi[1])];
        let chord = b.place - a.place;
        let long = chord.length();
        let forward = chord / long;
        let right = a.frame.right + b.frame.right;
        let right = right - forward * right.dot(forward);
        let right = right / right.length().max(1e-12);
        let up = right.cross(forward);
        // A little small, so neighbours that only touch are apart.
        let half = DVec3::new((hi[0] - lo[0]) * 0.5, (hi[1] - lo[1]) * 0.5, long * 0.5) * 0.98;
        Block {
            middle: (a.place + b.place) * 0.5
                + right * ((lo[0] + hi[0]) * 0.5)
                + up * ((lo[1] + hi[1]) * 0.5),
            axes: [right, up, forward],
            half,
        }
    }

    fn spread(&self) -> DVec3 {
        (self.axes[0] * self.half.x).abs()
            + (self.axes[1] * self.half.y).abs()
            + (self.axes[2] * self.half.z).abs()
    }

    /// The separating axis test between two turned boxes.
    fn overlaps(&self, other: &Block) -> bool {
        let gap = other.middle - self.middle;
        let apart = |axis: DVec3| {
            if axis.length_squared() < 1e-12 {
                return false;
            }
            let span = |b: &Block| {
                (0..3)
                    .map(|i| b.half[i] * b.axes[i].dot(axis).abs())
                    .sum::<f64>()
            };
            gap.dot(axis).abs() > span(self) + span(other)
        };
        !(self.axes.iter().chain(&other.axes).any(|a| apart(*a))
            || self
                .axes
                .iter()
                .any(|a| other.axes.iter().any(|b| apart(a.cross(*b)))))
    }
}

/// Finds a part of the corridor that runs through another part of it. Boxes
/// stand in for the shape, so something that only just misses is refused too.
pub(crate) fn crossings(rings: &[Ring], lines: &[Line], closed: bool) -> Result<(), Trouble> {
    let n = rings.len() - 1;
    let mut turned = vec![0.0f64; n + 1];
    for i in 1..=n {
        let (a, b) = (rings[i - 1].frame.forward, rings[i].frame.forward);
        turned[i] = turned[i - 1] + libm::atan2(a.cross(b).length(), a.dot(b));
    }
    if turned[n] < RETURNS {
        return Ok(());
    }
    let blocks: Vec<Block> = (0..n)
        .map(|i| Block::new(&rings[i], &rings[i + 1], lines))
        .collect();
    let widest = blocks
        .iter()
        .map(|b| b.spread().max_element())
        .fold(0.0, f64::max);
    let cell = (widest * 2.0).max(0.1);
    let key = |v: f64| (v / cell).floor() as i64;
    let mut cells: HashMap<[i64; 3], Vec<usize>> = HashMap::new();
    let (length, all) = (rings[n].along, turned[n]);
    let widths = rings.iter().map(|r| r.width).fold(0.0, f64::max);
    let span = {
        let r = reach(lines, widths);
        (r.hi[0] - r.lo[0]).max(r.hi[1] - r.lo[1])
    };
    let mut pairs = 0usize;
    for (i, block) in blocks.iter().enumerate() {
        let (lo, hi) = (block.middle - block.spread(), block.middle + block.spread());
        let mut met: Vec<usize> = Vec::new();
        for x in key(lo.x)..=key(hi.x) {
            for y in key(lo.y)..=key(hi.y) {
                for z in key(lo.z)..=key(hi.z) {
                    let list = cells.entry([x, y, z]).or_default();
                    met.extend(list.iter().copied());
                    list.push(i);
                }
            }
        }
        met.sort_unstable();
        met.dedup();
        pairs += met.len();
        if pairs > MOST_PAIRS {
            return Err(Trouble::new(
                TroubleKind::Budget,
                "The corridor doubles back on itself too often to check: split it into several corridors",
            ));
        }
        for j in met {
            let mut apart = rings[i].along - rings[j + 1].along;
            let mut turn = turned[i] - turned[j + 1];
            if closed {
                apart = apart.min(length - rings[i + 1].along + rings[j].along);
                turn = turn.min(all - turned[i + 1] + turned[j]);
            }
            if apart < span || turn < RETURNS {
                continue;
            }
            if block.overlaps(&blocks[j]) {
                return Err(Trouble::new(
                    TroubleKind::Crosses,
                    format!(
                        "The corridor runs into itself, at {:.1} m and again at {:.1} m: move one of them away, or raise it over the other",
                        rings[j].along, rings[i].along
                    ),
                )
                .place(&rings[i]));
            }
        }
    }
    Ok(())
}
