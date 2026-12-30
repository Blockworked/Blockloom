//! Tests of rules, kept places and stamp rules against land that is known.

use crate::graphgen::prefab::{Prefab, Prefabs};
use crate::graphgen::{self, Graph};
use crate::grid::{Block, Grid};
use blockloom_plugin_sdk::serde_json;
use blockloom_worldgen::fit::evidence::Stamped;
use blockloom_worldgen::fit::keep::{self, Kept, Way};
use blockloom_worldgen::fit::land::Land;
use blockloom_worldgen::fit::placing;
use blockloom_worldgen::fit::search::{Ground, Kinds, Place, land_of};
use blockloom_worldgen::fit::want::{Cells, Finished, Gait, Rule, Scope, Verdict, Want, judge};
use std::collections::BTreeMap;
use std::sync::Arc;

const NAMES: [&str; 6] = ["air", "stone", "dirt", "grass", "sand", "water"];

fn block(name: &str) -> Result<Block, String> {
    NAMES
        .iter()
        .position(|n| *n == name)
        .map(|n| n as Block)
        .ok_or_else(|| format!("no block called {name}"))
}

fn kinds() -> Kinds {
    let of = NAMES.iter().map(|n| (n.to_string(), *n == "water"));
    Kinds::cubes(of.collect())
}

fn draft(text: &str, seed: i64, prefabs: &Prefabs) -> Graph {
    let doc = serde_json::from_str(text).unwrap_or_else(|e| panic!("{e}: {text}"));
    graphgen::draft(&doc, seed, &block, prefabs).unwrap_or_else(|e| panic!("{e}: {text}"))
}

/// Land whose height is `height`, sand under 12, water up to 10.
fn world(height: &str) -> String {
    format!(
        r#"{{"version": 2, "climate": {{"temperature": 0, "moisture": 0}},
  "biomes": [{{"name": "all", "terrain": {{"type": "sum", "inputs": [{height}, {{"type": "multiply", "inputs": [-1, {{"type": "y"}}]}}]}},
    "materials": {{"type": "solidity", "solid": {{"type": "queue", "queue": [{{"type": "horizontal", "top": 12, "material": "sand"}}, "grass"]}},
      "empty": {{"type": "horizontal", "top": 10, "material": "water"}}}}}}]}}"#
    )
}

const X: &str = r#"{"type": "x"}"#;
const HILLS: &str = r#"{"type": "sum", "inputs": [30, {"type": "multiply", "inputs": [12, {"type": "noise2d", "scale": 40, "octaves": 3, "seed": "h"}]}]}"#;

fn verdict(text: &str, rule: Rule) -> Verdict {
    let kinds = kinds();
    let prefabs = Prefabs::new();
    let place = Place {
        block: &block,
        prefabs: &prefabs,
        kinds: &kinds,
        within: [0, 96],
    };
    let want = Want {
        rule,
        must: true,
        scope: Scope::Every,
    };
    let finish = |seed| -> Result<Box<dyn Finished>, String> {
        let blank = || Ok(Grid::with_bounds([-512, 0, -512], [1024, 96, 1024]));
        Ok(Box::new(Cells {
            graph: Arc::new(draft(text, seed, &prefabs)),
            seed,
            place: &place,
            walk: Box::new(move |graph, seed, trip| {
                super::cubes::walk(&blank, Arc::clone(graph), seed, trip)
            }),
        }))
    };
    judge(&want, 5, &finish, &place)
}

fn failure(v: Verdict) -> String {
    match v {
        Verdict::Failed { why, .. } => why,
        other => panic!("{other:?}"),
    }
}

