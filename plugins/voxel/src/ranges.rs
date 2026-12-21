//! Mountain belts and coastal basins. Drainage and per-block relief share a seed and elevation field.
use super::{
    Column, LAKE, hash, unit,
    watershed::{blend, field, ramp, trail_height},
};
use std::{
    cell::RefCell,
    sync::{Arc, Mutex, Weak},
};
#[path = "frontier.rs"]
mod frontier;
#[path = "rivers.rs"]
mod rivers;
use rivers::Rivers;
#[path = "biomes.rs"]
mod biomes;
#[path = "massifs.rs"]
mod massifs;
pub(crate) use biomes::Region;
use biomes::climate;
#[path = "caverns.rs"]
mod caverns;

const HOME: i32 = 8208;

// Smoothly bend several kilometres of coastline and fault lines together.
fn relief(s: u32, x: f32, z: f32) -> (f32, f32) {
    let a = x + 204. * field(s ^ 3227, x, z, 528.) + 49. * field(s ^ 73, x, z, 162.);
    let b = z + 194. * field(s ^ 893, x, z, 557.) + 42. * field(s ^ 710, x, z, 178.);
    let continent = 0.43
        + field(s ^ 85, a, b, 1280.) * 0.93
        + field(s ^ 43, a, b, 583.) * 0.52
        + field(s ^ 108, a, b, 245.) * 0.22
        + field(s ^ 928, a, b, 84.) * 0.083;
    let away = (x * x + z * z).sqrt();
    let land = blend(0.55, continent, ramp(345., 845., away));
    // Long folded belts split into smaller ranges, with passes between summits.
    let fault = field(s ^ 444, a, b, 943.) + 0.26 * field(s ^ 254, a, b, 343.);
    let upland = field(s ^ 721, a, b, 637.) + 0.29 * field(s ^ 9, a, b, 224.);
    let belt = 1. - ramp(0., 0.42, fault.abs());
    let crest = 1. - ramp(0., 0.16, fault.abs());
    let spine = 0.21 + 0.79 * ramp(-0.21, 0.57, upland);
    let ranges = (0.14 * ramp(-0.15, 0.85, upland) + spine * (0.51 * belt + 0.36 * crest))
        * ramp(-0.08, 0.34, land);
    // The watch road runs out of one broken ridge into open country.
    let divide = z + 405. + x * 0.29 + 75. * field(s ^ 185, x, z, 215.);
    let divide = 1. - ramp(0., 203., divide.abs());
    let spur = 1. - ramp(0., 190., (x - 237. + z * 0.28).abs());
    let valley = (0.9 * divide + 0.38 * spur * ramp(40., 235., -z)).min(1.);
    let local = 1. - ramp(225., 555., x.hypot(z + 125.));
    (land, blend(ranges, valley, local))
}

