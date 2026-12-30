//! Three weighted, turned stamp variants on signed page boundaries.
use super::{Canvas, Graph, parse_with, prefab::Prefabs};
use crate::grid::Block;
use crate::{Settings, World};
use blockloom_plugin_sdk::serde_json::{self, Value, json};
use std::collections::BTreeSet;
use std::sync::Arc;

const GATE: &str = include_str!("../../samples/signed-dock/gate.blockstamp");
const DOC: &str = include_str!("../../samples/signed-dock/gate.blockgen");

#[cfg(all(not(debug_assertions), not(target_arch = "wasm32")))]
mod cost;

#[test]
fn a_shared_asset_keeps_the_selected_key_and_excludes_unused_exports() {
    let (mut doc, prefabs) = kit(1, false, false);
    let a = "assets/stamps/a.blockstamp";
    doc["structures"][0]["pieces"][0]["files"][1]["file"] = json!(a);
    doc["exports"] = json!({"ignored":{"type":"prefab","file":"assets/stamps/b.blockstamp"}});
    let mut g = parse_with(&doc.to_string(), 0, &super::tests::blocks, &prefabs).unwrap();
    let pins = g.stamp_files();
    assert_eq!(pins.len(), 3);
    assert_eq!(pins["@stamp/a"], pins["@stamp/b"]);
    let mut found = BTreeSet::new();
    g.inspect_plans([0, -32, -64], [1023, 31, 31]);
    for x in 0..32 {
        for y in [-1, 0] {
            for z in [-2, -1] {
                g.page(0, [x, y, z]).unwrap();
            }
        }
    }
    let report = g.plan_report();
    for plan in report["plans"].as_array().unwrap() {
        let id = u64::from_str_radix(plan["id"].as_str().unwrap(), 16).unwrap();
        for item in plan["sources"].as_array().unwrap() {
            let key = ["@stamp/a", "@stamp/b", "@stamp/c"][choice(id)];
            assert_eq!(item["key"], key);
            if key != "@stamp/c" {
                assert_eq!(item["file"], a);
            }
            found.insert(key);
        }
    }
    assert_eq!(found.len(), 3);
}

#[test]
fn explicit_clears_require_a_structure_and_excessive_keys_are_refused() {
    let (mut doc, prefabs) = kit(1, false, false);
    let bad =
        |doc: &Value| parse_with(&doc.to_string(), 0, &super::tests::blocks, &prefabs).unwrap_err();
    let file = "assets/stamps/a.blockstamp";
    doc["biomes"][0]["props"] = json!([{
        "positions":{"type":"list","points":[[0,0]]}, "chance":1, "on":["grass"],
        "prop":{"type":"prefab","file":file}
    }]);
    let why = bad(&doc);
    assert!(why.contains("clears cells"), "{why}");
    doc["biomes"][0]["props"] = json!([]);
    let many: Vec<_> = (0..65)
        .map(|i| json!({"file":file, "id":format!("option{i}")}))
        .collect();
    doc["structures"][0]["pieces"][0]["files"] = json!(many);
    assert!(bad(&doc).contains("64"));
    doc["structures"][0]["pieces"][0]["files"] = json!([{"file":file},{"file":"other.blockworld"}]);
    assert!(bad(&doc).contains("Mixed"));
    doc["structures"][0]["pieces"][0]["files"] = json!([{"file":file},{"file":file}]);
    assert!(bad(&doc).contains("Repeated"));
}

fn world() -> World {
    World::new(&Settings {
        blocks: vec![
            include_str!("../../samples/signed-dock/assets/blocks/corner.blockdef").into(),
            include_str!("../../samples/signed-dock/assets/blocks/wedge.blockdef").into(),
        ],
        ..Default::default()
    })
    .unwrap()
}

