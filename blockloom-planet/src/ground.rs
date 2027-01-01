//! The land of one planet: how high, how steep and what it is made of, in
//! any direction from the middle.

use crate::doc::{Act, Feature, Kind, Planet, Site, Stroke};
use crate::noise::{Dual, Layers, hash, seen, share, stir};
use crate::sphere::{self, CELLS, MAX_LEVEL, Tile, between, unit};
use crate::volume::Volume;
use glam::DVec3;
use std::sync::Arc;

/// A planet worked out, ready to be asked. Cheap to share and never changed:
/// an edit makes another.
#[derive(Debug, Clone)]
pub struct Ground {
    pub planet: Arc<Planet>,
    /// Changes with anything that shapes the ground.
    pub digest: u64,
    /// The same for what the seed grew alone.
    seeded: u64,
    /// The level whose cells are the size the author asked for. It is the
    /// one that is stood on.
    pub finest: u8,
    land: Shapes,
    features: Vec<Placed>,
    strokes: Vec<Dab>,
    pub volumes: Vec<Arc<Volume>>,
    lowest: f64,
    highest: f64,
}

/// What the ground is like in one direction.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spot {
    /// Metres over the radius.
    pub height: f64,
    /// Straight out of the ground.
    pub normal: DVec3,
    /// Linear color.
    pub color: [f32; 3],
    /// How bare and rocky, 0 to 1.
    pub rock: f32,
    /// How green, 0 to 1.
    pub plants: f32,
}

#[derive(Debug, Clone)]
struct Shapes {
    continents: Layers,
    bend: Layers,
    /// Where the shore is in the continents' noise, and how far one step
    /// inland goes.
    shore: f64,
    spread: f64,
    mountain: Layers,
    mountain_where: Layers,
    mountain_from: f64,
    hill: Layers,
    rough: Layers,
    cliff: Layers,
    wet: Layers,
    tint: Layers,
}

#[derive(Debug, Clone)]
struct Placed {
    feature: Feature,
    middle: DVec3,
    /// Along its longer side.
    along: DVec3,
    /// How far it reaches, radians.
    angle: f64,
    crest: Layers,
    digest: u64,
}

#[derive(Debug, Clone)]
struct Dab {
    stroke: Stroke,
    path: Vec<DVec3>,
    /// A cap round the whole stroke.
    middle: DVec3,
    angle: f64,
    digest: u64,
}

/// What can matter within one cap of the ball.
#[derive(Debug, Clone, Default)]
pub struct Near {
    features: Vec<u32>,
    strokes: Vec<u32>,
    volumes: Vec<u32>,
}

/// A direction put on the ball, metres from the middle.
struct At {
    dir: DVec3,
    p: DVec3,
}

impl At {
    /// Distance along the ball from `middle`, in metres, with its growth.
    fn from(&self, middle: DVec3) -> Dual {
        let way = self.p - middle * self.p.length();
        let far = way.length();
        if far < 1e-9 {
            return Dual::default();
        }
        // The straight way is under a thousandth short over a quarter radian.
        Dual {
            v: far,
            d: way / far,
        }
    }
}

const SOFT_EDGE: f64 = 0.999;

impl Ground {
    pub fn new(planet: Arc<Planet>) -> Self {
        Self::build(planet, None)
    }

    /// The same for an edited planet, keeping whatever the edit left alone.
    /// What comes out is what [`Self::new`] makes.
    pub fn edited(&self, planet: Arc<Planet>) -> Self {
        Self::build(planet, Some(self))
    }

    fn build(planet: Arc<Planet>, was: Option<&Self>) -> Self {
        let seeded = name_of(&serde_json::json!([
            crate::LAND_VERSION,
            planet.radius,
            planet.seed,
            planet.cell,
            planet.land,
            planet.looks,
            planet.sea.as_ref().map(|s| s.height),
        ]));
        let was = was.filter(|w| w.seeded == seeded);
        let land = was.map_or_else(|| Shapes::new(&planet), |w| w.land.clone());
        let r = planet.radius;
        let features = planet.features.iter().map(|f| {
            let middle = sphere::from_lat_lon(f.at);
            let (east, north) = sphere::ground_axes(middle);
            let turn = f.turn.to_radians();
            Placed {
                middle,
                along: unit(north * libm::cos(turn) + east * libm::sin(turn)),
                angle: f.size
                    * if f.kind == Kind::Ridge {
                        f.long.max(1.0)
                    } else {
                        1.0
                    }
                    / r
                    * 1.01,
                crest: Layers {
                    size: f.size * 0.55,
                    count: 5,
                    fade: 0.5,
                    seed: text_seed(&f.id),
                },
                digest: name_of(f),
                feature: f.clone(),
            }
        });
        let strokes = planet.strokes.iter().map(|s| {
            let path: Vec<DVec3> = (s.along.iter())
                .map(|p| unit(DVec3::from_array(*p)))
                .collect();
            let middle = path.iter().copied().sum::<DVec3>();
            let middle = if middle.length() > 1e-9 {
                unit(middle)
            } else {
                DVec3::Y
            };
            let out = path.iter().map(|p| between(middle, *p)).fold(0.0, f64::max);
            Dab {
                angle: out + s.size / r * 1.01,
                middle,
                path,
                digest: name_of(s),
                stroke: s.clone(),
            }
        });
        let mut ground = Self {
            digest: planet.ground_digest(),
            seeded,
            finest: finest(&planet),
            features: features.collect(),
            strokes: strokes.collect(),
            volumes: Vec::new(),
            lowest: 0.0,
            highest: 0.0,
            land,
            planet: planet.clone(),
        };
        let volumes = (planet.sites.iter())
            .filter_map(|site| ground.opened(site, was))
            .collect();
        ground.volumes = volumes;
        (ground.lowest, ground.highest) = ground.bounds();
        ground
    }