struct Atlas {
    foothills: bool,
    seed: u32,
    rivers: Rivers,
    massifs: massifs::Massifs,
}
impl Atlas {
    fn sample(&self, x: f32, z: f32) -> (i32, i32) {
        let s = self.seed;
        let n = |k, d| field(s ^ k, x, z, d);
        let fine = n(501, 8.) * 1.12 + n(211, 3.6) * 0.58;
        let bend = ramp(8., 65., (z + 110.).abs().max((x - 10.).abs()));
        let a = x + bend * (n(47, 24.) * 4.4 + fine * 0.65);
        let b = z + bend * (n(87, 29.) * 4.7 + n(51, 9.));
        let foothills = self.foothills;
        let (land, mass) = if foothills {
            self.massifs.relief(a, b)
        } else {
            relief(s, a, b)
        };
        let shore = land * 88. + n(52, 45.) * 3.4 + fine;
        let (river, high, rise) = self.rivers.channel(a, b);
        let bank = shore.min(river);
        let roll = n(709, 153.) * 6.2 + n(101, 65.) * 3.9 + n(84, 27.) * 1.86;
        let plain = (45.5 + land * 10.5 + roll + fine).max(41.8 + fine * 0.35);
        let air = climate(s, x as i32 + HOME, z as i32 + HOME, foothills);
        let mut h = air.landform(s, x, z, plain, mass);
        let lift = self.massifs.at(a, b);
        if foothills {
            // Smaller folds run out into grassy spurs below the main ridges.
            let foot = ramp(0., 72., lift);
            let upper = ramp(60., 285., lift);
            let fold = n(967, 106.);
            let rib = 1. - field(s ^ 498, a + 22. * fold, b, 78.).abs();
            let flutes = 1. - n(45, 26.).abs();
            let shoulder = self.massifs.at(a + 38. * fold, b + 32. * n(688, 98.));
            let delta = 14. * fold
                + (rib * rib - 0.4) * (11. + upper * 10.)
                + (flutes - 0.55) * (3. + upper * 4.);
            h += blend(lift, shoulder, 0.44) + foot * delta + mass * (6. + 16. * rib);
            h += 51. * ramp(140., 462., h);
            if h > 467. {
                h = 467. + 40. * (1. - 40. / (h - 427.));
            }
        } else if mass > 0. || lift > 0. {
            let u = a + 24. * n(967, 106.) + 5. * n(881, 31.);
            let v = b + 21. * n(688, 98.) + 6. * n(233, 35.);
            let rib = |k, d| 1. - field(s ^ k, u, v, d).abs();
            let main = rib(982, 157.);
            let spur = rib(498, 62.);
            let detail = rib(45, 21.);
            let bench = ramp(0.40, 0.78, mass + main * 0.13 + n(398, 40.) * 0.10);
            // Eroded faces break into shelves. Leave broad shoulders below the snow line.
            let slope = ramp(0., 95., lift);
            let folded = 0.62 * lift + 0.38 * self.massifs.at(u, v);
            let facets =
                37. * (main * main - 0.45) + 28. * (spur * spur - 0.45) + 11. * (detail - 0.55);
            h += mass * (11. + 21. * main * main + 13. * spur * spur + 6. * detail + fine)
                + bench * 8.
                + folded
                + slope * facets;
            if h > 478. {
                h = 478. + 29. * (1. - 29. / (h - 449.));
            }
        }
        let beach = 39.48 + fine * 0.18 + bank.min(0.) * 0.53;
        let gorge = ramp(0.18, 0.85, mass);
        let width = if foothills {
            62. + n(73, 145.) * 20. + 26. * ramp(55., 138., h)
        } else {
            blend(53. + n(73, 145.) * 16., 27., gorge) + ramp(135., 380., h) * 17.
        };
        let shelf = bank.max(0.) * (0.25 + gorge * 0.46);
        h = blend((beach + shelf).min(h), h, ramp(0., width, bank));
        // Blend the banks of a hanging pool into the hillside around the lip.
        if foothills && rise > 0 && high < 67. {
            let shoulder = (LAKE + i32::from(rise)) as f32 + n(211, 25.) * 4.;
            let grade = (1. - ramp(2., 67., high)) * ramp(0., 26., bank);
            h = h.max(blend(h, shoulder, grade));
        }
        let mut water = LAKE;
        if rise > 0 && high < 22. {
            let level = LAKE + i32::from(rise);
            let rim = level as f32 + high.clamp(-10., 6.) * 0.64 - 0.65;
            let rock = blend(rim, h, ramp(0., 22., high));
            // Where the channels overlap, drop the bed first. The last wet cells form a curtain.
            let spill = (1. - ramp(0., 6., bank)) * ramp(-2.5, -0.9, high - bank * 0.6);
            h = blend(rock, h, spill);
            if high <= 0. {
                water = level;
                h = h.min((level - 1) as f32);
            }
        }
        let ground = if h > 122. {
            h.round().min(506.) as i32
        } else {
            trail_height(x, z, h, bank, fine)
        };
        (ground, water)
    }
}

