//! Paints pieces with what the photos saw of them. What no photo saw is
//! filled in from beside it and counted, not made up. The colours are how it
//! looked that day, light and shadow and all.

use crate::camera::Lens;
use crate::draw::{Canvas, draw, plain};
use crate::model::Model;
use crate::view::{View, each};
use glam::{DVec2, Vec2, Vec3};

/// What hides what, for every photo.
pub struct Sight<'a> {
    pub views: Vec<&'a View>,
    lenses: Vec<Lens>,
    canvases: Vec<Canvas>,
    /// How much brighter or darker each photo is than the rest.
    gains: Vec<[f32; 3]>,
    slack: f32,
}

impl<'a> Sight<'a> {
    /// `solid` is everything that may stand in the way.
    pub fn new(views: &[&'a View], solid: &[[Vec3; 3]], cell: f32) -> Self {
        let views: Vec<&View> = views
            .iter()
            .copied()
            .filter(|v| v.photo.is_some())
            .collect();
        let lenses: Vec<Lens> = views
            .iter()
            .map(|v| plain(&v.lens.sized(v.lens.size.map(|s| (s / 2).max(1)))))
            .collect();
        let canvases = views
            .iter()
            .zip(&lenses)
            .map(|(v, lens)| draw(lens, &v.pose, solid, true))
            .collect();
        let mut out = Self {
            gains: vec![[1.0; 3]; views.len()],
            views,
            lenses,
            canvases,
            slack: cell * 1.6,
        };
        out.even(solid);
        out
    }

    /// What photo `n` saw at a spot that faces `way`, and how well.
    fn ask(&self, n: usize, p: Vec3, way: Vec3) -> Option<([f32; 3], f32)> {
        let view = self.views[n];
        let to = view.pose.at.as_vec3() - p;
        let far = to.length().max(1e-3);
        let facing = way.dot(to) / far;
        if facing < 0.2 {
            return None;
        }
        let local = view.pose.within(p.as_dvec3());
        let px = view.lens.see(local)?;
        let [w, h] = view.lens.size.map(f64::from);
        let rim = px.x.min(w - px.x).min(px.y).min(h - px.y);
        if rim < 3.0 {
            return None;
        }
        // Whatever is nearer there, or right beside there, hides it.
        let there = self.lenses[n].see(local)?;
        let slack = self.slack * (1.0 + 0.5 / facing);
        for (dx, dy) in [(0.0, 0.0), (1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] {
            let near = self.canvases[n].at(there + DVec2::new(dx, dy));
            if near > 0.0 && near < local.z as f32 - slack {
                return None;
            }
        }
        let photo = view.photo.as_ref()?;
        let sharp = facing * facing * (view.lens.focal[0] as f32 / far / 100.0).powi(2);
        let soft = ((rim / 24.0) as f32).min(1.0);
        Some((photo.near(px), sharp * soft))
    }

    /// Finds how bright each photo is from spots that several of them saw.
    fn even(&mut self, solid: &[[Vec3; 3]]) {
        let step = (solid.len() / 4000).max(1);
        let spots: Vec<Vec<(usize, [f32; 3])>> = solid
            .iter()
            .step_by(step)
            .map(|[a, b, c]| {
                let (p, way) = (
                    (*a + *b + *c) / 3.0,
                    (*b - *a).cross(*c - *a).normalize_or_zero(),
                );
                (0..self.views.len())
                    .filter_map(|n| Some((n, self.ask(n, p, way)?.0)))
                    .filter(|(_, c)| c.iter().all(|v| (12.0..243.0).contains(v)))
                    .map(|(n, c)| (n, c.map(f32::ln)))
                    .collect::<Vec<_>>()
            })
            .filter(|seen| seen.len() > 1)
            .collect();
        let mut gains = vec![[0.0f32; 3]; self.views.len()];
        for _ in 0..12 {
            let mut sums = vec![[0.0f32; 4]; self.views.len()];
            for seen in &spots {
                for k in 0..3 {
                    let own = |(n, c): &(usize, [f32; 3])| c[k] - gains[*n][k];
                    let mean = seen.iter().map(own).sum::<f32>() / seen.len() as f32;
                    for (n, c) in seen {
                        // One that is far from the rest saw something else.
                        let miss = c[k] - mean;
                        sums[*n][k] += (miss - gains[*n][k]).clamp(-0.25, 0.25) + gains[*n][k];
                    }
                }
                for (n, _) in seen {
                    sums[*n][3] += 1.0;
                }
            }
            let mut middle = [0.0f32; 3];
            for (gain, sum) in gains.iter_mut().zip(&sums) {
                if sum[3] > 20.0 {
                    *gain = [0, 1, 2].map(|k| sum[k] / sum[3]);
                }
                for k in 0..3 {
                    middle[k] += gain[k] / sums.len() as f32;
                }
            }
            for gain in &mut gains {
                for k in 0..3 {
                    gain[k] -= middle[k];
                }
            }
        }
        self.gains = gains.iter().map(|g| g.map(f32::exp)).collect();
    }

    /// The colour most photos give a spot, the clearest first.
    pub fn color(&self, p: Vec3, way: Vec3) -> Option<[f32; 3]> {
        let mut seen: Vec<([f32; 3], f32)> = (0..self.views.len())
            .filter_map(|n| {
                let (color, sure) = self.ask(n, p, way)?;
                let gain = self.gains[n];
                Some(([0, 1, 2].map(|k| color[k] / gain[k]), sure))
            })
            .collect();
        if seen.is_empty() {
            return None;
        }
        seen.sort_by(|a, b| b.1.total_cmp(&a.1));
        seen.truncate(5);
        if seen.len() > 2 {
            // One that says something else altogether saw something else.
            let middle = [0, 1, 2].map(|k| {
                let mut all: Vec<f32> = seen.iter().map(|(c, _)| c[k]).collect();
                all.sort_by(f32::total_cmp);
                all[all.len() / 2]
            });
            let far = |c: &[f32; 3]| (0..3).map(|k| (c[k] - middle[k]).abs()).fold(0.0, f32::max);
            seen.retain(|(c, _)| far(c) < 42.0);
        }
        let best = seen.first()?.1;
        let (mut sum, mut all) = ([0.0f32; 3], 0.0);
        for (color, sure) in &seen {
            // Mostly the clearest one: mixing many blurs.
            let w = (sure / best).powi(4);
            for k in 0..3 {
                sum[k] += color[k] * w;
            }
            all += w;
        }
        Some(sum.map(|v| v / all))
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Texture {
    pub size: [u32; 2],
    pub rgb: Vec<[u8; 3]>,
    /// Which pixels a photo saw. The others are filled from beside them.
    pub seen: Vec<bool>,
    /// Share of the piece's own pixels that a photo saw.
    pub share: f32,
}

/// Paints one piece.
pub fn bake(model: &Model, sight: &Sight) -> Texture {
    let [w, h] = model.size;
    if w == 0 || h == 0 {
        return Texture::default();
    }
    let whole = Vec2::new(w as f32, h as f32);
    let count = (w * h) as usize;
    let mut of = vec![(u32::MAX, [0.0f32; 2]); count];
    for (t, ids) in model.triangles.iter().enumerate() {
        let [a, b, c] = ids.map(|i| model.uvs[i as usize] * whole);
        let area = (b - a).perp_dot(c - a);
        if area.abs() < 1e-9 {
            continue;
        }
        let (lo, hi) = (a.min(b).min(c).floor(), a.max(b).max(c).ceil());
        for y in lo.y.max(0.0) as u32..(hi.y as u32).min(h) {
            for x in lo.x.max(0.0) as u32..(hi.x as u32).min(w) {
                let s = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
                let i = (b - s).perp_dot(c - s) / area;
                let j = (c - s).perp_dot(a - s) / area;
                // A little over the edge, so no gap is left between two.
                if i >= -1e-3 && j >= -1e-3 && i + j <= 1.0 + 1e-3 {
                    of[(y * w + x) as usize] = (t as u32, [j, 1.0 - i - j]);
                }
            }
        }
    }
    let rows = each((0..h).collect(), |y| {
        (0..w)
            .map(|x| {
                let (t, [u, v]) = of[(y * w + x) as usize];
                if t == u32::MAX {
                    return None;
                }
                let ids = model.triangles[t as usize].map(|i| i as usize);
                let mix = |all: &[Vec3]| {
                    let [a, b, c] = ids.map(|i| all[i]);
                    a + (b - a) * u + (c - a) * v
                };
                let way = mix(&model.normals).normalize_or(Vec3::Y);
                sight.color(mix(&model.positions), way)
            })
            .collect::<Vec<_>>()
    });
    let colors = rows.concat();
    let seen: Vec<bool> = colors.iter().map(Option::is_some).collect();
    let own = of.iter().filter(|(t, _)| *t != u32::MAX).count();
    let share = seen.iter().filter(|s| **s).count() as f32 / own.max(1) as f32;
    Texture {
        size: model.size,
        rgb: fill([w as usize, h as usize], colors),
        seen,
        share,
    }
}

/// Spreads what is known over what isn't, from coarse to fine.
fn fill([w, h]: [usize; 2], colors: Vec<Option<[f32; 3]>>) -> Vec<[u8; 3]> {
    let mut levels: Vec<([usize; 2], Vec<[f32; 4]>)> = vec![(
        [w, h],
        colors
            .iter()
            .map(|c| c.map_or([0.0; 4], |[r, g, b]| [r, g, b, 1.0]))
            .collect(),
    )];
    loop {
        let ([w, h], last) = &levels[levels.len() - 1];
        if *w == 1 && *h == 1 {
            break;
        }
        let half = [w.div_ceil(2), h.div_ceil(2)];
        let mut next = vec![[0.0f32; 4]; half[0] * half[1]];
        for y in 0..*h {
            for x in 0..*w {
                let from = last[y * w + x];
                let to = &mut next[y / 2 * half[0] + x / 2];
                for k in 0..3 {
                    to[k] += from[k] * from[3];
                }
                to[3] += from[3];
            }
        }
        for v in &mut next {
            if v[3] > 0.0 {
                for k in 0..3 {
                    v[k] /= v[3];
                }
                v[3] = v[3].min(1.0);
            }
        }
        levels.push((half, next));
    }
    let mut above = levels.pop().unwrap_or_default();
    if above.1.first().is_none_or(|v| v[3] == 0.0) {
        above.1 = vec![[128.0, 128.0, 128.0, 1.0]];
    }
    while let Some((size, mut own)) = levels.pop() {
        for y in 0..size[1] {
            for x in 0..size[0] {
                let v = &mut own[y * size[0] + x];
                if v[3] < 1.0 {
                    let coarse = above.1[y / 2 * above.0[0] + x / 2];
                    for k in 0..3 {
                        v[k] = v[k] * v[3] + coarse[k] * (1.0 - v[3]);
                    }
                    v[3] = 1.0;
                }
            }
        }
        above = (size, own);
    }
    let whole = |v: f32| v.round().clamp(0.0, 255.0) as u8;
    above
        .1
        .iter()
        .map(|[r, g, b, _]| [whole(*r), whole(*g), whole(*b)])
        .collect()
}