    /// A dig site, going on from the one there was when only digs were added.
    fn opened(&self, site: &Site, was: Option<&Self>) -> Option<Arc<Volume>> {
        let old = was.and_then(|w| {
            let volume = w.volumes.iter().find(|v| v.id == site.id)?;
            let before = w.planet.sites.iter().find(|s| s.id == site.id)?;
            let near = |g: &Self| g.hand_digest(&g.near(volume.middle(), volume.angle()));
            let same = (before.at, before.cells, before.down, before.up)
                == (site.at, site.cells, site.down, site.up)
                && near(w) == near(self)
                && site.digs.starts_with(&before.digs);
            same.then_some((volume, before.digs.len()))
        });
        let Some((volume, done)) = old else {
            return Volume::new(self, site).ok().map(Arc::new);
        };
        if done == site.digs.len() {
            return Some(volume.clone());
        }
        let mut volume = (**volume).clone();
        for dig in &site.digs[done..] {
            volume.dig(dig).ok()?;
        }
        Some(Arc::new(volume))
    }

    fn hand_digest(&self, near: &Near) -> u64 {
        let mut h = self.seeded;
        for &i in &near.features {
            h = stir(h ^ self.features[i as usize].digest);
        }
        for &i in &near.strokes {
            h = stir(h ^ self.strokes[i as usize].digest).wrapping_add(1);
        }
        h
    }

    /// The sites something was dug in. The others are still plain land.
    pub fn dug(&self) -> impl Iterator<Item = &Arc<Volume>> {
        self.volumes.iter().filter(|v| v.last() > 0)
    }

    pub fn radius(&self) -> f64 {
        self.planet.radius
    }

    /// Nothing of the ground is lower than this, dug out or not: a ball of
    /// this height is solid all through.
    pub fn lowest(&self) -> f64 {
        self.lowest
    }

    pub fn highest(&self) -> f64 {
        self.highest
    }

    /// The highest of many places, landmarks among them. [`Self::highest`]
    /// is over anything there could be.
    pub fn tallest(&self) -> f64 {
        (self.features.iter().map(|f| f.middle))
            .chain(spread_out(3000))
            .map(|p| self.height(p))
            .fold(f64::MIN, f64::max)
    }

    /// Bounds that hold for the whole ball, from what each part can do at
    /// most and not from looking at some of it.
    fn bounds(&self) -> (f64, f64) {
        let land = &self.planet.land;
        // What gradient noise of this kind can reach, with room to spare.
        const MOST: f64 = 1.25;
        let bumps = (land.hill_height + land.rough_height) * MOST;
        // The far ends of the continents' noise, in steps from the shore.
        let low_end = (MOST + self.land.shore.abs()) / self.land.spread * 0.1;
        let crater = if land.craters > 0.0 {
            land.crater_depth * 1.4
        } else {
            0.0
        };
        let grown = (
            -land.basin_depth - land.continent_height * low_end - bumps - crater,
            land.continent_height * (0.9 + low_end)
                + land.cliff_height
                + land.mountain_height * 1.05
                + bumps
                + crater * 0.4,
        );
        // Mountains only stack up where they lie over each other, so it is
        // worked out for each part of the ball.
        let parts: Vec<Tile> = (Tile::roots().iter().flat_map(Tile::children))
            .flat_map(|t| t.children())
            .collect();
        let wide = parts.iter().map(Tile::angle).fold(0.0, f64::max);
        let reach = |angle: f64| libm::cos((angle + wide).min(std::f64::consts::PI));
        let features: Vec<f64> = self.features.iter().map(|f| reach(f.angle)).collect();
        let strokes: Vec<f64> = self.strokes.iter().map(|s| reach(s.angle)).collect();
        let (mut low, mut high) = grown;
        for part in parts {
            let middle = part.middle();
            let (mut least, mut most) = grown;
            for (f, reach) in self.features.iter().zip(&features) {
                if middle.dot(f.middle) < *reach {
                    continue;
                }
                let h = f.feature.height;
                match f.feature.kind {
                    Kind::Peak | Kind::Ridge | Kind::Stack => {
                        (least, most) = (least + h.min(0.0), most + h.max(0.0));
                    }
                    Kind::Plain | Kind::Island => (least, most) = (least.min(h), most.max(h)),
                    Kind::Basin | Kind::Crater => {
                        (least, most) = (least - h.abs(), most + h.abs() * 0.3);
                    }
                }
            }
            for (s, reach) in self.strokes.iter().zip(&strokes) {
                if middle.dot(s.middle) < *reach {
                    continue;
                }
                let a = s.stroke.amount;
                match s.stroke.act {
                    Act::Raise => (least, most) = (least + a.min(0.0), most + a.max(0.0)),
                    Act::Level => (least, most) = (least.min(a), most.max(a)),
                    _ => {}
                }
            }
            (low, high) = (low.min(least), high.max(most));
        }
        for v in &self.volumes {
            (low, high) = (low.min(v.floor()), high.max(v.ceiling()));
        }
        (low, high)
    }

