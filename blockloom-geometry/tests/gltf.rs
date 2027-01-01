//! Reading models: what streams, what stays ordinary, and what is said of it.

mod common;

use blockloom_geometry::bake::Settings;
use blockloom_geometry::gltf::{self, Refusal, Source};
use common::*;
use glam::DVec3;
use serde_json::{Value, json};

/// A sheet of `n * n * 2` triangles facing up, with texture coordinates.
fn sheet(n: u32) -> (Vec<u8>, Value, Value) {
    let (mut bin, side) = (Vec::new(), n + 1);
    let spot = |i: u32| ((i % side) as f32 / n as f32, (i / side) as f32 / n as f32);
    let corners = side * side;
    for i in 0..corners {
        let (x, z) = spot(i);
        for v in [x, (x * 9.0).sin() * 0.1, z] {
            bin.extend(v.to_le_bytes());
        }
    }
    for _ in 0..corners {
        for v in [0.0f32, 1.0, 0.0] {
            bin.extend(v.to_le_bytes());
        }
    }
    for i in 0..corners {
        let (x, z) = spot(i);
        bin.extend([x.to_le_bytes(), z.to_le_bytes()].concat());
    }
    let (at, mut count) = (bin.len(), 0u32);
    for j in 0..n {
        for i in 0..n {
            let a = j * side + i;
            for v in [a, a + side, a + 1, a + 1, a + side, a + side + 1] {
                bin.extend(v.to_le_bytes());
                count += 1;
            }
        }
    }
    let c = corners as usize;
    let views = json!([
        {"buffer": 0, "byteOffset": 0, "byteLength": c * 12},
        {"buffer": 0, "byteOffset": c * 12, "byteLength": c * 12},
        {"buffer": 0, "byteOffset": c * 24, "byteLength": c * 8},
        {"buffer": 0, "byteOffset": at, "byteLength": count * 4},
    ]);
    let accessors = json!([
        {"bufferView": 0, "componentType": 5126, "type": "VEC3", "count": c, "min": [0, -1, 0], "max": [1, 1, 1]},
        {"bufferView": 1, "componentType": 5126, "type": "VEC3", "count": c},
        {"bufferView": 2, "componentType": 5126, "type": "VEC2", "count": c},
        {"bufferView": 3, "componentType": 5125, "type": "SCALAR", "count": count},
    ]);
    (bin, views, accessors)
}

fn model(change: impl Fn(&mut Value)) -> Vec<u8> {
    let (bin, views, accessors) = sheet(24);
    let part = |material: u32| json!({"attributes": {"POSITION": 0, "NORMAL": 1, "TEXCOORD_0": 2}, "indices": 3, "material": material});
    let mut doc = json!({
        "asset": {"version": "2.0"}, "scene": 0, "scenes": [{"nodes": [0, 1]}],
        "nodes": [
            {"name": "floor", "mesh": 0},
            {"name": "pane", "mesh": 1, "translation": [3, 0, 0]},
        ],
        "meshes": [{"primitives": [part(0)]}, {"primitives": [part(1)]}],
        "materials": [{"name": "slate"}, {"name": "moss"}],
        "buffers": [{"byteLength": bin.len()}], "bufferViews": views, "accessors": accessors,
    });
    change(&mut doc);
    gltf::glb(&doc, &bin)
}

fn read(change: impl Fn(&mut Value)) -> Result<Source, Vec<Refusal>> {
    gltf::read(&model(change), &|_| None)
}

fn refused(change: impl Fn(&mut Value)) -> String {
    let all = read(change).unwrap_err();
    assert!(all.iter().all(|r| !r.fix.is_empty()));
    all[0].why.clone()
}

/// The JSON of a `.glb`.
fn doc(bytes: &[u8]) -> Value {
    let end = 20 + u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    serde_json::from_slice(&bytes[20..end]).unwrap()
}

#[test]
fn a_plain_model_is_read_whole() {
    let source = read(|_| {}).unwrap();
    assert_eq!(source.parts.len(), 2);
    assert!(source.kept.is_empty() && source.notes.is_empty());
    assert_eq!(source.materials[1].name, "moss");
    assert!(source.parts[1].positions.iter().all(|p| p.x >= 3.0));
    assert!(
        source.parts[0].tangents.is_empty(),
        "nothing asks for tangents"
    );
    assert_eq!(source.receipts[0].bytes, model(|_| {}).len() as u64);
    open(&fresh(
        &source,
        &Settings {
            cluster: 64,
            ..Settings::default()
        },
    ));
    // What is left for the ordinary loader has materials and no triangles.
    let look = doc(&source.look);
    assert_eq!(look["materials"].as_array().unwrap().len(), 2);
    assert!(look.get("meshes").is_none());
}

