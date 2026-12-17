//! A bow, written as a `.glb` from code: a wooden riser and two limbs that
//! curve back toward the archer, and a string from tip to tip through a
//! `Nock` bone. Drawing it moves `Nock`, which bends the string, and turns
//! the limbs a little; nothing else is animated. Its grip is at the origin,
//! its upper limb up +Y and its back facing -Z, the way it points at a
//! target, so the string lies on the +Z side.

use crate::figure::{Bin, pack};
use serde_json::json;

/// A bone: name, parent index, and translation from the parent.
struct Bone {
    name: &'static str,
    parent: Option<usize>,
    at: [f32; 3],
}

/// How far the string stands behind the grip at rest, in metres.
pub const BRACE: f32 = 0.14;
/// Tip to tip along the bow, in metres.
pub const LENGTH: f32 = 1.5;

const GRIP: usize = 0;
const LIMB_UP: usize = 1;
const TIP_UP: usize = 2;
const LIMB_DOWN: usize = 3;
const TIP_DOWN: usize = 4;
const NOCK: usize = 5;

const BONES: &[Bone] = &[
    Bone {
        name: "Grip",
        parent: None,
        at: [0.0, 0.0, 0.0],
    },
    Bone {
        name: "LimbUp",
        parent: Some(GRIP),
        at: [0.0, 0.09, 0.0],
    },
    Bone {
        name: "TipUp",
        parent: Some(LIMB_UP),
        at: [0.0, LENGTH / 2.0 - 0.09, BRACE],
    },
    Bone {
        name: "LimbDown",
        parent: Some(GRIP),
        at: [0.0, -0.09, 0.0],
    },
    Bone {
        name: "TipDown",
        parent: Some(LIMB_DOWN),
        at: [0.0, -(LENGTH / 2.0 - 0.09), BRACE],
    },
    Bone {
        name: "Nock",
        parent: Some(GRIP),
        at: [0.0, 0.0, BRACE],
    },
];

/// The bones a host moves to draw it.
pub const NOCK_BONE: &str = "Nock";
pub const LIMBS: [&str; 2] = ["LimbUp", "LimbDown"];

/// Each bone's position in the bow's frame, at rest.
fn rest_positions() -> Vec<[f32; 3]> {
    let mut out: Vec<[f32; 3]> = Vec::with_capacity(BONES.len());
    for bone in BONES {
        let base = bone.parent.map_or([0.0; 3], |p| out[p]);
        out.push([
            base[0] + bone.at[0],
            base[1] + bone.at[1],
            base[2] + bone.at[2],
        ]);
    }
    out
}