    /// What can matter to a cap round `middle`.
    pub fn near(&self, middle: DVec3, angle: f64) -> Near {
        let close = |m: DVec3, a: f64| between(middle, m) <= a + angle;
        let pick = |n: usize, f: &dyn Fn(usize) -> bool| {
            (0..n).filter(|&i| f(i)).map(|i| i as u32).collect()
        };
        Near {
            features: pick(self.features.len(), &|i| {
                close(self.features[i].middle, self.features[i].angle)
            }),
            strokes: pick(self.strokes.len(), &|i| {
                close(self.strokes[i].middle, self.strokes[i].angle)
            }),
            volumes: pick(self.volumes.len(), &|i| {
                close(self.volumes[i].middle(), self.volumes[i].angle())
            }),
        }
    }

    pub fn near_tile(&self, tile: &Tile) -> Near {
        self.near(tile.middle(), tile.angle())
    }

    /// Names everything that shapes the ground under a tile. The same land
    /// under two tiles of two editions has the same name.
    pub fn digest_of(&self, tile: &Tile) -> u64 {
        let near = self.near_tile(tile);
        let mut h = self.hand_digest(&near);
        for &i in &near.volumes {
            h = stir(h ^ self.volumes[i as usize].digest()).wrapping_add(2);
        }
        h
    }

    /// The ground in direction `dir`. `grain` is the spacing of whoever
    /// asks, in metres: slopes finer than that are left out, heights never.
    pub fn spot(&self, dir: DVec3, grain: f64) -> Spot {
        self.spot_in(&self.near(dir, 0.0), dir, grain)
    }

    pub fn height(&self, dir: DVec3) -> f64 {
        let at = self.at(dir);
        self.shape(&self.near(dir, 0.0), &at, 0.0).0.v
    }

    fn at(&self, dir: DVec3) -> At {
        At {
            dir,
            p: dir * self.planet.radius,
        }
    }

    pub fn spot_in(&self, near: &Near, dir: DVec3, grain: f64) -> Spot {
        let at = self.at(dir);
        let (h, painted) = self.shape(near, &at, grain);
        let normal = self.normal(dir, h);
        let (color, rock, plants) = self.cover(&at, h.v, normal, painted, grain);
        Spot {
            height: h.v,
            normal,
            color,
            rock,
            plants,
        }
    }

    /// Height only, for what doesn't look.
    pub fn height_in(&self, near: &Near, dir: DVec3) -> f64 {
        self.shape(near, &self.at(dir), 0.0).0.v
    }

    pub fn normal(&self, dir: DVec3, h: Dual) -> DVec3 {
        let r = self.planet.radius;
        let along = h.d - dir * h.d.dot(dir);
        unit(dir - along * (r / (r + h.v).max(r * 0.1)))
    }

    /// The height a tile coarser than the finest shows over a dig site: the
    /// top of whatever stands there now.
    pub fn summary(&self, near: &Near, dir: DVec3) -> Option<f64> {
        (near.volumes.iter())
            .map(|&i| &self.volumes[i as usize])
            .filter(|v| v.last() > 0)
            .find_map(|v| v.top(dir))
    }

    fn shape(&self, near: &Near, at: &At, grain: f64) -> (Dual, Option<(usize, f64)>) {
        let mut h = self.land.height(&self.planet, at, grain);
        for &i in &near.features {
            h = self.features[i as usize].lay(h, at, grain);
        }
        let mut painted = None;
        for &i in &near.strokes {
            let dab = &self.strokes[i as usize];
            let far = (dab.path.iter())
                .map(|m| at.from(*m))
                .reduce(Dual::min)
                .unwrap_or_default();
            let size = dab.stroke.size;
            if far.v >= size {
                continue;
            }
            let w = far.smooth(size, 0.0);
            let a = dab.stroke.amount;
            match dab.stroke.act {
                Act::Raise => h = h + w * a,
                Act::Level => h = h.mix(Dual::flat(a), w),
                Act::Soften => {
                    let soft = self.land.soft(&self.planet, at, grain);
                    h = h.mix(soft, w * a.clamp(0.0, 1.0));
                }
                Act::PaintShore => painted = Some((0, w.v)),
                Act::PaintLow => painted = Some((1, w.v)),
                Act::PaintRock => painted = Some((2, w.v)),
                Act::PaintSnow => painted = Some((3, w.v)),
            }
        }
        (h, painted)
    }