#[test]
fn a_see_through_part_stays_ordinary_and_the_rest_streams() {
    let source = read(|doc| doc["materials"][1]["alphaMode"] = json!("BLEND")).unwrap();
    assert_eq!(source.parts.len(), 1);
    assert!(
        source.kept[0].why.contains("moss is see-through"),
        "{}",
        source.kept[0]
    );
    let look = doc(&source.look);
    assert_eq!(look["meshes"].as_array().unwrap().len(), 1);
    assert!(look["nodes"][0].get("mesh").is_none() && look["nodes"][1]["mesh"] == 0);
    // It is a model in its own right.
    let again = gltf::read(&source.look, &|_| None).unwrap_err();
    assert!(again[0].why.contains("see-through"));
}

#[test]
fn what_bends_is_turned_away_with_a_way_out() {
    assert!(refused(|d| d["skins"] = json!([{"joints": [0]}])).contains("skeleton"));
    assert!(refused(|d| d["animations"] = json!([{}])).contains("move on their own"));
    assert!(
        refused(|d| d["meshes"][0]["primitives"][0]["targets"] = json!([{"POSITION": 0}]))
            .contains("changes shape")
    );
    assert!(
        refused(|d| d["extensionsRequired"] = json!(["KHR_draco_mesh_compression"]))
            .contains("compressed")
    );
}

#[test]
fn broken_files_are_refused_and_not_guessed_at() {
    assert!(refused(|d| d["accessors"][0]["count"] = json!(1u64 << 40)).contains("add up"));
    assert!(refused(|d| d["bufferViews"][0]["byteOffset"] = json!(u64::MAX)).contains("add up"));
    assert!(refused(|d| d["nodes"][0]["children"] = json!([0])).contains("tree"));
    assert!(
        refused(|d| d["buffers"][0]["uri"] = json!("gone.bin")).contains("gone.bin is missing")
    );
    assert!(gltf::read(b"not a model", &|_| None).is_err());
    let good = model(|_| {});
    for end in (0..good.len()).step_by(97) {
        assert!(gltf::read(&good[..end], &|_| None).is_err(), "cut at {end}");
    }
    let mut dice = Dice(3);
    let words = doc(&good).to_string().len();
    for _ in 0..3000 {
        let mut bad = good.clone();
        bad[20 + dice.below(words)] = b"0123456789-,[]{}\" "[dice.below(18)];
        let _ = gltf::read(&bad, &|_| None);
    }
}

#[test]
fn a_mirrored_part_still_faces_out() {
    let plain = read(|_| {}).unwrap();
    let turned = read(|d| d["nodes"][0]["scale"] = json!([-1, 1, 1])).unwrap();
    let up = |s: &Source| {
        let part = &s.parts[0];
        part.triangles.iter().all(|t| {
            let [a, b, c] = t.map(|i| part.positions[i as usize]);
            (b - a).cross(c - a).dot(DVec3::Y) > 0.0
        })
    };
    assert!(up(&plain) && up(&turned));
}

#[test]
fn bumps_get_tangents_and_pictures_come_along() {
    let source = gltf::read(
        &model(|d| {
            d["images"] = json!([{"uri": "bumps.png"}]);
            d["textures"] = json!([{"source": 0}]);
            d["materials"][0]["normalTexture"] = json!({"index": 0});
        }),
        &|name| (name == "bumps.png").then(|| b"\x89PNG rest".to_vec()),
    )
    .unwrap();
    assert!(source.materials[0].has.tangent && !source.materials[1].has.tangent);
    let along = source.parts[0].tangents[40];
    assert!(along[0] > 0.7 && along[3].abs() == 1.0, "{along:?}");
    assert_eq!(source.receipts[1].name, "bumps.png");
    let look = doc(&source.look);
    assert!(look["images"][0].get("uri").is_none() && look["images"][0]["mimeType"] == "image/png");
}