/// Positions, normals, joints, weights and indices of one part.
#[derive(Default)]
struct Part {
    positions: Vec<f32>,
    normals: Vec<f32>,
    joints: Vec<u16>,
    weights: Vec<f32>,
    indices: Vec<u16>,
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn unit(a: [f32; 3]) -> [f32; 3] {
    let length = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt().max(1e-6);
    [a[0] / length, a[1] / length, a[2] / length]
}

/// A square-ended beam from `from` to `to`, `width` across X and `depth`
/// across the bow, its `from` end on bone `a` and its `to` end on bone `b`.
fn push_beam(
    part: &mut Part,
    from: [f32; 3],
    to: [f32; 3],
    (width, depth): (f32, f32),
    (a, b): (usize, usize),
) {
    let along = unit(sub(to, from));
    let across = [1.0, 0.0, 0.0];
    let normal = unit(cross(along, across));
    let corner = |end: [f32; 3], sx: f32, sn: f32| {
        [
            end[0] + across[0] * width / 2.0 * sx + normal[0] * depth / 2.0 * sn,
            end[1] + across[1] * width / 2.0 * sx + normal[1] * depth / 2.0 * sn,
            end[2] + across[2] * width / 2.0 * sx + normal[2] * depth / 2.0 * sn,
        ]
    };
    let negate = |v: [f32; 3]| [-v[0], -v[1], -v[2]];
    // Each face: its normal and its corners as (end, side, depth sign).
    let faces: [([f32; 3], [(bool, f32, f32); 4]); 6] = [
        (
            across,
            [
                (false, 1.0, -1.0),
                (true, 1.0, -1.0),
                (true, 1.0, 1.0),
                (false, 1.0, 1.0),
            ],
        ),
        (
            negate(across),
            [
                (false, -1.0, 1.0),
                (true, -1.0, 1.0),
                (true, -1.0, -1.0),
                (false, -1.0, -1.0),
            ],
        ),
        (
            normal,
            [
                (false, -1.0, 1.0),
                (false, 1.0, 1.0),
                (true, 1.0, 1.0),
                (true, -1.0, 1.0),
            ],
        ),
        (
            negate(normal),
            [
                (false, 1.0, -1.0),
                (false, -1.0, -1.0),
                (true, -1.0, -1.0),
                (true, 1.0, -1.0),
            ],
        ),
        (
            along,
            [
                (true, -1.0, -1.0),
                (true, -1.0, 1.0),
                (true, 1.0, 1.0),
                (true, 1.0, -1.0),
            ],
        ),
        (
            negate(along),
            [
                (false, -1.0, -1.0),
                (false, 1.0, -1.0),
                (false, 1.0, 1.0),
                (false, -1.0, 1.0),
            ],
        ),
    ];
    for (face_normal, corners) in faces {
        let first = (part.positions.len() / 3) as u16;
        let points: Vec<[f32; 3]> = corners
            .iter()
            .map(|&(end, sx, sn)| corner(if end { to } else { from }, sx, sn))
            .collect();
        // Wind each face so its normal faces out.
        let winding = cross(sub(points[1], points[0]), sub(points[2], points[0]));
        let outward =
            winding[0] * face_normal[0] + winding[1] * face_normal[1] + winding[2] * face_normal[2]
                > 0.0;
        for (point, &(end, _, _)) in points.iter().zip(&corners) {
            part.positions.extend(point);
            part.normals.extend(face_normal);
            part.joints
                .extend([if end { b } else { a } as u16, 0, 0, 0]);
            part.weights.extend([1.0, 0.0, 0.0, 0.0]);
        }
        let order: [u16; 6] = if outward {
            [0, 1, 2, 0, 2, 3]
        } else {
            [0, 2, 1, 0, 3, 2]
        };
        part.indices.extend(order.iter().map(|i| first + i));
    }
}

/// The bow as `.glb` bytes.
pub fn glb() -> Vec<u8> {
    let rest = rest_positions();
    let mut wood = Part::default();
    let mut string = Part::default();
    // The riser, a little in front of the grip, as thick as a hand.
    push_beam(
        &mut wood,
        [0.0, -0.12, -0.015],
        [0.0, 0.12, -0.015],
        (0.035, 0.045),
        (GRIP, GRIP),
    );
    // Each limb in two pieces, bending back toward the string near its tip.
    for (sign, limb) in [(1.0f32, LIMB_UP), (-1.0, LIMB_DOWN)] {
        let tip = rest[if limb == LIMB_UP { TIP_UP } else { TIP_DOWN }];
        let root = [0.0, 0.09 * sign, -0.005];
        let knee = [0.0, 0.42 * sign, 0.035];
        push_beam(&mut wood, root, knee, (0.032, 0.016), (limb, limb));
        push_beam(&mut wood, knee, tip, (0.022, 0.013), (limb, limb));
    }
    // The string, tip to nock to tip, so moving the nock bends it.
    push_beam(
        &mut string,
        rest[TIP_UP],
        rest[NOCK],
        (0.004, 0.004),
        (LIMB_UP, NOCK),
    );
    push_beam(
        &mut string,
        rest[NOCK],
        rest[TIP_DOWN],
        (0.004, 0.004),
        (NOCK, LIMB_DOWN),
    );

    let mut bin = Bin::new();
    let mut primitives = Vec::new();
    for (material, part) in [&wood, &string].into_iter().enumerate() {
        let position = bin.floats(&part.positions, "VEC3", Some(34962), true);
        let normal = bin.floats(&part.normals, "VEC3", Some(34962), false);
        let joint = bin.shorts(&part.joints, "VEC4", Some(34962));
        let weight = bin.floats(&part.weights, "VEC4", Some(34962), false);
        let index = bin.shorts(&part.indices, "SCALAR", Some(34963));
        primitives.push(json!({
            "attributes": {
                "POSITION": position,
                "NORMAL": normal,
                "JOINTS_0": joint,
                "WEIGHTS_0": weight,
            },
            "indices": index,
            "material": material,
        }));
    }
    let ibms: Vec<f32> = rest
        .iter()
        .flat_map(|p| {
            [
                1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, -p[0], -p[1], -p[2],
                1.0,
            ]
        })
        .collect();
    let ibm = bin.floats(&ibms, "MAT4", None, false);
    let mut nodes = vec![json!({"name": "Bow", "mesh": 0, "skin": 0})];
    for (i, bone) in BONES.iter().enumerate() {
        let kids: Vec<usize> = BONES
            .iter()
            .enumerate()
            .filter(|(_, b)| b.parent == Some(i))
            .map(|(j, _)| j + 1)
            .collect();
        let mut node = json!({"name": bone.name, "translation": bone.at});
        if !kids.is_empty() {
            node["children"] = json!(kids);
        }
        nodes.push(node);
    }
    let document = json!({
        "asset": {"version": "2.0", "generator": "Blockloom bow"},
        "scene": 0,
        "scenes": [{"name": "Bow", "nodes": [0, 1]}],
        "nodes": nodes,
        "meshes": [{"name": "Bow", "primitives": primitives}],
        "materials": [
            {
                "name": "Wood",
                "pbrMetallicRoughness": {"baseColorFactor": [0.42, 0.24, 0.12, 1.0], "metallicFactor": 0.0, "roughnessFactor": 0.6},
            },
            {
                "name": "String",
                "pbrMetallicRoughness": {"baseColorFactor": [0.92, 0.9, 0.82, 1.0], "metallicFactor": 0.0, "roughnessFactor": 0.9},
            },
        ],
        "skins": [{
            "inverseBindMatrices": ibm,
            "joints": (1..=BONES.len()).collect::<Vec<_>>(),
            "skeleton": 1,
        }],
    });
    pack(document, bin)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bow_reads_back_as_a_skinned_model() {
        let bytes = glb();
        assert_eq!(&bytes[..4], b"glTF");
        let info = crate::pipeline::inspect_model("bow.glb", &bytes).unwrap();
        assert!(info.clips.is_empty());
        let rest = rest_positions();
        // The string runs straight from tip to tip through the nock.
        assert_eq!(rest[NOCK][2], BRACE);
        assert!((rest[TIP_UP][1] - LENGTH / 2.0).abs() < 1e-6);
        assert!((rest[TIP_DOWN][1] + LENGTH / 2.0).abs() < 1e-6);
        assert_eq!(rest[TIP_UP][2], BRACE);
        for name in LIMBS.iter().chain([&NOCK_BONE]) {
            assert!(BONES.iter().any(|b| b.name == *name), "{name}");
        }
    }
}
