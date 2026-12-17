//! Biome regions for version 2 domains: patches of a bounded size, a rare
//! biome in every region, pairs that never touch, and a chosen biome at
//! the world's origin.
//!
//! A region is a square `size` cells across, split into `sites` by `sites`
//! lattice cells. Each lattice cell holds one site, jittered by at most
//! `jitter` of the spacing, and a column takes the biome of the site
//! nearest it after a bounded warp. With jitter held under a fifth of the
//! spacing, no two sites sit closer than 0.6 spacing and every column lies
//! within 0.7 √2 spacing of one, so no patch is smaller than a disk of
//! 0.3 spacing before warp, and only the eight sites around a site can
//! border it.
//!
//! A region's plan is a pure function of the seed and its coordinates.
//! First every site reads the climate chart at its own spot. Then the
//! region keeps one site for each rare biome, reusing one that already has
//! it, and the site that owns the origin keeps the spawn biome. Last, a
//! site that borders a biome it must stay apart from yields to the buffer
//! biome, unless it is kept and its neighbour is not, or its neighbour
//! ranks lower. That last pass reads the first pass of the regions around,
//! never their last pass, so no plan waits on itself and any page reads the
//! same biome at any column in any order.

use super::{Fbm, Graph, hash, unit};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

/// Region plans kept between pages, per pass.
const CACHED: usize = 1 << 12;

type Key = (i32, i32);

#[derive(Debug)]
pub struct Regions {
    /// Cells across one lattice cell.
    spacing: i32,
    /// Lattice cells across one region.
    sites: i32,
    jitter: f64,
    warp: Option<(Fbm, f64)>,
    seed: u32,
    rare: Vec<usize>,
    spawn: Option<usize>,
    apart: Vec<(usize, usize)>,
    buffer: Option<usize>,
    first: Mutex<BTreeMap<Key, Arc<Vec<Site>>>>,
    last: Mutex<BTreeMap<Key, Arc<Vec<usize>>>>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Site {
    biome: usize,
    kept: bool,
}

fn remember<V: Clone>(map: &Mutex<BTreeMap<Key, V>>, key: Key, make: impl FnOnce() -> V) -> V {
    if let Some(v) = map.lock().unwrap().get(&key) {
        return v.clone();
    }
    let v = make();
    let mut map = map.lock().unwrap();
    if map.len() >= CACHED {
        map.pop_first();
    }
    map.insert(key, v.clone());
    v
}

/// What a `regions` block asks for, checked and named by biome index.
pub struct Settings {
    pub size: i32,
    pub sites: i32,
    pub jitter: f64,
    pub warp: f64,
    pub seed: u32,
    pub rare: Vec<usize>,
    pub spawn: Option<usize>,
    pub apart: Vec<(usize, usize)>,
    pub buffer: Option<usize>,
}

impl Regions {
    pub fn new(s: Settings) -> Result<Self, String> {
        if !(64..=4096).contains(&s.size) {
            return Err("size is 64 to 4096 cells".into());
        }
        if !(1..=16).contains(&s.sites) || s.size % s.sites != 0 || s.size / s.sites < 16 {
            return Err(
                "sites is 1 to 16 and splits size evenly into cells at least 16 across".into(),
            );
        }
        let spacing = s.size / s.sites;
        if !(0.0..=0.2).contains(&s.jitter) {
            return Err("jitter is 0 to 0.2 of the spacing".into());
        }
        let most = f64::from(spacing) / 8.0;
        if !(0.0..=most).contains(&s.warp) {
            return Err(format!(
                "warp is 0 to {most} cells here, an eighth of the site spacing"
            ));
        }
        let kept = s.rare.len() + usize::from(s.spawn.is_some());
        if kept > (s.sites * s.sites) as usize {
            return Err("each region needs a site for every rare biome and the spawn".into());
        }
        let warp = (s.warp > 0.0).then(|| {
            (
                Fbm {
                    scale: f64::from(spacing) / 2.0,
                    octaves: 2,
                    persistence: 0.5,
                    lacunarity: 2.0,
                    seed: s.seed ^ 0x2545_f491,
                },
                s.warp,
            )
        });
        Ok(Self {
            spacing,
            sites: s.sites,
            jitter: s.jitter,
            warp,
            seed: s.seed,
            rare: s.rare,
            spawn: s.spawn,
            apart: s.apart,
            buffer: s.buffer,
            first: Mutex::default(),
            last: Mutex::default(),
        })
    }