// Share the drainage network between workers. The per-thread cache also serves slope probes.
struct Cache {
    map: Arc<Atlas>,
    heights: Vec<(i32, i32, (i32, i32))>,
}
impl Cache {
    fn new(seed: u32, foothills: bool) -> Self {
        static MAPS: Mutex<Vec<Weak<Atlas>>> = Mutex::new(Vec::new());
        let mut list = MAPS.lock().unwrap();
        list.retain(|m| m.strong_count() > 0);
        let map = list
            .iter()
            .filter_map(Weak::upgrade)
            .find(|m| m.seed == seed && m.foothills == foothills)
            .unwrap_or_else(|| {
                let (massifs, rivers) = massifs::Massifs::new(seed, foothills);
                let m = Arc::new(Atlas {
                    seed,
                    foothills,
                    massifs,
                    rivers,
                });
                list.push(Arc::downgrade(&m));
                m
            });
        Self {
            map,
            heights: vec![(i32::MIN, i32::MIN, (0, 0)); 128 * 128],
        }
    }
}
thread_local! {static CACHE:RefCell<Option<Cache>>=const{RefCell::new(None)};}
fn profile(seed: u32, x: i32, z: i32, foothills: bool) -> (i32, i32) {
    CACHE.with_borrow_mut(|slot| {
        if slot
            .as_ref()
            .is_none_or(|c| c.map.seed != seed || c.map.foothills != foothills)
        {
            *slot = Some(Cache::new(seed, foothills));
        }
        let cache = slot.as_mut().unwrap();
        let h = &mut cache.heights[((z & 127) * 128 + (x & 127)) as usize];
        if (h.0, h.1) != (x, z) {
            let (u, v) = (x - HOME, z - HOME);
            let edge = u.abs().max(v.abs());
            let local = || cache.map.sample(u as f32, v as f32);
            let terrain = if edge <= 8224 {
                local()
            } else {
                let far = frontier::sample(seed, u, v);
                if edge >= 8950 {
                    far
                } else {
                    let t = ramp(8224., 8950., edge as f32);
                    let near = local();
                    let mix = |a: i32, b: i32| blend(a as f32, b as f32, t).round() as i32;
                    (mix(near.0, far.0), mix(near.1, far.1))
                }
            };
            *h = (x, z, terrain);
        }
        h.2
    })
}

pub(super) fn height(seed: u32, x: i32, z: i32, foothills: bool) -> i32 {
    profile(seed, x, z, foothills).0
}
#[cfg_attr(not(feature = "engine"), allow(dead_code))]
pub(crate) fn biome(seed: u32, x: i32, z: i32, foothills: bool) -> &'static str {
    let (h, water) = profile(seed, x, z, foothills);
    if water > LAKE && h < water {
        return "Upland spring";
    }
    climate(seed, x, z, foothills).region(h, foothills).name
}

type Tree = Option<(i32, [i32; 7], u16)>;
type Root = Option<(u32, i32, i32, bool, Tree)>;
thread_local! {static ROOTS:RefCell<Vec<Root>>=RefCell::new(vec![None;256]);}
fn root(s: u32, u: i32, v: i32, h: u32, at: &dyn Fn(i32, i32) -> i32, foothills: bool) -> Tree {
    ROOTS.with_borrow_mut(|roots| {
        let slot = &mut roots[(((u >> 2) & 15) + 16 * ((v >> 2) & 15)) as usize];
        if let Some((seed, x, z, mode, result)) = *slot
            && (seed, x, z, mode) == (s, u, v, foothills)
        {
            return result;
        }
        let tree = (|| {
            let steep = |x, z| {
                (at(x + 1, z) - at(x - 1, z))
                    .abs()
                    .max((at(x, z + 1) - at(x, z - 1)).abs())
                    >= 4
            };
            let cl = climate(s, u, v, foothills);
            let y = at(u, v);
            let biome = cl.stand(y, hash(s, u, 441, v), foothills);
            if unit(h) > cl.density(biome, y, foothills) {
                return None;
            }
            let min = if biome.herb == 5 { 40 } else { 41 };
            if !(min..if foothills { 168 } else { 87 }).contains(&y)
                || steep(u, v)
                || profile(s, u, v, foothills).1 > LAKE
                || (y < 128 && caverns::carve(s, u, v, y) & (1 << y) != 0)
            {
                return None;
            }
            let (size, layers) = biome.canopy(h);
            let crown = y + size;
            Some((crown, layers, biome.leaf))
        })();
        *slot = Some((s, u, v, foothills, tree));
        tree
    })
}

