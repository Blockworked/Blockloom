//! How well a fit carries over: hidden recipes this tool never sees, each
//! told only by a stretch of land it made on one seed, then compared on
//! other seeds with yardsticks the fitting doesn't use.

use super::land::{Land, WATER};
use super::measure::Probe;
use super::recipe::Recipe;
use super::search::{Fit, Kinds, Place, Search, Sight, UNSEEN, land_of, look};
use super::stock::{self, Hints};
use crate::graphgen::prefab::Prefabs;
use crate::graphgen::{self, Graph};
use crate::grid::Block;
use blockloom_plugin_sdk::serde_json::{self, Value};
use std::collections::BTreeMap;

const NAMES: [&str; 13] = [
    "air", "stone", "dirt", "grass", "sand", "wood", "leaves", "snow", "moss", "gravel", "clay",
    "tuft", "water",
];

fn block(name: &str) -> Result<Block, String> {
    NAMES
        .iter()
        .position(|n| *n == name)
        .map(|n| n as Block)
        .ok_or_else(|| format!("no block called {name}"))
}

fn kinds() -> Kinds {
    Kinds {
        of: NAMES.iter().map(|n| (n.to_string(), *n == WATER)).collect(),
    }
}

/// A hidden world: its text and whether a stock kind is built like it.
pub struct Hidden {
    pub name: String,
    pub text: String,
    pub family: &'static str,
}

fn world(land: &str, surface: &str, sea: Option<i32>, props: &str) -> String {
    let empty = sea.map_or(String::new(), |s| {
        format!(r#", "empty": {{"type": "horizontal", "top": {s}, "material": "water"}}"#)
    });
    format!(
        r#"{{"version": 2, "climate": {{"temperature": 0, "moisture": 0}},
        "biomes": [{{"name": "all", "terrain": {{"type": "sum", "inputs": [{land}, {{"type": "multiply", "inputs": [-1, {{"type": "y"}}]}}]}},
        "materials": {{"type": "solidity", "solid": {{"type": "queue", "queue": [
          {{"type": "depth", "layers": [{{"thickness": 1, "material": {surface}}}, {{"thickness": 3, "material": "dirt"}}]}}, "stone"]}}{empty}}},
        "props": [{props}]}}]}}"#
    )
}

const TREES: &str = r#"{"positions": {"type": "triangular", "spacing": 10, "jitter": 0.6, "seed": "w"}, "on": ["grass"], "chance": 0.7,
  "prop": {"type": "tree", "trunk": "wood", "leaves": "leaves", "height": [4, 6]}}"#;