    /// Where the site of lattice cell `(i, j)` sits.
    fn site(&self, i: i32, j: i32) -> [f64; 2] {
        let s = f64::from(self.spacing);
        let off = |k: i32| (unit(hash(self.seed, i, j, k)) * 2.0 - 1.0) * self.jitter;
        [
            (f64::from(i) + 0.5 + off(0)) * s,
            (f64::from(j) + 0.5 + off(1)) * s,
        ]
    }

    /// The lattice cell whose site is nearest `(x, z)` after the warp.
    fn owner(&self, x: f64, z: f64) -> Key {
        let (x, z) = match &self.warp {
            Some((f, strength)) => (
                x + f.sample(x, None, z) * strength,
                z + f.sample(x - 389.0, None, z + 743.0) * strength,
            ),
            None => (x, z),
        };
        let s = f64::from(self.spacing);
        let (ci, cj) = ((x / s).floor() as i32, (z / s).floor() as i32);
        let mut best = (f64::INFINITY, (ci, cj));
        for i in ci - 1..=ci + 1 {
            for j in cj - 1..=cj + 1 {
                let [sx, sz] = self.site(i, j);
                let d = (sx - x).powi(2) + (sz - z).powi(2);
                if d < best.0 {
                    best = (d, (i, j));
                }
            }
        }
        best.1
    }

    fn region(&self, (i, j): Key) -> Key {
        (i.div_euclid(self.sites), j.div_euclid(self.sites))
    }

    fn local(&self, (i, j): Key) -> usize {
        (i.rem_euclid(self.sites) * self.sites + j.rem_euclid(self.sites)) as usize
    }

    /// Which of two neighbouring sites keeps its biome when they must stay
    /// apart.
    fn outranks(&self, a: (Key, Site), b: (Key, Site)) -> bool {
        let rank = |(k, s): (Key, Site)| (s.kept, hash(self.seed, k.0, k.1, 7), k);
        rank(a) > rank(b)
    }
}

impl Graph {
    /// The biome a regions domain gives the column at `(x, z)`.
    pub(super) fn region_pick(&self, d: usize, r: &Regions, x: f64, z: f64) -> usize {
        let site = r.owner(x, z);
        self.region_last(d, r, r.region(site))[r.local(site)]
    }

    /// Climate, rare quota and spawn for every site of one region.
    fn region_first(&self, d: usize, r: &Regions, key: Key) -> Arc<Vec<Site>> {
        remember(&r.first, key, || {
            let n = r.sites;
            let spawn = r.spawn.map(|b| (b, r.owner(0.0, 0.0)));
            let mut sites: Vec<Site> = (0..n * n)
                .map(|k| {
                    let [x, z] = r.site(key.0 * n + k / n, key.1 * n + k % n);
                    Site {
                        biome: self.climate_pick(d, x, z),
                        kept: false,
                    }
                })
                .collect();
            if let Some((b, owner)) = spawn
                && r.region(owner) == key
            {
                sites[r.local(owner)] = Site {
                    biome: b,
                    kept: true,
                };
            }
            // Rare sites in an order fixed by the seed, so the choice moves
            // with the world and not with the list.
            let mut order: Vec<usize> = (0..sites.len()).collect();
            order.sort_by_key(|&k| (hash(r.seed, key.0, key.1, k as i32 + 11), k));
            for &b in &r.rare {
                let free = |s: &Site| !s.kept;
                let k = order
                    .iter()
                    .copied()
                    .find(|&k| free(&sites[k]) && sites[k].biome == b)
                    .or_else(|| order.iter().copied().find(|&k| free(&sites[k])))
                    .expect("checked on load: a site for every rare biome");
                sites[k] = Site {
                    biome: b,
                    kept: true,
                };
            }
            Arc::new(sites)
        })
    }