    /// What covers the ground: its color, how bare it is, how green.
    fn cover(
        &self,
        at: &At,
        h: f64,
        normal: DVec3,
        painted: Option<(usize, f64)>,
        grain: f64,
    ) -> ([f32; 3], f32, f32) {
        let looks = &self.planet.looks;
        let up = normal.dot(at.dir).clamp(0.0, 1.0);
        let steep = ((0.86 - up) / 0.14).clamp(0.0, 1.0);
        let lat = libm::asin(at.dir.y.clamp(-1.0, 1.0)).to_degrees().abs();
        let tint = self.land.tint.at(at.p, grain).v;
        let wet = self.land.wet.at(at.p, grain).v;
        let sea = self.planet.sea.as_ref().map(|s| s.height);

        let green = smooth(-0.12, 0.2, wet + tint * 0.15);
        let base = mix(
            looks.dry,
            mix(looks.low, looks.lush, green),
            smooth(-0.35, -0.02, wet),
        );
        let mut color = base;
        let mut plants = smooth(-0.3, 0.05, wet);
        // Towards the snow the ground goes bare first.
        let cold = match looks.snow_latitude {
            l if l >= 90.0 => 0.0,
            l => (lat / l).powi(4),
        };
        let line = looks.snow_height * (1.0 - cold) + tint * looks.snow_height * 0.12;
        let bare = smooth(
            line - looks.snow_height * 0.45,
            line - looks.snow_height * 0.08,
            h,
        );
        color = mix(color, looks.rock, bare * 0.85);
        plants *= 1.0 - bare;
        color = mix(color, looks.rock, steep);
        plants *= 1.0 - steep;
        let mut rock = steep.max(bare * 0.8);
        let snow = smooth(line - 4.0, line + 8.0, h) * (1.0 - smooth(0.62, 0.45, up));
        color = mix(color, looks.snow, snow);
        rock *= 1.0 - snow;
        plants *= 1.0 - snow;
        if let Some(sea) = sea {
            let over = h - sea - tint * looks.shore_height;
            let shore =
                smooth(looks.shore_height, looks.shore_height * 0.4, over) * (1.0 - steep * 0.8);
            color = mix(color, looks.shore, shore);
            plants *= 1.0 - shore;
            let under = smooth(sea - 0.5, sea - 12.0, h);
            color = mix(color, looks.bed, under);
        }
        if let Some((what, w)) = painted {
            let to = [looks.shore, looks.low, looks.rock, looks.snow][what];
            color = mix(color, to, w);
            rock = lerp(rock, if what == 2 { 1.0 } else { 0.0 }, w);
            plants = lerp(plants, if what == 1 { 1.0 } else { 0.0 }, w);
        }
        // Nothing is one flat color.
        let shade = 1.0 + 0.22 * tint;
        (
            color.map(|c| (c * shade).clamp(0.0, 1.0) as f32),
            rock as f32,
            plants as f32,
        )
    }

    /// How far flat triangles of cells `grain` wide can be from the ground,
    /// at most, looking only at what each part can do.
    pub fn slack(&self, near: &Near, grain: f64) -> f64 {
        let land = &self.planet.land;
        let mut most = grain * grain / (4.0 * self.planet.radius);
        let layers = |l: &Layers, height: f64, sharp: bool| {
            (0..l.count)
                .map(|k| {
                    let t = grain / l.width(k);
                    let share = if sharp {
                        (2.0 * t).min(1.0)
                    } else {
                        (1.9 * t * t).min(1.6)
                    };
                    height * l.part(k) * share
                })
                .sum::<f64>()
        };
        most += layers(&self.land.hill, land.hill_height, false);
        most += layers(&self.land.rough, land.rough_height, false);
        most += layers(&self.land.mountain, land.mountain_height, true);
        // The shore profile makes the continents' own bumps steeper.
        let coast = land.continent_height + land.basin_depth;
        let run = land.continent_size * self.land.spread * 0.6;
        most += coast * (grain / run).min(1.0).powi(2) * 2.0;
        most += layers(&self.land.continents, coast * 0.5, false);
        if land.cliffs > 0.0 {
            most += land.cliff_height * (grain / (run * 0.06)).min(1.0);
        }
        if land.craters > 0.0 {
            most += land.crater_depth * (grain / (land.crater_size * 0.12)).min(1.2);
        }
        most + self.slack_by_hand(near, grain)
    }

    /// The same for what was put or changed by hand alone. It may fall
    /// between the corners of a coarse cell, so looking at the cell can't
    /// tell.
    pub fn slack_by_hand(&self, near: &Near, grain: f64) -> f64 {
        let land = &self.planet.land;
        let mut most = 0.0;
        for &i in &near.features {
            let f = &self.features[i as usize].feature;
            let steep = if f.kind == Kind::Stack { 3.5 } else { 1.5 };
            most += f.height.abs() * (steep * grain / f.size).min(1.0);
        }
        for &i in &near.strokes {
            let s = &self.strokes[i as usize].stroke;
            let tall = match s.act {
                Act::Raise => s.amount.abs(),
                Act::Level => land.hill_height.max(8.0),
                _ => 0.0,
            };
            most += tall * (1.2 * grain / s.size).min(1.0);
        }
        most
    }

