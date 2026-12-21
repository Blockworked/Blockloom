//! Drainage for the whole map, with ridges, banks and vegetation sampled per block.
use super::{Column, LAKE, hash, smooth, unit};
use std::{
    cell::RefCell,
    cmp::Reverse,
    collections::BinaryHeap,
    sync::{Arc, Mutex, Weak},
};

const N: usize = 257;
const CELL: f32 = 64.;
const MID: usize = N * N / 2;
const HOME: i32 = 8208;

pub(super) fn blend(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}
pub(super) fn ramp(a: f32, b: f32, v: f32) -> f32 {
    smooth(((v - a) / (b - a)).clamp(0., 1.))
}
#[inline]
pub(super) fn field(seed: u32, x: f32, z: f32, scale: f32) -> f32 {
    // Rotate the lattice so long crests do not follow the grid.
    let u = (x * 0.8 + z * 0.6) / scale + 31.27;
    let v = (z * 0.8 - x * 0.6) / scale - 17.86;
    let a = u.floor() as i32;
    let b = v.floor() as i32;
    let at = |a, b| unit(hash(seed, a, 0, b)) * 2. - 1.;
    let f = smooth(u - a as f32);
    blend(
        blend(at(a, b), at(a + 1, b), f),
        blend(at(a, b + 1), at(a + 1, b + 1), f),
        smooth(v - b as f32),
    )
}

fn relief(s: u32, x: f32, z: f32) -> (f32, f32) {
    let coast = field(s ^ 870, x, z, 552.) + 0.32 * field(s ^ 208, x, z, 189.);
    let inland = blend(0.3, coast, ramp(230., 470., x.abs().max(z.abs())));
    let mass = field(s ^ 126, x, z, 266.) + 0.48 * field(s ^ 915, x, z, 126.);
    let wall = |a: f32, b: f32, w: f32, h: f32| 1. - ((x - a) / w).powi(2) - ((z - b) / h).powi(2);
    let flank = wall(-126., -165., 83., 143.)
        .max(wall(145., -214., 103., 132.))
        .max(wall(-38., -318., 136., 70.));
    let local = 1. - ramp(180., 360., x.abs().max((z + 100.).abs()));
    let mountains = ramp(-0.07, 0.68, mass).max(0.12 * ramp(-0.6, 0.2, mass));
    (inland, blend(mountains, flank.clamp(0., 1.), local))
}