#[test]
fn rules_say_where_they_break() {
    // Ground climbs one block for each block east: 0 at X 0.
    let slope = world(X);
    let area = [[0, 0], [39, 9]];
    let cover = |block: &str, share| Rule::Cover {
        block: block.into(),
        area,
        share,
    };
    // Ground at X n tops out at n - 1: water over X 0 to 10, sand to 12.
    assert_eq!(
        verdict(&slope, cover("grass", [60.0, 70.0])),
        Verdict::Held(9)
    );
    assert!(failure(verdict(&slope, cover("grass", [80.0, 100.0]))).contains("67.5%"));
    let wet = |share| Rule::Water { area, share };
    assert_eq!(verdict(&slope, wet([20.0, 30.0])), Verdict::Held(9));
    assert!(matches!(
        verdict(&slope, wet([0.0, 5.0])),
        Verdict::Failed { seed: 5, .. }
    ));
    let height = |between| Rule::Height { area, between };
    assert_eq!(verdict(&slope, height([-1.0, 38.0])), Verdict::Held(9));
    assert!(failure(verdict(&slope, height([0.0, 30.0]))).contains("X 32"));

    let flat = |uneven| Rule::Flat {
        at: [40, 0],
        near: 10,
        side: 4,
        uneven,
    };
    assert_eq!(verdict(&slope, flat(3)), Verdict::Held(9));
    assert!(failure(verdict(&slope, flat(2))).contains("uneven by 3"));

    let clear = |from, to| Rule::Clear { from, to };
    assert_eq!(
        verdict(&slope, clear([20, 30, 0], [24, 40, 4])),
        Verdict::Held(9)
    );
    let why = failure(verdict(&slope, clear([20, 22, 0], [24, 40, 4])));
    assert!(why.contains("grass at X 23, Y 22"), "{why}");
}

/// What can't be looked at whole is never called kept.
#[test]
fn an_answer_nobody_could_check_is_unknown() {
    let level = world("20");
    let area = [[0, 0], [999, 999]];
    let v = verdict(
        &level,
        Rule::Height {
            area,
            between: [0.0, 40.0],
        },
    );
    assert!(
        matches!(&v, Verdict::Untold(why) if why.contains("fewer")),
        "{v:?}"
    );
    // One bad column is enough to say no, whatever else wasn't read.
    let broken = verdict(
        &world(X),
        Rule::Height {
            area,
            between: [0.0, 40.0],
        },
    );
    assert!(matches!(broken, Verdict::Failed { .. }));
    let v = verdict(
        &level,
        Rule::Cover {
            block: "gold".into(),
            area,
            share: [0.0, 1.0],
        },
    );
    assert!(matches!(&v, Verdict::Untold(why) if why.contains("no block called gold")));
}

#[test]
fn a_way_on_foot_is_really_walked() {
    let route = Rule::Route {
        from: [20, 0],
        to: [60, 0],
        gait: Gait::default(),
    };
    assert_eq!(verdict(&world("20"), route.clone()), Verdict::Held(9));
    // A wall ten high all along X 40, then one with a gap to find.
    let wall = |gap: &str| {
        world(&format!(
            r#"{{"type": "sum", "inputs": [20, {{"type": "multiply", "inputs": [10, {{"type": "greater", "inputs": [{X}, 39]}}, {{"type": "less", "inputs": [{X}, 42]}}, {gap}]}}]}}"#
        ))
    };
    let why = failure(verdict(&wall("1"), route.clone()));
    assert!(
        why.contains("no way was found") && why.contains("X 39"),
        "{why}"
    );
    let gap = r#"{"type": "greater", "inputs": [{"type": "abs", "input": {"type": "sum", "inputs": [{"type": "z"}, -20]}}, 2]}"#;
    assert_eq!(verdict(&wall(gap), route), Verdict::Held(9));
}