fn kit(turns: i32, rename: bool, rotate: bool) -> (Value, Prefabs) {
    let world = world();
    let mut prefabs = Prefabs::new();
    let mut files = vec![];
    for (id, slot, weight) in [("a", 6, 1), ("b", 7, 2), ("c", 3, 5)] {
        let name = if rename {
            format!("renamed_{id}")
        } else {
            id.to_string()
        };
        let path = format!("assets/stamps/{name}.blockstamp");
        let mut stamp: Value = serde_json::from_str(GATE).unwrap();
        stamp["place"][0]["slot"] = json!(slot);
        let p = crate::edit::prefab_stamp(&world, &path, |_| Ok(stamp.to_string())).unwrap();
        files.push(json!({"file":path,"weight":weight,"id":id}));
        prefabs.insert(path, Arc::new(p));
    }
    if rename {
        files.reverse();
    }
    let points: Vec<_> = (0..32).map(|i| [32 * i, -32]).collect();
    let mut doc: Value = serde_json::from_str(DOC).unwrap();
    doc["structures"] = json!([{"seed":"gates","points":points,"y":[-1,-1],"rotate":rotate,
        "pieces":[{"type":"prefab","files":files,"turns":turns}]}]);
    (doc, prefabs)
}

fn graph(turns: i32, rename: bool, rotate: bool) -> Graph {
    let (doc, prefabs) = kit(turns, rename, rotate);
    parse_with(&doc.to_string(), 0, &super::tests::blocks, &prefabs).unwrap()
}

fn choice(id: u64) -> usize {
    match (id as u32).wrapping_mul(0x9e37_79b1) >> 29 {
        0 => 0,
        1 | 2 => 1,
        _ => 2,
    }
}

fn oracle([x, y, z]: [i32; 3], yaw: usize, marker: Block) -> Block {
    let (width, depth) = [(z, x), (x, -z), (-z, -x), (-x, z)][yaw];
    if depth != 0 {
        return 2;
    }
    let row = match y {
        -1 => [marker, 0, 0, 0, 1],
        0 | 1 => [5, 0, 0, 0, 5],
        2 => [[42, 41, 40, 43][yaw], 5, 5, 5, [40, 43, 42, 41][yaw]],
        3 => [2, [44, 47, 46, 45][yaw], 7, [46, 45, 44, 47][yaw], 2],
        _ => unreachable!(),
    };
    row[(width + 2) as usize]
}

fn compare(graph: &Graph, yaw: usize, marker: Block) {
    for order in [
        [0, 1, 2, 3, 4, 5, 6, 7],
        [7, 6, 5, 4, 3, 2, 1, 0],
        [4, 7, 0, 6, 2, 1, 5, 3],
    ] {
        let mut n = 0;
        for index in order {
            let a = if index & 1 == 0 { -2 } else { 0 };
            let b = if index & 2 == 0 { -1 } else { 0 };
            let c = if index & 4 == 0 { -2 } else { 0 };
            let size = [
                if a < 0 { 2 } else { 3 },
                if b < 0 { 1 } else { 4 },
                if c < 0 { 2 } else { 3 },
            ];
            let mut canvas = Canvas::new([a, b, -32 + c], size, 1);
            canvas.blocks.fill(2);
            graph.stamp_structures(&mut canvas);
            for (z, plane) in (c..).zip(canvas.planes()) {
                for (y, row) in (b..).zip(plane) {
                    for (x, &block) in (a..).zip(row) {
                        assert_eq!(
                            block,
                            oracle([x, y, z], yaw, marker),
                            "{x} {y} {z}, turn {yaw}"
                        );
                        n += 1;
                    }
                }
            }
        }
        assert_eq!(n, 125);
    }
}