#[derive(Clone, Copy)]
struct Reach {
    x: f32,
    z: f32,
    dx: f32,
    dz: f32,
    inv: f32,
    width: f32,
    delta: f32,
}
impl Reach {
    fn bank(self, x: f32, z: f32) -> f32 {
        let (x, z) = (x - self.x, z - self.z);
        let t = ((x * self.dx + z * self.dz) * self.inv).clamp(0., 1.);
        ((x - t * self.dx).powi(2) + (z - t * self.dz).powi(2)).sqrt()
            - (self.width + t * self.delta)
    }
}
struct Drainage {
    seed: u32,
    buckets: Vec<Vec<Reach>>,
}
fn bucket(a: f32) -> usize {
    ((a / CELL + 128.).floor() as usize).min(N - 1)
}
impl Drainage {
    fn new(seed: u32) -> Self {
        let mut map = Self {
            seed,
            buckets: vec![Vec::new(); N * N],
        };
        let mut sites = Vec::with_capacity(N * N);
        let mut elevation = Vec::with_capacity(N * N);
        let mut pending = BinaryHeap::new();
        let mut seen = vec![false; N * N];
        for (i, visited) in seen.iter_mut().enumerate() {
            let (a, b) = ((i % N) as i32 - 128, (i / N) as i32 - 128);
            let jitter = |k| (unit(hash(seed, a, k, b)) - 0.5) * 44.;
            let x = a as f32 * CELL + jitter(1);
            let z = b as f32 * CELL + jitter(2);
            let (land, mass) = relief(seed, x, z);
            let h = land * 23. + mass * 49. + field(seed ^ 41, x, z, 120.) * 6.;
            let height = if x.abs() < 165. && (-318. ..125.).contains(&z) {
                120.
            } else {
                h
            };
            let key = (height * 1000.) as i32;
            sites.push((x, z));
            elevation.push(key);
            if a.abs() == 128 || b.abs() == 128 || land < -0.54 {
                pending.push(Reverse((key, i)));
                *visited = true;
            }
        }
        // Priority flood finds spillways for depressions. Reverse traversal
        // then gives the catchment area feeding every reach.
        let mut downstream = vec![None; N * N];
        let mut order = Vec::new();
        while let Some(Reverse((height, i))) = pending.pop() {
            order.push(i);
            for z in (i / N).saturating_sub(1)..=(i / N + 1).min(N - 1) {
                for x in (i % N).saturating_sub(1)..=(i % N + 1).min(N - 1) {
                    let j = z * N + x;
                    if std::mem::replace(&mut seen[j], true) {
                        continue;
                    }
                    downstream[j] = Some(i);
                    pending.push(Reverse((elevation[j].max(height + 1), j)));
                }
            }
        }
        let mut area = vec![1u32; N * N];
        let outlet = MID + N * 4 + 1;
        area[outlet] += 56;
        for &i in order.iter().rev() {
            if let Some(j) = downstream[i] {
                area[j] += area[i];
            }
        }
        let width = |i: usize| {
            let w = (area[i] as f32).sqrt();
            let basin = if area[i] > 24 && hash(seed, i as i32, 19, 9).is_multiple_of(17) {
                26. + w.min(30.)
            } else {
                0.
            };
            (2.1 + w * 0.86).min(23.) + basin
        };
        for (i, next) in downstream.iter().enumerate() {
            if area[i] >= 12
                && let Some(j) = *next
            {
                map.add(sites[i], sites[j], width(i), width(j));
            }
        }
        // A spring above the watch road runs under the bridge and drains
        // through the starting lake into the same network as the wilderness.
        let stream = [
            (-67., -322., 3.),
            (-46., -254., 5.),
            (-47., -186., 5.),
            (-25., -148., 6.),
            (10., -110., 7.),
            (17., -81., 20.),
            (23., -63., 27.),
            (47., -39., 10.),
            (64., 12., 8.),
            (43., 77., 9.),
            (56., 145., 10.),
            (sites[outlet].0, sites[outlet].1, width(outlet)),
        ];
        for p in stream.windows(2) {
            let [(x, z, r), (a, b, w)] = [p[0], p[1]];
            map.add((x, z), (a, b), r, w);
        }
        map
    }
    fn add(&mut self, (x, z): (f32, f32), (a, b): (f32, f32), w: f32, r: f32) {
        let (dx, dz) = (a - x, b - z);
        let reach = Reach {
            x,
            z,
            dx,
            dz,
            inv: 1. / (dx * dx + dz * dz).max(0.01),
            width: w,
            delta: r - w,
        };
        let margin = w.max(r) + 48.;
        let range = |a: f32, b: f32| bucket(a.min(b) - margin)..=bucket(a.max(b) + margin);
        for j in range(z, b) {
            for i in range(x, a) {
                self.buckets[j * N + i].push(reach)
            }
        }
    }
    fn height(&self, x: f32, z: f32) -> i32 {
        let s = self.seed;
        let n = |salt, d| field(s ^ salt, x, z, d);
        let fine = n(501, 8.) * 1.35 + n(211, 3.6) * 0.64;
        let bend = ramp(10., 88., (z + 110.).abs().max((x - 10.).abs()));
        let u = x + bend * (n(47, 83.) * 18. + n(17, 27.) * 5. + fine);
        let v = z + bend * (n(87, 75.) * 16. + n(117, 25.) * 5.);
        let (land, mass) = relief(s, u, v);
        let shore = (land + 0.47) * 60. + n(912, 49.) * 5.;
        let mut bank = shore;
        for reach in &self.buckets[bucket(v) * N + bucket(u)] {
            bank = bank.min(reach.bank(u, v));
        }
        let roll = field(s ^ 41, u, v, 120.) * 8. + n(29, 45.) * 3.4;
        let grass = 49.5 + land * 7. + roll + fine;
        let mut h = grass.max(42. + fine * 0.6);
        if mass > 0. {
            let fold = field(s ^ 662, u, v, 76.) + n(303, 31.) * 0.26 + fine * 0.022;
            let spine = 1. - fold.abs().min(1.);
            let crag = field(s ^ 504, u, v, 32.) + n(97, 14.) * 0.45 + fine * 0.08;
            let bluff = ramp(0.37, 0.65, mass + crag * 0.15 + spine * 0.19);
            let rock = mass * (10. + spine * 33. + crag * 10. + fine * 0.89) + bluff * 17.;
            h += rock + mass * ramp(0.79, 1., spine) * 6.;
        }
        // Shallow shelves along low banks, narrow rock gorges in high country.
        let bed = 39.55 + (bank * 0.57).max(-15.) + fine * 0.38;
        h = blend(bed.min(h), h, ramp(0., 42. - mass * 27., bank));
        trail_height(x, z, h, bank, fine)
    }
}