#[test]
fn kept_places_meet_their_ground_on_every_seed() {
    let huts = [
        Kept {
            from: [10, 34, 10],
            to: [18, 40, 16],
            ease: 12,
        },
        Kept {
            from: [60, 24, 40],
            to: [66, 30, 50],
            ease: 10,
        },
        Kept {
            from: [-40, 29, -30],
            to: [-36, 33, -26],
            ease: 6,
        },
    ];
    let wild = world(HILLS);
    for hut in &huts {
        assert!(matches!(
            verdict(&wild, hut.want().rule),
            Verdict::Failed { .. }
        ));
    }
    let held = keep::write(&wild, &huts, &[]).unwrap();
    for hut in &huts {
        assert_eq!(verdict(&held, hut.want().rule), Verdict::Held(9));
    }
    // Land well away from them is what it was.
    let prefabs = Prefabs::new();
    let (a, b) = (draft(&wild, 3, &prefabs), draft(&held, 3, &prefabs));
    let same = |x: i32, z: i32| a.ground(x, z, [0, 96]) == b.ground(x, z, [0, 96]);
    assert!((100..200).all(|x| same(x, x / 2)));
    assert!(!same(14, 12));
    // The text it was made from is all still there, in order.
    let mut rest = held.as_str();
    for word in wild
        .split_whitespace()
        .map(|w| w.trim_matches(['{', '}', '[', ']', ',']))
        .filter(|w| w.len() > 6)
    {
        let at = rest.find(word).unwrap_or_else(|| panic!("{word} is gone"));
        rest = &rest[at..];
    }
    assert!(
        keep::write(&held, &huts, &[])
            .unwrap_err()
            .contains("already holds")
    );
}

/// A road by hand over wild land, past water, trees and huts, to a hut.
#[test]
fn a_way_drawn_by_hand_is_walkable_on_every_seed() {
    let hut = Kept {
        from: [84, 30, 58],
        to: [90, 34, 64],
        ease: 8,
    };
    let road = Way {
        points: vec![[0, 34, 0], [40, 26, 30], [83, 30, 61]],
        width: 4,
        ease: 7,
        block: Some("stone".into()),
    };
    let wild = world(HILLS).replacen(
        r#""materials""#,
        r#""props": [{"positions": {"type": "grid", "spacing": 5, "jitter": 1}, "prop": {"type": "column", "material": "dirt", "height": [2, 3]}}],
    "materials""#,
        1,
    );
    assert!(matches!(
        verdict(&wild, road.want().rule),
        Verdict::Failed { .. }
    ));
    let ways = std::slice::from_ref(&road);
    let held = keep::write(&wild, std::slice::from_ref(&hut), ways).unwrap();
    for want in [road.want(), hut.want()] {
        assert_eq!(verdict(&held, want.rule), Verdict::Held(9));
    }
    let walk = Rule::Route {
        from: [2, 2],
        to: [81, 60],
        gait: Gait::default(),
    };
    assert_eq!(verdict(&held, walk), Verdict::Held(9));
    let g = draft(&held, 3, &Prefabs::new());
    let paved = |x, z| NAMES[g.ground(x, z, [0, 96]).unwrap().block as usize];
    assert_eq!((paved(40, 30), paved(40, 60)), ("stone", "grass"));

    let cliff = Way {
        points: vec![[0, 20, 0], [10, 50, 0]],
        ..road
    };
    let v = verdict(&held, cliff.want().rule);
    assert!(
        matches!(&v, Verdict::Untold(why) if why.contains("climbs")),
        "{v:?}"
    );
}