    /// Metres from corner to corner of a cell of `level`, at the widest.
    pub fn grain_of(&self, level: u8) -> f64 {
        cell_width(self.planet.radius, level)
    }
}

/// The widest cell of a level: a quarter of the way round, shared out.
pub fn cell_width(radius: f64, level: u8) -> f64 {
    radius * std::f64::consts::FRAC_PI_2 / f64::from(CELLS) / f64::from(1u32 << level)
}

/// The level whose cells come closest to what the author asked for.
fn finest(planet: &Planet) -> u8 {
    (0..MAX_LEVEL)
        .find(|&l| cell_width(planet.radius, l) <= planet.cell * 1.42)
        .unwrap_or(MAX_LEVEL)
}

fn name_of(part: &impl serde::Serialize) -> u64 {
    crate::doc::text_digest(&serde_json::to_string(part).unwrap_or_default())
}

fn text_seed(text: &str) -> u64 {
    crate::doc::text_digest(text)
}

fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

/// Mixes a color, working in doubles.
fn mix(a: impl Into<Rgb>, b: impl Into<Rgb>, t: f64) -> [f64; 3] {
    let (a, b) = (a.into().0, b.into().0);
    std::array::from_fn(|i| lerp(a[i], b[i], t))
}

struct Rgb([f64; 3]);
impl From<[f32; 3]> for Rgb {
    fn from(c: [f32; 3]) -> Self {
        Self(c.map(f64::from))
    }
}
impl From<[f64; 3]> for Rgb {
    fn from(c: [f64; 3]) -> Self {
        Self(c)
    }
}