pub(super) fn trail_height(x: f32, z: f32, mut h: f32, bank: f32, fine: f32) -> i32 {
    if (-84. ..=104.).contains(&x) && (-240. ..=29.).contains(&z) {
        let water = h;
        let mut trail = 44. + (-z - 91.).clamp(0., 95.) * 0.096 + fine * 0.46;
        for (a, b, y, r) in [
            (0., -12., 44., 18.),
            (-48., -85., 44., 13.),
            (68., -136., 52., 13.),
            (-6., -205., 53., 12.),
        ] {
            let f = 1. - ramp(r + 1., r + 22., (x - a).hypot(z - b));
            trail = blend(trail, y, f);
            h = blend(h, y, f);
        }
        for (a, b, c, d) in [
            (0., -12., -48., -85.),
            (-48., -85., 68., -136.),
            (68., -136., -6., -205.),
        ] {
            let (dx, dz) = (c - a, d - b);
            let t = (((x - a) * dx + (z - b) * dz) / (dx * dx + dz * dz)).clamp(0., 1.);
            h = blend(
                h,
                trail,
                1. - ramp(5., 26., (x - a - t * dx).hypot(z - b - t * dz)),
            );
        }
        h = blend(water, h, ramp(0., 6., bank));
    }
    h.round().clamp(12., 124.) as i32
}

// Share the map across mesh workers. Adjacent tree crowns reuse heights.
struct Cache {
    map: Arc<Drainage>,
    heights: Vec<(i32, i32, i32)>,
}
fn load(seed: u32) -> Cache {
    static MAPS: Mutex<Vec<Weak<Drainage>>> = Mutex::new(Vec::new());
    let mut list = MAPS.lock().unwrap();
    list.retain(|m| m.strong_count() > 0);
    let map = list
        .iter()
        .filter_map(Weak::upgrade)
        .find(|m| m.seed == seed)
        .unwrap_or_else(|| {
            let m = Arc::new(Drainage::new(seed));
            list.push(Arc::downgrade(&m));
            m
        });
    Cache {
        map,
        heights: vec![(i32::MIN, i32::MIN, 0); 64 * 64],
    }
}
thread_local! {static CACHE:RefCell<Option<Cache>>=const{RefCell::new(None)};}
pub(super) fn height(seed: u32, x: i32, z: i32) -> i32 {
    CACHE.with_borrow_mut(|slot| {
        if slot.as_ref().is_none_or(|c| c.map.seed != seed) {
            *slot = Some(load(seed));
        }
        let cache = slot.as_mut().unwrap();
        let h = &mut cache.heights[((z & 63) * 64 + (x & 63)) as usize];
        if (h.0, h.1) != (x, z) {
            *h = (x, z, cache.map.height((x - HOME) as f32, (z - HOME) as f32));
        }
        h.2
    })
}