pub(super) fn column(
    s: u32,
    x: i32,
    z: i32,
    id: &dyn Fn(&str) -> u16,
    at: &dyn Fn(i32, i32) -> i32,
    foothills: bool,
) -> Column {
    let top = at(x, z);
    let n = |k, d| field(s ^ k, x as f32, z as f32, d);
    let steep = |x, z| {
        (at(x + 1, z) - at(x - 1, z))
            .abs()
            .max((at(x, z + 1) - at(x, z - 1)).abs())
            >= 4
    };
    let grit = n(97, 9.) + n(20, 3.) * 0.4;
    let waterline = profile(s, x, z, foothills).1;
    let cl = climate(s, x, z, foothills);
    let region = cl.region(top, foothills);
    let caves = if waterline > LAKE {
        0
    } else {
        caverns::carve(s, x, z, top)
    };
    let mouth = top < 128 && (caves >> top) & 1 != 0;
    let wet = region.herb == 5 && top <= 45;
    let fold = n(573, 62.);
    let soil = if foothills {
        cl.soil(region, top, fold, grit)
    } else {
        region.soil
    };
    let desert = soil == "sand";
    let cliff = top > 48 && steep(x, z);
    let (alpine, snow) = if foothills {
        cl.exposure(top, cliff, fold, grit)
    } else {
        let alpine = top as f32 > 96. + n(573, 62.) * 10. + grit * 6.;
        let snow = top as f32 > 178. + n(772, 132.) * 26. + grit * 17.
            && (!cliff || top > 304 + (grit * 43.) as i32);
        (alpine, snow)
    };
    let beach = top <= LAKE || (top == LAKE + 1 && grit + n(617, 34.) > -0.05);
    let material = if snow {
        "snow"
    } else if cliff || alpine {
        if n(171, 85.) + grit * 0.22 > 0.32 {
            "stone"
        } else {
            "granite"
        }
    } else if wet && top >= LAKE - 2 {
        if top <= LAKE { "dirt" } else { "moss" }
    } else if beach || desert {
        "sand"
    } else {
        soil
    };
    let mut c = Column {
        top,
        ground: top,
        trunk_end: top,
        surface: id(material),
        subsurface: id(if cliff || alpine {
            "granite"
        } else if desert || (beach && !wet) {
            "sand"
        } else {
            "dirt"
        }),
        stone: id("stone"),
        waterline,
        region,
        caves,
        water: if top < waterline { id("water") } else { 0 },
        wood: id("wood"),
        leaves: id("leaves"),
        rock: !mouth
            && top >= waterline
            && !desert
            && !beach
            && !alpine
            && !cliff
            && grit > 0.18
            && hash(s, x, 3, z).is_multiple_of(173),
        crowns: [0; 3],
    };
    if top > (if foothills { 183 } else { 98 }) || top < 36 {
        return c;
    }
    let mut nearest = 11;
    // Roots are shared across column boundaries. Slopes at the outer roots need a four-cell halo.
    for b in (z - 3).div_euclid(4)..=(z + 3).div_euclid(4) {
        for a in (x - 3).div_euclid(4)..=(x + 3).div_euclid(4) {
            let h = hash(s ^ 979, a, 0, b);
            let u = a * 4 + (h & 3) as i32;
            let v = b * 4 + ((h >> 2) & 3) as i32;
            let d = (x - u).pow(2) + (z - v).pow(2);
            if d > 10 || ((u - HOME).abs() < 25 && (v - HOME + 16).abs() < 39) {
                continue;
            }
            let Some((crown, layers, leaf)) = root(s, u, v, h, at, foothills) else {
                continue;
            };
            if foothills && d < nearest && layers.iter().any(|&r| d <= r) {
                nearest = d;
                c.region.leaf = leaf;
            }
            if d == 0 {
                c.trunk_end = crown;
            }
            for (i, r) in layers.into_iter().enumerate() {
                if d <= r {
                    let cy = crown as usize + i - 4;
                    c.crowns[cy / 64] |= 1 << (cy % 64);
                }
            }
        }
    }
    c
}