fn smooth(from: f64, to: f64, v: f64) -> f64 {
    let t = ((v - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl Shapes {
    fn new(planet: &Planet) -> Self {
        let land = &planet.land;
        let seed = |salt: u64| stir(u64::from(planet.seed).wrapping_mul(0x1_0001) ^ salt << 32);
        let layers = |size: f64, count, fade, salt| Layers {
            size: size.max(0.01),
            count,
            fade,
            seed: seed(salt),
        };
        let mut shapes = Self {
            continents: layers(land.continent_size, 5, 0.48, 1),
            bend: layers(land.continent_size * 0.7, 2, 0.5, 2),
            shore: 0.0,
            spread: 1.0,
            mountain: layers(land.mountain_size, 6, 0.46, 3),
            mountain_where: layers(land.continent_size * 0.55, 2, 0.5, 4),
            mountain_from: 0.0,
            hill: layers(land.hill_size, 4, 0.45, 5),
            rough: layers(land.rough_size, 3, 0.5, 6),
            cliff: layers(land.continent_size * 0.35, 2, 0.5, 7),
            wet: layers(land.continent_size * 0.6, 4, 0.5, 8),
            tint: layers(land.hill_size * 0.8, 5, 0.6, 9),
        };
        // The asked share of the ball has to come out under height 0 whatever
        // the seed, so the shore is found and not guessed.
        let looked = spread_out(3000);
        let at = |d: &DVec3| At {
            dir: *d,
            p: *d * planet.radius,
        };
        let mut all: Vec<f64> = (looked.iter())
            .map(|d| shapes.continent(land, &at(d), 0.0).v)
            .collect();
        all.sort_by(f64::total_cmp);
        let rank = |v: &[f64], s: f64| v[((v.len() - 1) as f64 * s.clamp(0.0, 1.0)) as usize];
        shapes.shore = match land.low {
            l if l <= 0.0 => all[0] - 0.3,
            l if l >= 1.0 => all[all.len() - 1] + 0.3,
            l => rank(&all, l),
        };
        shapes.spread = ((rank(&all, 0.84) - rank(&all, 0.16)) * 0.5).max(1e-3);
        let mut all: Vec<f64> = (looked.iter())
            .map(|d| shapes.mountain_where.at(*d * planet.radius, 0.0).v)
            .collect();
        all.sort_by(f64::total_cmp);
        shapes.mountain_from = rank(&all, 1.0 - land.mountains.clamp(0.0, 1.0));
        shapes
    }

    fn continent(&self, land: &crate::doc::Land, at: &At, grain: f64) -> Dual {
        // Bent a little, so shores have bays and not blobs. The bend is taken
        // as level: its own slope only matters for light far finer than it.
        let bend = self.bend.at(at.p, grain);
        let side = DVec3::new(0.55, 0.64, -0.53);
        let amount = land.continent_size * 0.22;
        let mut c = self.continents.at(at.p + side * (bend.v * amount), grain);
        c.d += bend.d * (c.d.dot(side) * amount);
        c
    }

    /// Steps from the shore: 0 on it, growing inland.
    fn inland(&self, land: &crate::doc::Land, at: &At, grain: f64) -> Dual {
        (self.continent(land, at, grain) + -self.shore) * (1.0 / self.spread)
    }

    fn base(&self, land: &crate::doc::Land, x: Dual) -> Dual {
        x * (land.continent_height * 0.1)
            + x.smooth(0.12, 2.0) * (land.continent_height * 0.9)
            + x.smooth(-0.06, -1.5) * -land.basin_depth
    }

    /// Ground without hills, bumps or mountains.
    fn soft(&self, planet: &Planet, at: &At, grain: f64) -> Dual {
        self.base(&planet.land, self.inland(&planet.land, at, grain))
    }

    fn height(&self, planet: &Planet, at: &At, grain: f64) -> Dual {
        let land = &planet.land;
        let x = self.inland(land, at, grain);
        let mut h = self.base(land, x);
        let dry = x.smooth(-0.02, 0.35);
        if land.cliffs > 0.0 && land.cliff_height > 0.0 {
            let here = self.cliff.at(at.p, grain);
            let few = 0.35 - 0.7 * land.cliffs;
            h = h + here.smooth(few, few + 0.16)
                * x.smooth(0.0, 0.06)
                * x.smooth(1.3, 0.4)
                * land.cliff_height;
        }
        if land.mountains > 0.0 && land.mountain_height > 0.0 {
            let here = self.mountain_where.at(at.p, grain);
            let mask = here.smooth(self.mountain_from - 0.08, self.mountain_from + 0.22)
                * x.smooth(0.0, 0.8);
            if mask.v > 0.0 || mask.d != DVec3::ZERO {
                let crest = self.mountain.crests(at.p, grain);
                h = h + mask * crest.square() * land.mountain_height;
            }
        }
        if land.hill_height > 0.0 {
            h = h + self.hill.at(at.p, grain) * (dry * 0.9 + 0.1) * land.hill_height;
        }
        if land.rough_height > 0.0 {
            h = h + self.rough.at(at.p, grain) * (dry * 0.8 + 0.2) * land.rough_height;
        }
        if land.craters > 0.0 {
            h = h + craters(planet, at, grain);
        }
        h
    }
}

/// Craters in two sizes, each from a cell of space that is asked no matter
/// which face or tile it falls on.
fn craters(planet: &Planet, at: &At, grain: f64) -> Dual {
    let land = &planet.land;
    let mut sum = Dual::default();
    for (k, scale) in [1.0, 0.31].into_iter().enumerate() {
        let size = land.crater_size * scale;
        let wide = size * 2.0;
        let cell = (at.p / wide).floor();
        let seed = stir(u64::from(planet.seed) ^ 0xc4a7e4 ^ (k as u64) << 40);
        for n in 0..27i64 {
            let c = [
                cell.x as i64 + n % 3 - 1,
                cell.y as i64 + n / 3 % 3 - 1,
                cell.z as i64 + n / 9 - 1,
            ];
            let h = hash(seed, c);
            if share(h) >= land.craters {
                continue;
            }
            let put = |s: u64| share(stir(h ^ s));
            let middle = DVec3::new(
                c[0] as f64 + put(1),
                c[1] as f64 + put(2),
                c[2] as f64 + put(3),
            ) * wide;
            // One crater for each cell the surface goes through.
            if (middle.length() - planet.radius).abs() > wide * 0.5 {
                continue;
            }
            let reach = size * (0.35 + 0.65 * put(4));
            let far = at.from(unit(middle));
            if far.v < reach {
                let deep = land.crater_depth * reach / land.crater_size;
                let mut dent = bowl(far * (1.0 / reach)) * deep;
                dent.d *= seen(reach * 0.5, grain);
                sum = sum + dent;
            }
        }
    }
    sum
}

/// A crater from its middle (0) to where it ends (1), 1 deep.
fn bowl(t: Dual) -> Dual {
    let inside = t.smooth(0.62, 0.08) * -1.0;
    let rim = t.smooth(0.5, 0.68) * t.smooth(1.0, 0.68) * 0.28;
    inside + rim
}

impl Placed {
    fn lay(&self, h: Dual, at: &At, grain: f64) -> Dual {
        let f = &self.feature;
        let far = at.from(self.middle);
        let size = f.size;
        let t = if f.kind == Kind::Ridge {
            self.along_ridge(at, far)
        } else {
            far * (1.0 / size)
        };
        if t.v >= 1.0 {
            return h;
        }
        match f.kind {
            Kind::Peak | Kind::Ridge => {
                let crest = self.crest.crests(at.p, grain);
                let slope = (Dual::flat(1.0) - t) * 0.55 + t.smooth(1.0, 0.0) * 0.45;
                // Rugged on its flanks, whole at the top and at the foot.
                let rugged = crest * t.smooth(1.0, 0.75) * t.smooth(0.0, 0.3) * 0.3;
                let foot = t.smooth(1.0, 0.8);
                h + (slope * foot + rugged * (Dual::flat(1.0) - t)) * (f.height * 0.9)
            }
            Kind::Stack => {
                let crest = self.crest.at(at.p, grain);
                h + (t + crest * 0.12).smooth(0.95, 0.5) * f.height * t.smooth(1.0, SOFT_EDGE * 0.9)
            }
            Kind::Plain => h.mix(Dual::flat(f.height), t.smooth(1.0, 0.62)),
            Kind::Basin => h + t.smooth(1.0, 0.1) * -f.height,
            Kind::Island => {
                let crest = self.crest.at(at.p, grain);
                let dome = (Dual::flat(1.0) - (t + crest * 0.25).square() * 1.35) * f.height;
                // Under the bed at its edge, so it grows out without a step.
                let dome = dome + t.smooth(0.7, 1.0) * -(f.height.abs() + 400.0);
                h.max(dome)
            }
            Kind::Crater => h + bowl(t) * f.height,
        }
    }

    /// 0 along the ridge's crest to 1 at its foot.
    fn along_ridge(&self, at: &At, far: Dual) -> Dual {
        let way = at.p - self.middle * at.p.length();
        let half = self.feature.size * (self.feature.long.max(1.0) - 1.0);
        let on = way.dot(self.along).clamp(-half, half);
        if on == 0.0 {
            return far * (1.0 / self.feature.size);
        }
        let off = way - self.along * on;
        let d = off.length().max(1e-9);
        Dual { v: d, d: off / d } * (1.0 / self.feature.size)
    }
}

/// `n` directions spread evenly over the ball.
pub fn spread_out(n: usize) -> Vec<DVec3> {
    let golden = std::f64::consts::PI * (3.0 - 5f64.sqrt());
    (0..n)
        .map(|i| {
            let y = 1.0 - (i as f64 + 0.5) * 2.0 / n as f64;
            let r = (1.0 - y * y).sqrt();
            let a = golden * i as f64;
            unit(DVec3::new(r * libm::cos(a), y, r * libm::sin(a)))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn earthlike() -> Planet {
        let feature = |id: &str, kind, at, size, height| Feature {
            id: id.into(),
            kind,
            at,
            size,
            height,
            turn: 35.0,
            ..Feature::default()
        };
        Planet {
            body: "test".into(),
            features: vec![
                feature("peak", Kind::Peak, [10.0, 20.0], 300.0, 180.0),
                feature("ridge", Kind::Ridge, [-20.0, 60.0], 150.0, 90.0),
                feature("stack", Kind::Stack, [5.0, -40.0], 40.0, 60.0),
                feature("plain", Kind::Plain, [80.0, 0.0], 120.0, 30.0),
                feature("bay", Kind::Basin, [-60.0, 90.0], 300.0, 60.0),
                feature("isle", Kind::Island, [0.0, 170.0], 260.0, 40.0),
                feature("hole", Kind::Crater, [-85.0, 10.0], 200.0, 30.0),
            ],
            strokes: vec![
                Stroke {
                    id: 1,
                    act: Act::Raise,
                    size: 40.0,
                    amount: 12.0,
                    along: vec![sphere::from_lat_lon([30.0, 30.0]).to_array()],
                },
                Stroke {
                    id: 2,
                    act: Act::Soften,
                    size: 90.0,
                    amount: 0.8,
                    along: vec![
                        sphere::from_lat_lon([-30.0, 30.0]).to_array(),
                        sphere::from_lat_lon([-31.0, 32.0]).to_array(),
                    ],
                },
            ],
            ..Planet::default()
        }
    }

    fn ground(planet: Planet) -> Ground {
        Ground::new(Arc::new(planet))
    }

    fn looked_at(g: &Ground) -> Vec<DVec3> {
        let mut all = spread_out(1500);
        for f in &g.features {
            let (e, n) = sphere::ground_axes(f.middle);
            for k in 0..60 {
                let a = f64::from(k) * 0.7;
                let far = f.angle * f64::from(k) / 60.0;
                all.push(unit(f.middle + e * (far * a.cos()) + n * (far * a.sin())));
            }
        }
        all
    }

    #[test]
    fn the_asked_share_lies_low_whatever_the_seed() {
        for seed in 0..6 {
            for low in [0.2, 0.55, 0.8] {
                let mut planet = Planet {
                    seed,
                    ..Planet::default()
                };
                planet.land.low = low;
                let g = ground(planet);
                let all = spread_out(4000);
                let under = all.iter().filter(|d| g.height(**d) < 0.0).count() as f64 / 4000.0;
                assert!((under - low).abs() < 0.04, "{seed}: {under} for {low}");
            }
        }
    }

    #[test]
    fn nothing_leaves_the_bounds() {
        let mut moon = Planet {
            sea: None,
            ..earthlike()
        };
        moon.land.low = 0.0;
        moon.land.craters = 0.8;
        for planet in [earthlike(), moon] {
            let g = ground(planet);
            for d in looked_at(&g) {
                let h = g.height(d);
                assert!(h > g.lowest() && h < g.highest(), "{h}");
            }
        }
    }

    #[test]
    fn the_light_follows_the_real_slope() {
        let g = ground(earthlike());
        let mut worst = 0f64;
        for d in looked_at(&g) {
            let normal = g.spot(d, 0.0).normal;
            let (e, n) = sphere::ground_axes(d);
            let step = 1e-4;
            let point = |a: DVec3| {
                let dir = unit(d + a);
                dir * (g.radius() + g.height(dir))
            };
            let wide = point(e * step) - point(e * -step);
            let long = point(n * step) - point(n * -step);
            let real = unit(wide.cross(long));
            worst = worst.max(between(real, normal).to_degrees());
        }
        // Kinks where two shapes meet have no one slope.
        assert!(worst < 6.0, "{worst}");
    }

    #[test]
    fn triangles_stay_within_what_slack_says() {
        let g = ground(earthlike());
        let mut seen = 0;
        for d in looked_at(&g).into_iter().step_by(9) {
            for level in [0u8, 2, 4, 6] {
                let tile = Tile::at(d, level);
                let near = g.near_tile(&tile);
                let most = g.slack(&near, g.grain_of(level));
                let (_, a, b) = sphere::chart(d);
                let side = f64::from(CELLS << level);
                let cell = |t: f64, at: u32| {
                    let v = (t + 1.0) * 0.5 * side - f64::from(at * CELLS);
                    (v.floor().clamp(0.0, 31.0) as i64, v)
                };
                let ((i, _), (j, _)) = (cell(a, tile.x), cell(b, tile.y));
                let point = |i, j| {
                    let dir = tile.corner(i, j);
                    dir * (g.radius() + g.height_in(&near, dir))
                };
                for (u, v) in [(0.5, 0.25), (0.25, 0.5), (0.33, 0.33), (0.66, 0.66)] {
                    let (p, q, r, s) = (
                        point(i, j),
                        point(i + 1, j),
                        point(i, j + 1),
                        point(i + 1, j + 1),
                    );
                    let on = if u + v <= 1.0 {
                        p + (q - p) * u + (r - p) * v
                    } else {
                        s + (r - s) * (1.0 - u) + (q - s) * (1.0 - v)
                    };
                    let dir = unit(on);
                    let off = (on.length() - g.radius() - g.height_in(&near, dir)).abs();
                    assert!(off <= most, "level {level}: {off} over {most}");
                    seen += 1;
                }
            }
        }
        assert!(seen > 2000);
    }

    #[test]
    fn a_far_away_edit_leaves_a_tile_its_name() {
        let before = ground(earthlike());
        let mut planet = earthlike();
        planet.strokes.push(Stroke {
            id: 3,
            act: Act::Raise,
            size: 20.0,
            amount: 3.0,
            along: vec![[0.0, 0.0, 1.0]],
        });
        let after = ground(planet);
        let (here, there) = (Tile::at(DVec3::Z, 5), Tile::at(DVec3::NEG_Z, 5));
        assert_ne!(before.digest_of(&here), after.digest_of(&here));
        assert_eq!(before.digest_of(&there), after.digest_of(&there));
        assert!((after.height(DVec3::Z) - before.height(DVec3::Z) - 3.0).abs() < 1e-9);
        assert_eq!(after.height(DVec3::NEG_Z), before.height(DVec3::NEG_Z));
    }

    #[test]
    fn an_edit_makes_what_starting_over_makes() {
        use crate::doc::{Dig, Site};
        let mut planet = earthlike();
        planet.land.mountains = 0.0;
        planet.sites = [[12.0, 33.0], [-50.0, -10.0]]
            .into_iter()
            .enumerate()
            .map(|(k, at)| Site {
                id: format!("s{k}"),
                at,
                cells: 24,
                down: 30.0,
                up: 30.0,
                ..Site::default()
            })
            .collect();
        let mut g = ground(planet.clone());
        assert_eq!(g.volumes.len(), 2);
        for step in 0..6u64 {
            if step % 2 == 0 {
                planet.sites[0].digs.push(Dig {
                    id: step + 1,
                    fill: false,
                    from: [step as f64, 0.0, 0.0],
                    to: [0.0, -4.0, 1.0],
                    size: 3.0,
                });
            } else {
                // Once by the second site, which has to start over.
                let at = [[0.0, 0.0], [-50.0, -10.0], [40.0, 0.0]][(step / 2) as usize];
                planet.strokes.push(Stroke {
                    id: 10 + step,
                    act: Act::Raise,
                    size: 50.0,
                    amount: 2.0,
                    along: vec![sphere::from_lat_lon(at).to_array()],
                });
            }
            let next = g.edited(Arc::new(planet.clone()));
            let fresh = ground(planet.clone());
            assert_eq!(next.digest, fresh.digest);
            assert_eq!((next.lowest, next.highest), (fresh.lowest, fresh.highest));
            for (a, b) in next.volumes.iter().zip(&fresh.volumes) {
                assert_eq!(a.digest(), b.digest());
                assert_eq!(a.skin().corners, b.skin().corners);
            }
            g = next;
        }
    }

    #[test]
    fn cells_come_out_the_size_that_was_asked_for() {
        for radius in [200.0, 2000.0, 6_371_000.0] {
            let g = ground(Planet {
                radius,
                ..Planet::default()
            });
            let wide = g.grain_of(g.finest);
            assert!(wide > 0.7 && wide < 1.42, "{radius}: {wide}");
        }
    }
}