/// Twenty worlds: ten built much like a stock kind, ten that are not.
pub fn hidden() -> Vec<Hidden> {
    let mut out = Vec::new();
    let mut add = |name: &str, family, text: String| {
        out.push(Hidden {
            name: name.into(),
            family,
            text,
        });
    };
    let beach = r#"{"type": "queue", "queue": [{"type": "horizontal", "top": 34, "material": "sand"}, "grass"]}"#;
    let snow = r#"{"type": "queue", "queue": [{"type": "horizontal", "bottom": 62, "material": "snow"}, "grass"]}"#;
    let patches = r#"{"type": "queue", "queue": [{"type": "range", "density": {"type": "noise2d", "scale": 35, "octaves": 2, "seed": "q"}, "ranges": [{"from": 0.12, "material": "moss"}]}, "grass"]}"#;
    let fbm = |scale: i32, octaves: i32, rough: f64, seed: &str| {
        format!(
            r#"{{"type": "noise2d", "scale": {scale}, "octaves": {octaves}, "persistence": {rough}, "seed": "{seed}"}}"#
        )
    };
    let times = |by: f64, of: &str| format!(r#"{{"type": "multiply", "inputs": [{by}, {of}]}}"#);
    let sum = |parts: &[String]| format!(r#"{{"type": "sum", "inputs": [{}]}}"#, parts.join(", "));
    let ridge = |scale: i32, seed: &str| {
        format!(
            r#"{{"type": "normalize", "from_min": 0, "from_max": 0.6, "to_min": 1, "to_max": 0, "input": {{"type": "abs", "input": {}}}}}"#,
            fbm(scale, 2, 0.5, seed)
        )
    };
    let flat = |base: f64, rest: String| sum(&[format!("{base}"), rest]);

    add(
        "low meadow",
        "like",
        world(
            &flat(40.0, times(6.0, &fbm(90, 4, 0.4, "a"))),
            r#""grass""#,
            None,
            TREES,
        ),
    );
    add(
        "broken hills",
        "like",
        world(
            &flat(50.0, times(28.0, &fbm(120, 5, 0.6, "b"))),
            snow,
            None,
            "",
        ),
    );
    add(
        "lakes and beaches",
        "like",
        world(
            &flat(36.0, times(14.0, &fbm(70, 4, 0.45, "c"))),
            beach,
            Some(32),
            TREES,
        ),
    );
    add(
        "mossy downs",
        "like",
        world(
            &flat(44.0, times(12.0, &fbm(150, 3, 0.5, "d"))),
            patches,
            None,
            "",
        ),
    );
    add(
        "small bumps",
        "like",
        world(
            &flat(30.0, times(9.0, &fbm(28, 2, 0.5, "e"))),
            r#""grass""#,
            None,
            "",
        ),
    );
    add(
        "long ridges",
        "like",
        world(&flat(34.0, times(30.0, &ridge(110, "f"))), snow, None, ""),
    );
    add(
        "tight ridges",
        "like",
        world(
            &flat(30.0, times(16.0, &ridge(50, "g"))),
            r#""stone""#,
            None,
            "",
        ),
    );
    add(
        "table land",
        "like",
        world(
            &flat(
                40.0,
                times(
                    18.0,
                    &format!(
                        r#"{{"type": "clamp", "min": 0, "max": 1, "input": {}}}"#,
                        times(7.0, &fbm(90, 3, 0.45, "h"))
                    ),
                ),
            ),
            r#""sand""#,
            None,
            "",
        ),
    );
    add(
        "mounds in a mire",
        "like",
        world(
            &flat(
                28.0,
                times(
                    20.0,
                    r#"{"type": "max", "inputs": [0, {"type": "sum", "inputs": [0.55, {"type": "multiply", "inputs": [-1, {"type": "cell2d", "scale": 60, "jitter": 0.8, "seed": "i"}]}]}]}"#,
                ),
            ),
            r#""grass""#,
            Some(30),
            "",
        ),
    );
    add(
        "sand sea",
        "like",
        world(
            &flat(
                35.0,
                times(
                    14.0,
                    &format!(
                        r#"{{"type": "scale", "scale": [1, 1, 0.3], "input": {}}}"#,
                        ridge(45, "j")
                    ),
                ),
            ),
            r#""sand""#,
            None,
            "",
        ),
    );

    // Not one of the stock shapes: warps, two unlike scales, steps, cut
    // valleys, a slope across the map, two biomes, billows, craters.
    add(
        "warped folds",
        "unlike",
        world(
            &flat(
                45.0,
                times(
                    16.0,
                    &format!(
                        r#"{{"type": "warp", "scale": 60, "strength": 45, "seed": "wk", "input": {}}}"#,
                        fbm(80, 2, 0.5, "k")
                    ),
                ),
            ),
            r#""grass""#,
            None,
            TREES,
        ),
    );
    add(
        "mountains over plains",
        "unlike",
        world(
            &sum(&[
                "38".into(),
                times(3.0, &fbm(40, 3, 0.5, "l")),
                times(
                    60.0,
                    &format!(
                        r#"{{"type": "max", "inputs": [0, {{"type": "sum", "inputs": [-0.12, {}]}}]}}"#,
                        fbm(200, 3, 0.5, "m")
                    ),
                ),
            ]),
            snow,
            None,
            "",
        ),
    );
    add(
        "terraces",
        "unlike",
        world(
            &flat(
                40.0,
                format!(
                    r#"{{"type": "curve", "points": [[-14, -14], [-10, -12], [-9, -6], [-3, -4], [-2, 2], [4, 4], [5, 10], [11, 12], [14, 16]], "input": {}}}"#,
                    times(22.0, &fbm(130, 3, 0.45, "n"))
                ),
            ),
            r#""grass""#,
            None,
            "",
        ),
    );
    add(
        "cut valleys",
        "unlike",
        world(
            &sum(&[
                "50".into(),
                times(4.0, &fbm(60, 3, 0.5, "o")),
                times(
                    -18.0,
                    &format!(
                        r#"{{"type": "clamp", "min": 0, "max": 1, "input": {{"type": "sum", "inputs": [1, {}]}}}}"#,
                        times(
                            -9.0,
                            &format!(r#"{{"type": "abs", "input": {}}}"#, fbm(150, 2, 0.4, "p"))
                        )
                    ),
                ),
            ]),
            beach,
            Some(33),
            "",
        ),
    );
    add(
        "leaning coast",
        "unlike",
        world(
            &sum(&[
                "34".into(),
                r#"{"type": "multiply", "inputs": [0.09, {"type": "x"}]}"#.into(),
                times(6.0, &fbm(60, 4, 0.5, "q")),
            ]),
            beach,
            Some(33),
            "",
        ),
    );
    add(
        "billows",
        "unlike",
        world(
            &flat(
                36.0,
                times(
                    26.0,
                    &format!(r#"{{"type": "abs", "input": {}}}"#, fbm(75, 4, 0.5, "r")),
                ),
            ),
            patches,
            None,
            TREES,
        ),
    );
    add(
        "craters",
        "unlike",
        world(
            &sum(&[
                "42".into(),
                times(
                    14.0,
                    r#"{"type": "curve", "points": [[0, -1], [0.25, -0.8], [0.35, 0.4], [0.5, 0], [2, 0]], "input": {"type": "cell2d", "scale": 80, "jitter": 0.7, "seed": "s"}}"#,
                ),
                times(3.0, &fbm(30, 2, 0.5, "t")),
            ]),
            r#""stone""#,
            None,
            "",
        ),
    );
    add(
        "rough heath",
        "unlike",
        world(
            &sum(&[
                "40".into(),
                times(5.0, &fbm(16, 2, 0.6, "u")),
                times(10.0, &fbm(220, 1, 0.5, "v")),
            ]),
            patches,
            None,
            TREES,
        ),
    );
    add(
        "overhung cliffs",
        "unlike",
        world(
            &sum(&[
                "44".into(),
                times(14.0, &fbm(90, 3, 0.5, "x")),
                times(
                    12.0,
                    r#"{"type": "noise3d", "scale": 24, "octaves": 2, "seed": "y"}"#,
                ),
            ]),
            r#""grass""#,
            None,
            "",
        ),
    );
    add(
        "two countries",
        "unlike",
        format!(
            r#"{{"version": 2, "transition": 12, "climate": {{"temperature": {}, "moisture": 0}}, "biomes": [
         {{"name": "dry", "temperature": [-1, 0], "terrain": {{"type": "sum", "inputs": [38, {}, {{"type": "multiply", "inputs": [-1, {{"type": "y"}}]}}]}},
           "materials": {{"type": "solidity", "solid": {{"type": "queue", "queue": [{{"type": "depth", "layers": [{{"thickness": 4, "material": "sand"}}]}}, "stone"]}}}}}},
         {{"name": "green", "temperature": [0, 1], "terrain": {{"type": "sum", "inputs": [46, {}, {{"type": "multiply", "inputs": [-1, {{"type": "y"}}]}}]}},
           "materials": {{"type": "solidity", "solid": {{"type": "queue", "queue": [{{"type": "depth", "layers": [{{"thickness": 1, "material": "grass"}}, {{"thickness": 3, "material": "dirt"}}]}}, "stone"]}}}},
           "props": [{TREES}]}}]}}"#,
            fbm(120, 2, 0.5, "z"),
            times(4.0, &fbm(50, 2, 0.5, "za")),
            times(18.0, &fbm(60, 4, 0.5, "zb"))
        ),
    );
    out
}

fn compiled(text: &str, seed: i64) -> Graph {
    let doc: Value = serde_json::from_str(text).unwrap();
    graphgen::draft(&doc, seed, &block, &Prefabs::default())
        .unwrap_or_else(|e| panic!("{e}: {text}"))
}

/// Yardsticks the fitting never reads: how big connected lowlands and
/// highlands are, how far a straight walk goes before a wall, how many
/// separate summits there are, how the land's power falls with size, and
/// how the covers' patches break up.
fn yardsticks(land: &Land) -> Vec<f64> {
    let [w, d] = land.size;
    let h: Vec<f64> = land.spots.iter().map(|s| s.height.unwrap_or(0.0)).collect();
    let mut sorted = h.clone();
    sorted.sort_by(f64::total_cmp);
    let q = |f: f64| sorted[((sorted.len() - 1) as f64 * f) as usize];
    let blobs = |keep: &dyn Fn(usize) -> bool| -> (f64, f64) {
        let mut seen = vec![false; h.len()];
        let (mut count, mut biggest, mut total) = (0usize, 0usize, 0usize);
        for s in 0..h.len() {
            if seen[s] || !keep(s) {
                continue;
            }
            let (mut open, mut size) = (vec![s], 0);
            seen[s] = true;
            while let Some(i) = open.pop() {
                size += 1;
                let (x, z) = (i % w, i / w);
                let near = [
                    (x > 0).then(|| i - 1),
                    (x + 1 < w).then(|| i + 1),
                    (z > 0).then(|| i - w),
                    (z + 1 < d).then(|| i + w),
                ];
                for n in near.into_iter().flatten() {
                    if !seen[n] && keep(n) {
                        seen[n] = true;
                        open.push(n);
                    }
                }
            }
            total += size;
            biggest = biggest.max(size);
            count += usize::from(size >= 6);
        }
        (
            (count as f64 + 1.0).ln(),
            biggest as f64 / total.max(1) as f64,
        )
    };
    let mid = (q(0.1) + q(0.9)) / 2.0;
    let high = blobs(&|i| h[i] > mid);
    let low = blobs(&|i| h[i] <= mid);
    // A straight walk along x that may climb one block at a time.
    let mut walks = Vec::new();
    for z in (0..d).step_by(4) {
        let mut run = 0.0;
        for x in 1..w {
            run += 1.0;
            if (h[z * w + x] - h[z * w + x - 1]).abs() > 1.0 {
                walks.push(run);
                run = 0.0;
            }
        }
        walks.push(run);
    }
    let walk = (walks.iter().map(|r| r * r).sum::<f64>() / walks.iter().sum::<f64>()).ln();
    // Power left after averaging over blocks of 4, 16 and 32.
    let power = |n: usize| {
        let mut means = Vec::new();
        for z in (0..d + 1 - n).step_by(n) {
            for x in (0..w + 1 - n).step_by(n) {
                let mut s = 0.0;
                for dz in 0..n {
                    for dx in 0..n {
                        s += h[(z + dz) * w + x + dx];
                    }
                }
                means.push(s / (n * n) as f64);
            }
        }
        let m = means.iter().sum::<f64>() / means.len() as f64;
        (means.iter().map(|v| (v - m).powi(2)).sum::<f64>() / means.len() as f64 + 0.1)
            .sqrt()
            .ln()
    };
    let wet = land.spots.iter().filter(|s| s.water.is_some()).count();
    let mut cover = vec![0usize; land.names.len()];
    for s in &land.spots {
        if let Some(c) = s.cover {
            cover[c as usize] += 1;
        }
    }
    let n = land.spots.len() as f64;
    let entropy: f64 = cover
        .iter()
        .filter(|c| **c > 0)
        .map(|c| *c as f64 / n)
        .map(|p| -p * p.ln())
        .sum();
    let main = (0..cover.len()).max_by_key(|c| cover[*c]).unwrap_or(0) as u16;
    let odd = blobs(&|i| land.spots[i].cover != Some(main));
    let marks: usize = land.marks.iter().flatten().map(|(_, m)| m.at.len()).sum();
    vec![
        high.0,
        high.1,
        low.0,
        low.1,
        walk,
        power(1),
        power(4),
        power(16),
        power(32),
        q(0.5) / 4.0,
        (q(0.99) - q(0.01) + 1.0).ln() * 2.0,
        (wet as f64 / n).sqrt() * 4.0,
        entropy * 2.0,
        odd.0,
        (marks as f64 + 4.0).ln(),
    ]
}

const SIDE: usize = 160;

struct Outcome {
    name: String,
    family: &'static str,
    kind: String,
    /// Distance from the hidden world by the independent yardsticks, on
    /// seeds nothing was fitted on: the plain start, chance and the fit,
    /// and the hidden world against itself on other seeds.
    plain: f64,
    chance: f64,
    fit: f64,
    own: f64,
    columns: u64,
    seconds: f64,
    said: f64,
}

/// Root mean square gap between the mean yardsticks of two worlds, in the
/// hidden world's own seed-to-seed spread.
fn gap(a: &[Vec<f64>], b: &[Vec<f64>], spread: &[f64]) -> f64 {
    let mean = |v: &[Vec<f64>], n: usize| v.iter().map(|r| r[n]).sum::<f64>() / v.len() as f64;
    let sum: f64 = spread
        .iter()
        .enumerate()
        .map(|(n, s)| {
            ((mean(a, n) - mean(b, n)) / (s * s + 0.04).sqrt())
                .powi(2)
                .min(100.0)
        })
        .sum();
    (sum / spread.len() as f64).sqrt()
}

pub fn recipes_for(land: &Land) -> Vec<Recipe> {
    let soil = BTreeMap::from([("grass".to_string(), ("dirt".to_string(), 3))]);
    let mut out = Vec::new();
    for (n, blocks) in stock::blocks(land, &soil, Some("stone")).iter().enumerate() {
        let hints = Hints::new(land, blocks);
        for (kind, _) in stock::KINDS {
            // A second reading of the blocks is tried on the plainest kind.
            if n > 0 && kind != "hills" {
                continue;
            }
            let text = stock::write(kind, blocks, &hints);
            out.push(
                Recipe::stock(kind, text.clone(), &block).unwrap_or_else(|e| panic!("{e}\n{text}")),
            );
        }
    }
    out
}

fn try_one(h: &Hidden, budget: u64, seed: i64) -> Outcome {
    let kinds = kinds();
    let prefabs = Prefabs::default();
    let place = Place {
        block: &block,
        prefabs: &prefabs,
        kinds: &kinds,
        within: [0, 192],
    };
    let begun = std::time::Instant::now();
    let example = land_of(
        &compiled(&h.text, seed),
        seed,
        [0, 0],
        [SIDE, SIDE],
        1,
        &place,
    );
    let recipes = recipes_for(&example);
    let probes = [Sight::Land(Box::new(Probe::new(&example).unwrap()))];
    let mut search = Search::new(&place, &recipes, &probes, budget);
    let mut fits = search.run();
    search.pick(&mut fits);
    let seconds = begun.elapsed().as_secs_f64();
    let columns = search
        .ledger
        .columns
        .load(std::sync::atomic::Ordering::Relaxed);
    let best = fits[0].clone();
    let said = search
        .check((best.recipe, &best.at), &probes, &UNSEEN)
        .unwrap()
        .0;
    let mut dice = Search::new(&place, &recipes, &probes, columns);
    let chance = dice.chance().unwrap();
    let plain = Fit {
        recipe: 0,
        at: recipes[0].start(),
        miss: 0.0,
        span: Vec::new(),
    };
    let sticks = |make: &dyn Fn(i64) -> Graph, seeds: &[i64]| -> Vec<Vec<f64>> {
        seeds
            .iter()
            .map(|s| {
                yardsticks(&land_of(
                    &make(*s),
                    *s,
                    [4096, -512],
                    [SIDE, SIDE],
                    1,
                    &place,
                ))
            })
            .collect()
    };
    let truth = sticks(&|s| compiled(&h.text, s), &UNSEEN);
    let other = sticks(&|s| compiled(&h.text, s), &[501, 502, 503, 504]);
    let spread: Vec<f64> = (0..truth[0].len())
        .map(|n| {
            let m = truth.iter().map(|t| t[n]).sum::<f64>() / truth.len() as f64;
            (truth.iter().map(|t| (t[n] - m).powi(2)).sum::<f64>() / (truth.len() - 1) as f64)
                .sqrt()
        })
        .collect();
    let of = |f: &Fit| {
        let r = &recipes[f.recipe];
        gap(
            &sticks(
                &|s| r.draft(&f.at, s, &block, &prefabs).unwrap(),
                &UNSEEN[..4],
            ),
            &truth,
            &spread,
        )
    };
    Outcome {
        name: h.name.clone(),
        family: h.family,
        kind: recipes[best.recipe].name.clone(),
        plain: of(&plain),
        chance: of(&chance),
        fit: of(&best),
        own: gap(&other, &truth, &spread),
        columns,
        seconds,
        said,
    }
}

#[test]
#[ignore = "a benchmark: run it in release"]
fn hidden_worlds() {
    let budget = std::env::var("REFERENCE_BUDGET")
        .ok()
        .and_then(|b| b.parse().ok())
        .unwrap_or(3_000_000);
    println!(
        "{:<22} {:<7} {:<7} {:>6} {:>6} {:>6} {:>6}  {:>5} {:>8} {:>5}",
        "world", "family", "kind", "plain", "chance", "fit", "itself", "said", "columns", "s"
    );
    let mut all = Vec::new();
    for h in hidden() {
        let o = try_one(&h, budget, 77);
        println!(
            "{:<22} {:<7} {:<7} {:>6.2} {:>6.2} {:>6.2} {:>6.2}  {:>5.2} {:>8} {:>5.1}",
            o.name, o.family, o.kind, o.plain, o.chance, o.fit, o.own, o.said, o.columns, o.seconds
        );
        all.push(o);
    }
    for family in ["like", "unlike"] {
        let some: Vec<&Outcome> = all.iter().filter(|o| o.family == family).collect();
        let mid = |f: &dyn Fn(&Outcome) -> f64| {
            let mut v: Vec<f64> = some.iter().map(|o| f(o)).collect();
            v.sort_by(f64::total_cmp);
            v[v.len() / 2]
        };
        println!(
            "{family}: median plain {:.2}, chance {:.2}, fit {:.2}, itself {:.2}",
            mid(&|o| o.plain),
            mid(&|o| o.chance),
            mid(&|o| o.fit),
            mid(&|o| o.own)
        );
    }
}

#[test]
fn every_hidden_world_and_stock_kind_compiles() {
    let kinds = kinds();
    let prefabs = Prefabs::default();
    let place = Place {
        block: &block,
        prefabs: &prefabs,
        kinds: &kinds,
        within: [0, 128],
    };
    let hidden = hidden();
    assert_eq!(hidden.len(), 20);
    for h in &hidden {
        let land = land_of(&compiled(&h.text, 3), 3, [0, 0], [48, 48], 1, &place);
        let probe = Probe::new(&land).unwrap();
        for r in recipes_for(&land) {
            let g = r.draft(&r.start(), 5, &block, &prefabs).unwrap();
            assert_eq!(look(&g, 5, &probe, &place).spots.len(), probe.len());
            assert!(r.knobs.len() >= 4, "{} {:?}", r.name, r.knobs);
        }
    }
}
