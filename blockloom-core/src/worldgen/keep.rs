//! Yours over what is grown. Everything a generator made last is known from
//! its receipt, so whatever differs from that now was done by hand: a brush
//! stroke is the height it moved a sample by, a painted sample is the paint
//! it has, and a kept area is all of its land as it stands.

use super::Worldgen;
use super::ground::Land;
use crate::terrain::TerrainSpec;
use crate::terrain::store::{self, Spot};
use std::path::Path;

/// Steps of a stored height a sample has to differ by to be a stroke.
const STEP: f32 = 1.5 / 65535.0;

/// The ground before it grows again.
pub(super) struct Before {
    /// As it stands, 0 to 1, and what 1 is in metres.
    now: Vec<f32>,
    height: f32,
    paint: Option<Vec<[u8; 4]>>,
    /// As it last grew.
    grown: Option<Vec<f32>>,
    grown_height: f32,
    grown_paint: Option<Vec<[u8; 4]>>,
    resized: bool,
}

impl Before {
    pub fn read(dir: Option<&Path>, spec: &Worldgen, terrain: &TerrainSpec) -> Self {
        let side = terrain.resolution;
        let grown = spec.grown.as_deref();
        let resized = grown.is_some_and(|g| g.size != terrain.size);
        let grown = grown.filter(|_| !resized);
        let grid = |name: &str| store::grid_for(dir, name, side);
        Self {
            now: store::heights_for(dir, terrain).samples,
            height: terrain.height,
            paint: grid(&terrain.splat).and_then(|g| g.to_weights()),
            grown: grown
                .and_then(|g| grid(&g.heights))
                .and_then(|g| g.to_heights())
                .map(|f| f.samples),
            grown_height: grown.map_or(terrain.height, |g| g.height),
            grown_paint: grown
                .and_then(|g| grid(&g.splat))
                .and_then(|g| g.to_weights()),
            resized,
        }
    }

    /// Whether the last growth was of another size of land.
    pub fn resized(&self) -> bool {
        self.resized
    }
}

pub(super) struct Laid {
    /// The ground with everything kept back on it.
    pub land: Land,
    pub weights: Vec<[u8; 4]>,
    /// The same without the strokes: what the next growth tells them by.
    pub grown: Vec<f64>,
    pub grown_weights: Vec<[u8; 4]>,
    /// How much of the ground carries strokes.
    pub strokes: f32,
}

/// Lays kept areas and strokes over new ground.
pub(super) fn lay_back(
    mut land: Land,
    mut weights: Vec<[u8; 4]>,
    spec: &Worldgen,
    was: &Before,
) -> Laid {
    // A kept area is part of what grows, so it isn't a stroke next time.
    if !spec.kept.is_empty() {
        for k in 0..land.metres.len() {
            let [x, z] = land.spot(k);
            let hold = spec
                .kept
                .iter()
                .map(|kept| kept.hold(x as f32, z as f32))
                .fold(0.0, f32::max);
            if hold <= 0.0 {
                continue;
            }
            let there = f64::from(was.now[k] * was.height);
            land.metres[k] += (there - land.metres[k]) * f64::from(hold);
            if hold > 0.5
                && let Some(paint) = was.paint.as_ref().map(|p| p[k])
                && paint != [0; 4]
            {
                weights[k] = paint;
            }
        }
    }
    let (grown, grown_weights) = (land.metres.clone(), weights.clone());
    let mut touched = 0;
    if spec.strokes {
        for k in 0..land.metres.len() {
            let mut stroke = false;
            let [x, z] = land.spot(k);
            let held = spec
                .kept
                .iter()
                .any(|kept| kept.hold(x as f32, z as f32) >= 1.0);
            if held {
                continue;
            }
            if let Some(base) = &was.grown {
                let by = was.now[k] - base[k];
                if by.abs() > STEP {
                    let moved = f64::from(by * was.grown_height);
                    land.metres[k] = (land.metres[k] + moved).max(0.0);
                    stroke = true;
                }
            }
            if let (Some(now), Some(base)) = (&was.paint, &was.grown_paint)
                && now[k] != base[k]
            {
                weights[k] = now[k];
                stroke = true;
            }
            touched += usize::from(stroke);
        }
    }
    Laid {
        strokes: touched as f32 / land.metres.len().max(1) as f32,
        land,
        weights,
        grown,
        grown_weights,
    }
}

/// What stands on the land now: new things outside every kept area, and what
/// was there before inside them.
pub(super) fn spots(
    dir: Option<&Path>,
    spec: &Worldgen,
    placed: &str,
    new: Vec<Spot>,
) -> Vec<Spot> {
    let kept = |s: &Spot| spec.kept.iter().any(|k| k.hold(s.at[0], s.at[1]) > 0.5);
    let mut out: Vec<Spot> = new.into_iter().filter(|s| !kept(s)).collect();
    if !spec.kept.is_empty() && !placed.is_empty() {
        let there = dir.and_then(|dir| store::load_spots(dir, placed).ok());
        out.extend(there.into_iter().flatten().filter(kept));
    }
    out.sort_by(|a, b| {
        a.at[1]
            .total_cmp(&b.at[1])
            .then(a.at[0].total_cmp(&b.at[0]))
    });
    out
}