    /// Every site of one region after pairs that must stay apart are split.
    fn region_last(&self, d: usize, r: &Regions, key: Key) -> Arc<Vec<usize>> {
        remember(&r.last, key, || {
            let n = r.sites;
            let first = |k: Key| self.region_first(d, r, r.region(k))[r.local(k)];
            let apart = |a: usize, b: usize| {
                r.apart
                    .iter()
                    .any(|&(x, y)| (x, y) == (a, b) || (y, x) == (a, b))
            };
            (0..n * n)
                .map(|k| {
                    let at = (key.0 * n + k / n, key.1 * n + k % n);
                    let me = first(at);
                    let yields = (-1..=1).any(|di| {
                        (-1..=1).any(|dj| {
                            let nb = (at.0 + di, at.1 + dj);
                            let them = first(nb);
                            nb != at
                                && apart(me.biome, them.biome)
                                && !r.outranks((at, me), (nb, them))
                        })
                    });
                    match (yields, r.buffer) {
                        (true, Some(b)) => b,
                        _ => me.biome,
                    }
                })
                .collect::<Vec<_>>()
                .into()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::cubic::Page;
    use super::super::{parse, tests::blocks};
    use super::*;

    /// Four biomes over a quick temperature field, so neighbouring sites
    /// often disagree; crystal's climate never wins by itself.
    fn world(regions: &str) -> String {
        let land = |name: &str, t: &str, top: i32, block: &str| {
            format!(
                r#"{{"name": "{name}", "temperature": {t},
                  "terrain": {{"type": "less", "inputs": [{{"type": "y"}}, {top}]}},
                  "materials": {{"type": "solidity", "solid": "{block}"}}}}"#
            )
        };
        format!(
            r#"{{"version": 2, "transition": 8,
              "climate": {{"temperature": {{"type": "noise2d", "scale": 96, "seed": "heat"}}, "moisture": 0}},
              "biomes": [{}, {}, {}, {}],
              "regions": {regions}}}"#,
            land("plains", "[-0.2, 0.2]", 12, "grass"),
            land("desert", "[0.2, 1]", 8, "sand"),
            land("snow", "[-1, -0.2]", 8, "stone"),
            land("crystal", "[5, 6]", 16, "wood"),
        )
    }