/// Stamps go down in the manner of the example, on the same ground, and
/// rules that were there before never move.
#[test]
fn stamp_rules_come_from_how_the_example_spreads_them() {
    let cube: Vec<([i32; 3], Block)> = (0..27)
        .map(|n| ([n % 3 - 1, n / 9, n / 3 % 3 - 1], 1))
        .collect();
    // Three deep, and the hand below sinks it by two.
    let mut deep = cube.clone();
    deep.push(([0, 3, 0], 2));
    let prefabs: Prefabs = BTreeMap::from([
        (
            "assets/stamps/post.blockworld".to_string(),
            Arc::new(Prefab::of(cube).unwrap()),
        ),
        (
            "assets/stamps/well.blockworld".to_string(),
            Arc::new(Prefab::of(deep).unwrap()),
        ),
    ]);
    let kinds = kinds();
    let place = Place {
        block: &block,
        prefabs: &prefabs,
        kinds: &kinds,
        within: [0, 96],
    };
    let text = world(HILLS).replacen(
        r#""materials""#,
        r#""props": [{"positions": {"type": "grid", "spacing": 6, "jitter": 1}, "chance": 0.5, "prop": {"type": "column", "material": "dirt", "height": [1, 1]}}],
    "materials""#,
        1,
    );
    let land: Land = land_of(&draft(&text, 9, &prefabs), 9, [0, 0], [200, 200], 1, &place);
    // The creator's own hand: one about every 32 blocks, loosely.
    let hand = |path: &str, every: i32, seed: u32| -> Vec<Stamped> {
        graphgen::survey::scatter(every, 0.5, 1.0, seed, [4, 4], [195, 195])
            .into_iter()
            .map(|[x, z]| Stamped {
                stamp: path.into(),
                at: [
                    x,
                    land.at(x as usize, z as usize).height.unwrap() as i32 + 1,
                    z,
                ],
                turn: (x % 2) as u8,
            })
            .collect()
    };
    let mut stamps = hand("assets/stamps/post.blockworld", 32, 77);
    let posts = stamps.len();
    stamps.extend(
        hand("assets/stamps/well.blockworld", 60, 78)
            .into_iter()
            .map(|mut s| {
                s.at[1] -= 2;
                s
            }),
    );
    stamps.push(Stamped {
        stamp: "assets/stamps/lone.blockworld".into(),
        at: [5, 30, 5],
        turn: 0,
    });
    let (rules, notes) = placing::infer(&[(&land, &stamps)], &prefabs, Ground::CUBES);
    assert_eq!(rules.len(), 2);
    assert!(
        notes[0].contains("lone") && notes[0].contains("1 time"),
        "{notes:?}"
    );
    let (post, well) = (&rules[0], &rules[1]);
    assert!(
        (26..=40).contains(&((f64::from(post.spacing) / post.chance.sqrt()) as i32)),
        "{post:?}"
    );
    assert_eq!((post.structure, well.structure), (false, true));
    assert_eq!((post.sunk, well.sunk), (0, 2));
    assert_eq!(post.on, ["grass"]);
    assert_eq!(post.turns.len(), 2);

    let written = placing::write(&text, &rules, [0, 96]).unwrap();
    let counts = placing::counts(
        &|seed| Ok(draft(&written, seed, &prefabs)),
        &rules,
        [200, 200],
        &[1, 2, 3, 4, 5, 6],
        &place,
    )
    .unwrap();
    assert!(
        (counts[0] - posts as f64).abs() < posts as f64 * 0.35,
        "{counts:?} {posts}"
    );
    assert!(counts[1] >= 5.0 && counts[1] <= 18.0, "{counts:?}");
    let tufts = |g: &Graph| -> Vec<_> {
        let all = g.stands(4, [0, 0], [150, 150], [0, 96]);
        all.into_iter()
            .filter(|s| s.rule == 0)
            .map(|s| s.at)
            .collect()
    };
    assert_eq!(
        tufts(&draft(&text, 4, &prefabs)),
        tufts(&draft(&written, 4, &prefabs))
    );
}

#[test]
fn a_stamp_is_found_however_it_was_turned() {
    // An L of two blocks, so every turn looks different.
    let cells = vec![
        ([0, 0, 0], 1),
        ([1, 0, 0], 1),
        ([2, 0, 0], 1),
        ([0, 1, 0], 2),
    ];
    let prefab = Prefab::of(cells).unwrap();
    let mut world: BTreeMap<[i32; 3], Block> = BTreeMap::new();
    let mut put = Vec::new();
    for (n, at) in [[4, 5, 4], [14, 7, 6], [9, 5, 15], [17, 5, 17]]
        .into_iter()
        .enumerate()
    {
        for (c, b) in prefab.turned(n as u8).unwrap() {
            world.insert([0, 1, 2].map(|a| at[a] + c[a]), b);
        }
        put.push((at, n as u8));
    }
    put.sort();
    let at = |c: [i32; 3]| world.get(&c).copied().unwrap_or(0);
    assert_eq!(placing::find(&prefab, [0, 0, 0], [20, 10, 20], &at), put);
    let one = *world.keys().next().unwrap();
    world.remove(&one);
    let at = |c: [i32; 3]| world.get(&c).copied().unwrap_or(0);
    assert_eq!(
        placing::find(&prefab, [0, 0, 0], [20, 10, 20], &at).len(),
        3
    );
}