#[cfg_attr(not(feature = "engine"), allow(dead_code))]
pub(crate) fn plant(s: u32, x: i32, z: i32, herb: u8) -> Option<(u16, u32)> {
    let h = hash(s, x, 662, z);
    if h % 7 > 1 {
        return None;
    }
    let patch = field(s ^ 352, x as f32, z as f32, 15.);
    if unit(h) > 0.20 + patch * 0.53 {
        return None;
    }
    let color = hash(s, x.div_euclid(7), 37, z.div_euclid(7));
    Some((
        if herb != 5 { 39 } else { 40 },
        match herb {
            2 => 1,
            3 => 2,
            4 => 3,
            6 => 0,
            _ if h & 64 == 0 => h & 3,
            _ => color & 3,
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::super::{Worldgen, builtin_id, fill_infinite_page_cached, sample_infinite};
    use super::*;

    fn block(name: &str) -> u16 {
        match name {
            "water" => 28,
            "snow" => 17,
            "granite" => 18,
            "bracken" => 16,
            "moss" => 15,
            _ => builtin_id(name),
        }
    }

    #[test]
    fn forested_slopes_and_canopies_above_the_first_slab() {
        let seed = 15679;
        let at = |x, z| height(seed, x, z, true);
        let (mut hills, mut bare, mut steep, mut upper) = (0, 0, 0, 0);
        for x in (HOME - 2500..HOME + 2500).step_by(16) {
            for z in (HOME - 2500..HOME + 2500).step_by(16) {
                let y = at(x, z);
                if !(80..=190).contains(&y) {
                    continue;
                }
                let c = column(seed, x, z, &block, &at, true);
                hills += 1;
                bare += i32::from(matches!(c.sample(y), 1 | 18));
                steep += i32::from((at(x + 8, z) - y).abs().max((at(x, z + 8) - y).abs()) >= 8);
                if c.upper_leaves() != 0 {
                    upper += 1;
                }
                for h in 128..192 {
                    let leaves = c.upper_leaves() & (1 << (h - 128)) != 0;
                    assert_eq!(leaves, c.sample(h) == 6);
                    assert_eq!(h <= c.upper_solid() || leaves, c.sample(h) != 0);
                }
            }
        }
        assert!(
            hills > 5000 && upper > 50,
            "{hills} hill columns, {upper} high crowns"
        );
        assert!(
            bare * 5 < hills && steep * 4 < hills,
            "{bare} exposed and {steep} steep out of {hills}"
        );
    }

    #[test]
    fn open_bridge_and_shore_at_camp() {
        for seed in [15679, 23598, 772951, 12345] {
            for z in -122..=-45 {
                assert!(
                    (-17..=55).any(|x| height(seed, HOME + x, HOME + z, true) < LAKE),
                    "seed {seed}, z {z}"
                );
            }
            for (x, z, y) in [(0, -12, 44), (-48, -85, 44), (68, -136, 52), (-6, -205, 53)] {
                assert_eq!(
                    height(seed, HOME + x, HOME + z, true),
                    y,
                    "seed {seed}, at {x},{z}"
                );
            }
        }
    }

    #[test]
    fn spring_falls_into_the_lower_channel() {
        let seed = 15679;
        let mut curtain = false;
        for dz in -331..-310 {
            for dx in -78..-56 {
                let (x, z) = (HOME + dx, HOME + dz);
                let (ground, water) = profile(seed, x, z, true);
                if ground >= LAKE || water < LAKE + 20 {
                    continue;
                }
                let c = column(seed, x, z, &block, &|x, z| height(seed, x, z, true), true);
                assert!((LAKE..=water).all(|y| c.sample(y) == 28));
                assert_eq!(c.sample(water + 1), 0);
                curtain |= [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().any(|&(a, b)| {
                    let (h, w) = profile(seed, x + a, z + b, true);
                    h < LAKE && w == LAKE
                });
            }
        }
        assert!(curtain);
    }

    #[test]
    fn ridges_trees_and_banks_match_queries_and_cubic_pages() {
        let wg = Worldgen::parse(
            &["noise ranges scale 112 octaves 3 amplitude 44 seed 11".into()],
            &[],
            &[],
        )
        .unwrap();
        for (cx, cz) in [(256, 252), (214, 258), (299, 302)] {
            let mut cache = std::collections::BTreeMap::new();
            for cy in (0..16).rev() {
                let mut page = [0; 32768];
                fill_infinite_page_cached(&wg, &block, 15679, [cx, cy, cz], &mut page, &mut cache);
                for dx in [0, 1, 6, 13, 23, 30, 31] {
                    for dz in [0, 7, 15, 25, 31] {
                        let x = cx * 32 + dx;
                        let z = cz * 32 + dz;
                        let c = column(
                            15679,
                            x,
                            z,
                            &block,
                            &|a, b| height(15679, a, b, false),
                            false,
                        );
                        for dy in 0..32 {
                            let y = cy * 32 + dy;
                            let id = page[((dz * 32 + dy) * 32 + dx) as usize];
                            assert_eq!(id, sample_infinite(&wg, 15679, [x, y, z], &block));
                            if y >= 128 {
                                assert_eq!(id != 0, y <= c.ground);
                                continue;
                            }
                            assert_eq!(id != 0, c.occupancy() & (1 << y) != 0);
                            assert_eq!(id == 6, c.foliage() & (1 << y) != 0);
                        }
                    }
                }
            }
        }
    }
}
