//! A regular glTF scene with its editable parts embedded in the root extras.
use super::geometry::Model;
use blockloom_core::material::hex_to_linear;
use serde_json::{Value, json};

const GENERATOR: &str = "Blockloom model builder";
const STRIDE: usize = 40;

pub(super) fn encode(model: &Model) -> (Value, Vec<u8>) {
    // Keep the f32 spelling at the web format's minimum part size of 0.01.
    let source: Value =
        serde_json::from_slice(&serde_json::to_vec(model).expect("finite model data")).unwrap();
    let mesh = model.mesh();
    let colors: Vec<_> = model
        .parts
        .iter()
        .map(|part| hex_to_linear(&part.color))
        .collect();
    let (min, max) = mesh.bounds();
    let center = (min + max) * 0.5;
    let count = mesh.vertices.len();
    let indices = mesh.triangles.len() * 3;
    let mut bin = Vec::with_capacity(count * STRIDE + 2 * indices);
    for vertex in mesh.vertices {
        for v in (vertex.point - center)
            .to_array()
            .into_iter()
            .chain(vertex.normal.to_array())
            .chain(colors[vertex.part])
        {
            bin.extend(v.to_le_bytes());
        }
    }
    for i in mesh.triangles.into_iter().flatten() {
        bin.extend(i.to_le_bytes());
    }
    let mut json = serde_json::to_vec(&json!({
        "asset":{"version":"2.0","generator":GENERATOR},
        "extras":{"blockloomModel":source},
        "scene":0, "scenes":[{"nodes":[0]}], "nodes":[{"mesh":0}],
        "meshes":[{"primitives":[{
            "attributes":{"POSITION":0,"NORMAL":1,"COLOR_0":2},
            "indices":3,"material":0
        }]}],
        "materials":[{"pbrMetallicRoughness":{"metallicFactor":0,"roughnessFactor":0.75}}],
        "buffers":[{"byteLength":bin.len()}],
        "bufferViews":[
            {"buffer":0,"byteLength":count*STRIDE,"byteStride":STRIDE,"target":34962},
            {"buffer":0,"byteOffset":count*STRIDE,"byteLength":indices*2,"target":34963}
        ],
        "accessors":[
            {"bufferView":0,"componentType":5126,"count":count,"type":"VEC3",
                "min":min-center,"max":max-center},
            {"bufferView":0,"byteOffset":12,"componentType":5126,"count":count,"type":"VEC3"},
            {"bufferView":0,"byteOffset":24,"componentType":5126,"count":count,"type":"VEC4"},
            {"bufferView":1,"componentType":5123,"count":indices,"type":"SCALAR"}
        ]
    }))
    .expect("finite model data");
    json.resize(json.len().next_multiple_of(4), b' ');
    bin.resize(bin.len().next_multiple_of(4), 0);
    let len = 28 + json.len() + bin.len();
    let mut file = Vec::with_capacity(len);
    file.extend(b"glTF");
    file.extend(2u32.to_le_bytes());
    file.extend((len as u32).to_le_bytes());
    for (kind, bytes) in [(b"JSON", json), (b"BIN\0", bin)] {
        file.extend((bytes.len() as u32).to_le_bytes());
        file.extend(kind);
        file.extend(bytes);
    }
    (source, file)
}

pub(super) fn read(bytes: &[u8]) -> Option<Value> {
    let word = |i: usize| Some(u32::from_le_bytes(bytes.get(i..i + 4)?.try_into().ok()?) as usize);
    if bytes.get(..4)? != b"glTF"
        || word(4)? != 2
        || word(8)? != bytes.len()
        || bytes.get(16..20)? != b"JSON"
    {
        return None;
    }
    let length = word(12)?;
    if length > 65536 || !length.is_multiple_of(4) {
        return None;
    }
    let end = 20 + length;
    let payload = bytes.get(end + 8..)?;
    if bytes.get(end + 4..end + 8)? != b"BIN\0" || word(end)? != payload.len() {
        return None;
    }
    let mut root: Value = serde_json::from_slice(bytes.get(20..end)?).ok()?;
    if root["asset"]["generator"] != GENERATOR
        || root["asset"]["version"] != "2.0"
        || root["buffers"][0]["byteLength"] != payload.len()
    {
        return None;
    }
    let recipe = root.get_mut("extras")?.get_mut("blockloomModel")?.take();
    Model::read(recipe.clone())?;
    Some(recipe)
}

#[cfg(test)]
mod tests {
    use super::super::geometry::{COLORS, Part, Shape};
    use super::*;
    use blockloom_core::pipeline::inspect_model;

    #[test]
    fn saved_glb_is_recognized_and_preserves_the_editable_parts() {
        let mut model = Model::default();
        model.parts.push(Part::new(Shape::Sphere, COLORS[3]));
        model.parts[1].position.y = 1.25;
        model.parts[0].size.z = 0.01;
        let (source, file) = encode(&model);
        assert_eq!(source["parts"][0]["size"][2], 0.01);
        let info = inspect_model("Robot.glb", &file).unwrap();
        assert_eq!((info.meshes, info.nodes, info.materials), (1, 1, 1));
        assert!(info.warnings.is_empty());
        let data = read(&file).unwrap();
        assert_eq!(Model::read(data.clone()), Some(model));
        assert_eq!(
            data["parts"][1],
            json!({
                "kind":"sphere","position":[0.,1.25,0.],"rotation":[0.,0.,0.],
                "size":[1.,1.,1.],"color":"#ef7662"
            })
        );
        assert!(read(&file[..file.len() - 1]).is_none());
        assert!(read(&blockloom_core::figure::glb()).is_none());
    }

    #[test]
    fn reject_unsupported_or_unsafe_sources() {
        let model = Model::default();
        for invalid in [json!([]), json!(vec![&model.parts[0]; 33])] {
            assert!(Model::read(json!({"version":1,"parts":invalid})).is_none());
        }
        let mut data = serde_json::to_value(model).unwrap();
        data["parts"][0]["color"] = json!("#zzzzzz");
        assert!(Model::read(data.clone()).is_none());
        data["parts"][0]["color"] = json!("#FFFFFF");
        data["parts"][0]["size"][2] = json!(0);
        assert!(Model::read(data).is_none());
    }
}