pub(super) fn column(
    s: u32,
    x: i32,
    z: i32,
    id: &dyn Fn(&str) -> u16,
    at: &dyn Fn(i32, i32) -> i32,
) -> Column {
    let top = at(x, z);
    let n = |k, d| field(s ^ k, x as f32, z as f32, d);
    let grit = n(97, 9.) + n(20, 3.) * 0.35;
    let woodland = n(557, 103.) + n(37, 31.) * 0.52;
    let steep = top > 51
        && (at(x + 1, z) - at(x - 1, z))
            .abs()
            .max((at(x, z + 1) - at(x, z - 1)).abs())
            >= 4;
    let stone = steep || top as f32 > 85. + n(574, 43.) * 11. + grit * 5.;
    let snow = top as f32 > 103. + n(772, 63.) * 9. + grit * 4.;
    let beach = top <= LAKE || (top == LAKE + 1 && grit > -0.25);
    let material = if snow && (!steep || top > 115) {
        "snow"
    } else if stone {
        "granite"
    } else if beach {
        "sand"
    } else if woodland > 0.16 {
        "moss"
    } else if n(638, 85.) > 0.25 {
        "bracken"
    } else {
        "grass"
    };
    let mut c = Column {
        top,
        ground: top,
        trunk_end: top,
        surface: id(material),
        subsurface: id(if stone {
            "granite"
        } else if beach {
            "sand"
        } else {
            "dirt"
        }),
        stone: id("stone"),
        water: if top < LAKE { id("water") } else { 0 },
        wood: id("wood"),
        leaves: id("leaves"),
        rock: !stone && !beach && hash(s, x, 3, z).is_multiple_of(237),
        crowns: [0; 3],
        waterline: LAKE,
        caves: 0,
        region: Default::default(),
    };
    if top > 96 {
        return c;
    }
    // Each 4x4 lot owns a candidate. Neighbour columns consult the same
    // root even when a tree crosses a page or a biome edge.
    for b in (z - 2).div_euclid(4)..=(z + 2).div_euclid(4) {
        for a in (x - 2).div_euclid(4)..=(x + 2).div_euclid(4) {
            let h = hash(s ^ 979, a, 0, b);
            let u = a * 4 + (h & 3) as i32;
            let v = b * 4 + ((h >> 2) & 3) as i32;
            let d = (x - u).pow(2) + (z - v).pow(2);
            if d > 6 || ((u - HOME).abs() < 25 && (v - HOME + 16).abs() < 39) {
                continue;
            }
            let grove = field(s ^ 557, u as f32, v as f32, 103.)
                + field(s ^ 37, u as f32, v as f32, 31.) * 0.52;
            if unit(h) > 0.019 + 0.49 * ramp(-0.19, 0.51, grove) {
                continue;
            }
            let y = at(u, v);
            if !(42..86).contains(&y)
                || (at(u + 1, v) - at(u - 1, v))
                    .abs()
                    .max((at(u, v + 1) - at(u, v - 1)).abs())
                    >= 4
            {
                continue;
            }
            let fir = y > 64 || h & 112 == 0;
            let crown = y + 4 + ((h >> 8) % 4) as i32 + i32::from(fir) * 2;
            if d == 0 {
                c.trunk_end = crown;
            }
            let layers = if fir {
                [6, 2, 5, 2, 2, 0, 0]
            } else {
                [-1, -1, 5, 6, 5, 2, -1]
            };
            for (i, r) in layers.into_iter().enumerate() {
                if d <= r {
                    let y = crown as usize + i - 4;
                    c.crowns[y / 64] |= 1 << (y % 64);
                }
            }
        }
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bridges_cross_an_open_channel_and_masks_match_cells() {
        let id = |name: &str| {
            if name == "water" {
                28
            } else {
                super::super::builtin_id(name)
            }
        };
        for seed in [15679, 772951] {
            let sample = |x, z| column(seed, x, z, &id, &|a, b| height(seed, a, b));
            for z in -122..=-45 {
                assert!((-17..=55).any(|x| sample(HOME + x, HOME + z).sample(LAKE) == 28));
            }
            for z in (-270..300).step_by(13) {
                for x in (-355..370).step_by(17) {
                    let c = sample(HOME + x, HOME + z);
                    let mask = c.occupancy();
                    let foliage = c.foliage();
                    for y in 0..128 {
                        assert_eq!(mask & (1 << y) != 0, c.sample(y) != 0);
                        assert_eq!(foliage & (1 << y) != 0, c.sample(y) == 6);
                    }
                }
            }
        }
    }
}