#[test]
fn weighted_stamps_follow_plan_ids_across_boundaries_and_reordered_variants() {
    let mut seen = BTreeSet::new();
    let mut counts = [0usize; 3];
    for turns in 0..4 {
        let source = graph(turns, false, false);
        let renamed = graph(turns, true, false);
        assert_eq!(source.generator_id(), renamed.generator_id());
        for seed in 0..256 {
            let source = if seed % 2 == 0 { &source } else { &renamed };
            let g = source.reseeded(seed, &super::tests::blocks).unwrap();
            let plans = g.plans_in([-3, -1, -35], [1024, 4, -29]);
            assert_eq!(plans.len(), 32);
            if seed == 0 {
                assert_eq!(plans[0].id, 0x6064_5247_8b41_c2f4);
            }
            compare(&g, turns as usize, [1, 5, 7][choice(plans[0].id)]);
            if turns == 0 {
                for p in plans {
                    assert!(seen.insert(p.id));
                    let x = p.anchor[0] as i32;
                    let mut cell = Canvas::new([x, -1, -34], [1; 3], 1);
                    g.stamp_structures(&mut cell);
                    let i = choice(p.id);
                    assert_eq!(cell.blocks, [[1, 5, 7][i]]);
                    counts[i] += 1;
                }
            }
        }
    }
    assert_eq!(seen.len(), 8192);
    assert_eq!(counts, [1019, 2111, 5062]);
}

#[test]
fn the_structure_turn_and_local_yaw_compose_for_both_points_and_states() {
    let g = graph(1, false, true);
    let mut turns = BTreeSet::new();
    for seed in 0..32 {
        let g = g.reseeded(seed, &super::tests::blocks).unwrap();
        let p = g.plans_in([-3, -1, -35], [3, 4, -29])[0];
        turns.insert(p.turn);
        compare(&g, usize::from((5 - p.turn) % 4), [1, 5, 7][choice(p.id)]);
    }
    assert_eq!(turns.len(), 4);
}

#[test]
fn reject_excessive_overlaps_and_cluster_growth_before_the_first_page() {
    let (mut doc, prefabs) = kit(1, false, false);
    let parse = |doc: &Value| parse_with(&doc.to_string(), 0, &super::tests::blocks, &prefabs);
    doc["structures"][0]["points"] = json!(vec![[0, 0]; 4096]);
    assert!(parse(&doc).is_ok());
    let piece = doc["structures"][0]["pieces"][0].clone();
    doc["structures"][0]["pieces"] = json!([piece, piece, piece]);
    let why = parse(&doc).unwrap_err();
    assert!(why.contains("282624 cell visits"), "{why}");
    doc["structures"][0]
        .as_object_mut()
        .unwrap()
        .remove("points");
    doc["structures"][0]["positions"] = json!({
        "type":"clusters", "reach":128,
        "around":{"type":"grid","spacing":2}, "cluster":{"type":"grid","spacing":1}
    });
    assert!(parse(&doc).unwrap_err().contains("Stamp budget"));
    doc["structures"][0]["positions"]["around"]["spacing"] = json!(128);
    doc["structures"][0]["positions"]["cluster"]["spacing"] = json!(16);
    parse(&doc).unwrap();
}

#[test]
fn ambiguous_weights_and_invalid_bounds_fail_before_sampling() {
    let (doc, prefabs) = kit(1, false, false);
    let bad =
        |doc: &Value| parse_with(&doc.to_string(), 0, &super::tests::blocks, &prefabs).unwrap_err();
    for weight in [json!(0), json!(1.5), json!(-1), json!(u32::MAX)] {
        let mut doc = doc.clone();
        doc["structures"][0]["pieces"][0]["files"][1]["weight"] = weight;
        assert!(bad(&doc).contains("weight"));
    }
    let mut dup = doc.clone();
    dup["structures"][0]["pieces"][0]["files"][0]["id"] = json!("b");
    assert!(bad(&dup).contains("Duplicate stamp id"));
    for path in ["/structures/0/points/0/0", "/structures/0/y/0"] {
        let mut invalid = doc.clone();
        *invalid.pointer_mut(path).unwrap() = json!(i64::MIN);
        let _ = bad(&invalid);
    }
}
