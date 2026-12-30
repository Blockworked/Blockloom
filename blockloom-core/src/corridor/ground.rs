//! Shaping a terrain to the corridors on it, for a hand-made one. A world
//! generator asks the same [`Footprint`]s column by column instead.

use super::kernel::Footprint;
use super::kernel::footprint::FootprintRule;
use super::{Preset, Track, measure};
use crate::scene::Placement;
use crate::terrain::{Heightfield, Shape};

/// What a corridor does to the ground along one width of it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bed {
    pub rule: FootprintRule,
    /// Metres it may raise the ground. Where it runs higher than that the
    /// ground is left alone, so a bridge stays a bridge.
    pub fill: f64,
}

/// What a stock corridor asks of the ground: a shelf it lies in, then a
/// trench for what is sunk into it.
pub fn beds(preset: Preset) -> Vec<Bed> {
    let bed = |half: f64, fade: f64, height: f64, fill: f64| Bed {
        rule: FootprintRule {
            half: Some(half),
            fade,
            height,
        },
        fill,
    };
    match preset {
        Preset::Road => vec![bed(4.2, 8.0, -0.15, 2.5)],
        Preset::Path => vec![bed(1.6, 4.0, -0.12, 2.0)],
        Preset::Rails => vec![bed(2.8, 6.0, -0.2, 2.5)],
        Preset::River => vec![bed(7.0, 14.0, 0.2, 40.0), bed(4.2, 1.8, -1.8, 0.0)],
        Preset::Pipe => vec![bed(1.2, 4.0, -1.45, 1.0)],
    }
}

/// A corridor laid over the ground, ready to shape it.
#[derive(Debug, Clone)]
pub struct Laid(Vec<(Footprint, f64)>);

impl Laid {
    pub fn new(track: &Track, at: &Placement, beds: &[Bed]) -> Self {
        let on = measure::stood(track, at);
        Self(
            beds.iter()
                .map(|bed| {
                    let footprint =
                        Footprint::new(track, bed.rule, |p| on.out(p.into()).to_array());
                    (footprint, bed.fill)
                })
                .collect(),
        )
    }

    /// The height the ground at `(x, z)` comes to from `ground`. Where the
    /// corridor passes over itself the lower pass has the last word.
    pub fn shape(&self, x: f64, z: f64, mut ground: f64) -> f64 {
        for (footprint, fill) in &self.0 {
            for ask in footprint.at(x, z).into_iter().rev() {
                let raise = ask.height - ground;
                // Runs out over as much again, so a bridge gets a bank to land on.
                let over = ((raise - fill) / fill.max(0.5)).clamp(0.0, 1.0);
                ground += raise * ask.weight * (1.0 - over * over * (3.0 - 2.0 * over));
            }
        }
        ground
    }
}

/// Brings a terrain's heights to what `laid` ask, each over the ones before
/// it, so a river given last keeps its trench under a road's bank.
pub fn shape(field: &mut Heightfield, of: &Shape, at: &Placement, laid: &[Laid]) {
    let scale = f64::from(at.scale);
    let tall = (f64::from(of.height) * scale).max(1e-6);
    let [x0, y0, z0] = at.position.map(f64::from);
    for j in 0..field.side {
        for i in 0..field.side {
            let [x, z] = of.local(i as f32, j as f32).map(|v| f64::from(v) * scale);
            let index = field.index(i, j);
            let ground = laid.iter().fold(
                y0 + f64::from(field.samples[index]) * tall,
                |ground, one| one.shape(x0 + x, z0 + z, ground),
            );
            field.samples[index] = ((ground - y0) / tall).clamp(0.0, 1.0) as f32;
        }
    }
}