    const PLANNED: &str = r#"{"size": 512, "sites": 4, "jitter": 0.1, "warp": 16,
        "rare": ["crystal"], "spawn": "plains", "apart": [["desert", "snow"]], "buffer": "plains"}"#;

    /// Every column's biome from -512 to 511 on both axes.
    fn labels(g: &Graph) -> Vec<Vec<usize>> {
        (-512..512)
            .map(|x| {
                (-512..512)
                    .map(|z| g.pick(0, f64::from(x), f64::from(z)))
                    .collect()
            })
            .collect()
    }

    fn name(g: &Graph, b: usize) -> &str {
        &g.biomes[b].name
    }

    /// Pairs of 4-neighbour columns where desert meets snow.
    fn touching(g: &Graph, l: &[Vec<usize>]) -> usize {
        let pair = |a: usize, b: usize| {
            let mut p = [name(g, a), name(g, b)];
            p.sort();
            p == ["desert", "snow"]
        };
        let mut n = 0;
        for x in 0..l.len() {
            for z in 0..l.len() {
                n += usize::from(x + 1 < l.len() && pair(l[x][z], l[x + 1][z]));
                n += usize::from(z + 1 < l.len() && pair(l[x][z], l[x][z + 1]));
            }
        }
        n
    }

    /// For each of the four 512-cell regions in the window, whether it
    /// holds `biome`.
    fn holds(g: &Graph, l: &[Vec<usize>], biome: &str) -> Vec<bool> {
        (0..4)
            .map(|q| {
                let (x0, z0) = ((q / 2) * 512, (q % 2) * 512);
                (x0..x0 + 512).any(|x| (z0..z0 + 512).any(|z| name(g, l[x][z]) == biome))
            })
            .collect()
    }

    /// The smallest patch of one biome, counting only patches that stay
    /// clear of the window's edge.
    fn smallest(l: &[Vec<usize>]) -> usize {
        let n = l.len();
        let mut seen = vec![vec![false; n]; n];
        let mut least = usize::MAX;
        for x in 0..n {
            for z in 0..n {
                if seen[x][z] {
                    continue;
                }
                let (mut stack, mut size, mut edge) = (vec![(x, z)], 0, false);
                seen[x][z] = true;
                while let Some((a, b)) = stack.pop() {
                    size += 1;
                    edge |= a == 0 || b == 0 || a == n - 1 || b == n - 1;
                    let around = [
                        (a.wrapping_sub(1), b),
                        (a + 1, b),
                        (a, b.wrapping_sub(1)),
                        (a, b + 1),
                    ];
                    for (c, d) in around {
                        if c < n && d < n && !seen[c][d] && l[c][d] == l[a][b] {
                            seen[c][d] = true;
                            stack.push((c, d));
                        }
                    }
                }
                if !edge {
                    least = least.min(size);
                }
            }
        }
        least
    }

    #[test]
    fn every_region_holds_the_rare_biome_and_the_pairs_never_touch() {
        for seed in 1..=3 {
            let g = parse(&world(PLANNED), seed, &blocks).unwrap();
            let l = labels(&g);
            assert_eq!(holds(&g, &l, "crystal"), [true; 4], "seed {seed}");
            assert_eq!(touching(&g, &l), 0, "seed {seed}");
            // The spawn biome holds the origin column.
            assert_eq!(name(&g, l[512][512]), "plains", "seed {seed}");
            // No patch below a quarter of a site's square, warp and all.
            let least = smallest(&l);
            assert!(least >= 128 * 128 / 4, "seed {seed}: a patch of {least}");
        }
    }

    #[test]
    fn without_the_plan_the_guarantees_fail() {
        // Climate alone never picks crystal and lets desert meet snow.
        let g = parse(&world(r#"{"warp": 16}"#), 1, &blocks).unwrap();
        let l = labels(&g);
        assert_eq!(holds(&g, &l, "crystal"), [false; 4]);
        assert!(touching(&g, &l) > 0);
    }

    #[test]
    fn pages_across_region_seams_agree_in_any_order() {
        let a = parse(&world(PLANNED), 5, &blocks).unwrap();
        let b = parse(&world(PLANNED), 5, &blocks).unwrap();
        // Pages either side of x = -1/0 and x = 511/512, and the same in z.
        let pages: Vec<[i32; 3]> = [-1, 0, 15, 16]
            .into_iter()
            .flat_map(|x| [-1, 0, 15, 16].map(|z| [x, 0, z]))
            .collect();
        let first: Vec<Page> = pages.iter().map(|p| a.page(1, *p).unwrap()).collect();
        for (p, page) in pages.iter().zip(&first).rev() {
            assert_eq!(&b.page(1, *p).unwrap(), page, "page {p:?}");
        }
        for x in [-1, 0, 511, 512] {
            for z in [-1, 0, 511, 512] {
                assert_eq!(a.biome_weights(0, x, z), b.biome_weights(0, x, z));
            }
        }
    }

    #[test]
    fn regions_say_what_is_wrong() {
        let err = |r: &str| parse(&world(r), 1, &blocks).unwrap_err();
        let cases = [
            (r#"{"sites": 5}"#, "splits size evenly"),
            (r#"{"jitter": 0.3}"#, "jitter is 0 to 0.2"),
            (r#"{"warp": 20}"#, "warp is 0 to 16"),
            (
                r#"{"rare": ["gold"]}"#,
                "gold is not one of this domain's biomes",
            ),
            (r#"{"apart": [["desert", "snow"]]}"#, "needs a buffer"),
            (
                r#"{"apart": [["desert", "snow"]], "buffer": "snow"}"#,
                "buffer snow cannot",
            ),
            (
                r#"{"rare": ["crystal"], "spawn": "plains", "apart": [["crystal", "plains"]], "buffer": "desert"}"#,
                "crystal and plains are both kept",
            ),
            (
                r#"{"sites": 1, "rare": ["crystal"], "spawn": "plains"}"#,
                "a site for every",
            ),
        ];
        for (r, want) in cases {
            let e = err(r);
            assert!(e.contains("regions: ") && e.contains(want), "{r}: {e}");
        }
        let v1 = r#"{"biomes": [{"name": "a", "terrain": 1, "materials": "stone"}],
            "regions": {}}"#;
        assert!(
            parse(v1, 1, &blocks)
                .unwrap_err()
                .contains("set version to 2")
        );
    }
}
