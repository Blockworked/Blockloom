//! Writes what a bake draws as one ordinary `.glb`, with everything it needs
//! inside: any tool can open it, and it draws like any other model.

use crate::compile::{Bake, Inputs, Trouble, TroubleKind};
use crate::profile::{Profile, color};
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Default)]
struct Writer {
    bin: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
    images: Vec<Value>,
    textures: Vec<Value>,
    samplers: Vec<Value>,
    materials: Vec<Value>,
    meshes: Vec<Value>,
    nodes: Vec<Value>,
    extensions: std::collections::BTreeSet<String>,
}

const FLOAT: u32 = 5126;
const UINT: u32 = 5125;

impl Writer {
    fn view(&mut self, bytes: &[u8], target: Option<u32>) -> usize {
        self.bin.resize(self.bin.len().next_multiple_of(4), 0);
        let mut view =
            json!({"buffer": 0, "byteOffset": self.bin.len(), "byteLength": bytes.len()});
        if let Some(target) = target {
            view["target"] = target.into();
        }
        self.bin.extend_from_slice(bytes);
        self.views.push(view);
        self.views.len() - 1
    }

    fn floats<const N: usize>(&mut self, values: &[[f32; N]], bounds: bool) -> usize {
        let bytes: Vec<u8> = values
            .iter()
            .flatten()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        let view = self.view(&bytes, Some(34962));
        let kind = ["SCALAR", "VEC2", "VEC3", "VEC4"][N - 1];
        let mut accessor = json!({"bufferView": view, "componentType": FLOAT, "count": values.len(), "type": kind});
        if bounds {
            let (mut lo, mut hi) = ([f32::INFINITY; N], [f32::NEG_INFINITY; N]);
            for v in values {
                for i in 0..N {
                    lo[i] = lo[i].min(v[i]);
                    hi[i] = hi[i].max(v[i]);
                }
            }
            accessor["min"] = lo.to_vec().into();
            accessor["max"] = hi.to_vec().into();
        }
        self.accessors.push(accessor);
        self.accessors.len() - 1
    }

    fn whole(&mut self, values: &[u32]) -> usize {
        let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        let view = self.view(&bytes, Some(34963));
        self.accessors.push(json!({"bufferView": view, "componentType": UINT, "count": values.len(), "type": "SCALAR"}));
        self.accessors.len() - 1
    }

    fn surfaces(&mut self, profile: &Profile, inputs: &Inputs) -> Result<(), Trouble> {
        let mut known: BTreeMap<&str, usize> = BTreeMap::new();
        for surface in &profile.surfaces {
            let [r, g, b] = color(&surface.color)
                .unwrap_or([1.0; 3])
                .map(|v| (linear(v) * 1e6).round() / 1e6);
            let mut material = json!({
                "name": surface.name,
                "pbrMetallicRoughness": {
                    "baseColorFactor": [r, g, b, tidy(surface.opacity)],
                    "metallicFactor": tidy(surface.metallic),
                    "roughnessFactor": tidy(surface.roughness),
                },
                "doubleSided": surface.both_sides,
            });
            if surface.opacity < 1.0 {
                material["alphaMode"] = "BLEND".into();
            }
            if !surface.texture.is_empty() {
                let texture = match known.get(surface.texture.as_str()) {
                    Some(found) => *found,
                    None => {
                        let made = self.texture(&surface.name, &surface.texture, inputs)?;
                        known.insert(&surface.texture, made);
                        made
                    }
                };
                material["pbrMetallicRoughness"]["baseColorTexture"] = json!({"index": texture});
            }
            self.materials.push(material);
        }
        Ok(())
    }

    fn texture(&mut self, surface: &str, path: &str, inputs: &Inputs) -> Result<usize, Trouble> {
        let bad = |why: &str| {
            Trouble::new(
                TroubleKind::Profile,
                format!("Surface \"{surface}\" uses {path}, which {why}"),
            )
        };
        let bytes = inputs
            .images
            .get(path)
            .ok_or_else(|| bad("can't be read: pick another texture"))?;
        let mime = match bytes.as_slice() {
            [0x89, b'P', b'N', b'G', ..] => "image/png",
            [0xFF, 0xD8, 0xFF, ..] => "image/jpeg",
            _ => return Err(bad("isn't a PNG or JPEG: save it as one of those")),
        };
        let view = self.view(bytes, None);
        self.images
            .push(json!({"bufferView": view, "mimeType": mime}));
        if self.samplers.is_empty() {
            self.samplers.push(
                json!({"magFilter": 9729, "minFilter": 9987, "wrapS": 10497, "wrapT": 10497}),
            );
        }
        self.textures
            .push(json!({"sampler": 0, "source": self.images.len() - 1}));
        Ok(self.textures.len() - 1)
    }

    /// Takes in another `.glb`'s first scene. Answers the nodes at its root,
    /// ready to be copied under each place it stands.
    fn take(&mut self, path: &str, glb: &[u8]) -> Result<Vec<Value>, Trouble> {
        let bad =
            |why: &str| Trouble::new(TroubleKind::Attachment, format!("The model {path} {why}"));
        let (doc, bin) = open(glb).ok_or_else(|| {
            bad("can't be set along a corridor: export it as a .glb with everything inside")
        })?;
        let list = |key: &str| doc[key].as_array().cloned().unwrap_or_default();
        if list("buffers").iter().any(|b| b.get("uri").is_some()) || list("buffers").len() > 1 {
            return Err(bad(
                "keeps part of itself in another file: export it as a .glb with everything inside",
            ));
        }
        let shift = |value: &mut Value, key: &str, by: usize| {
            if let Some(v) = value.get(key).and_then(Value::as_u64) {
                value[key] = (v as usize + by).into();
            }
        };
        self.bin.resize(self.bin.len().next_multiple_of(4), 0);
        let start = self.bin.len();
        self.bin.extend_from_slice(bin);
        let views = self.views.len();
        for mut view in list("bufferViews") {
            let at = view["byteOffset"].as_u64().unwrap_or(0) as usize + start;
            view["byteOffset"] = at.into();
            view["buffer"] = 0.into();
            self.views.push(view);
        }
        let accessors = self.accessors.len();
        for mut accessor in list("accessors") {
            if accessor.get("sparse").is_some() {
                return Err(bad(
                    "stores its points in a packed way corridors don't read: export it without sparse data",
                ));
            }
            shift(&mut accessor, "bufferView", views);
            self.accessors.push(accessor);
        }
        let images = self.images.len();
        for mut image in list("images") {
            if image.get("uri").is_some() {
                return Err(bad(
                    "keeps a texture in another file: export it as a .glb with everything inside",
                ));
            }
            shift(&mut image, "bufferView", views);
            self.images.push(image);
        }
        let samplers = self.samplers.len();
        self.samplers.extend(list("samplers"));
        let textures = self.textures.len();
        for mut texture in list("textures") {
            shift(&mut texture, "source", images);
            shift(&mut texture, "sampler", samplers);
            self.textures.push(texture);
        }
        let materials = self.materials.len();
        for mut material in list("materials") {
            deepen(&mut material, textures);
            self.materials.push(material);
        }
        let meshes = self.meshes.len();
        for mut mesh in list("meshes") {
            for primitive in mesh["primitives"].as_array_mut().into_iter().flatten() {
                shift(primitive, "indices", accessors);
                shift(primitive, "material", materials);
                if let Some(primitive) = primitive.as_object_mut() {
                    primitive.remove("targets");
                }
                for v in primitive["attributes"]
                    .as_object_mut()
                    .into_iter()
                    .flat_map(|a| a.values_mut())
                {
                    if let Some(i) = v.as_u64() {
                        *v = (i as usize + accessors).into();
                    }
                }
            }
            self.meshes.push(mesh);
        }
        for name in list("extensionsUsed") {
            if let Some(name) = name.as_str() {
                self.extensions.insert(name.to_owned());
            }
        }
        // Its nodes, flattened into copies that carry their children inline.
        let nodes = list("nodes");
        let scene = doc["scene"].as_u64().unwrap_or(0) as usize;
        let roots = list("scenes")
            .get(scene)
            .map(|s| s["nodes"].as_array().cloned().unwrap_or_default())
            .unwrap_or_default();
        fn grow(nodes: &[Value], i: usize, meshes: usize, depth: usize) -> Option<Value> {
            if depth > 32 {
                return None;
            }
            let mut node = nodes.get(i)?.clone();
            let map = node.as_object_mut()?;
            for gone in ["skin", "camera", "weights", "extensions"] {
                map.remove(gone);
            }
            if let Some(mesh) = map.get("mesh").and_then(Value::as_u64) {
                map.insert("mesh".into(), (mesh as usize + meshes).into());
            }
            let children: Vec<Value> = map
                .remove("children")
                .and_then(|c| c.as_array().cloned())
                .unwrap_or_default()
                .iter()
                .filter_map(|c| grow(nodes, c.as_u64()? as usize, meshes, depth + 1))
                .collect();
            if !children.is_empty() {
                map.insert("children".into(), children.into());
            }
            Some(node)
        }
        Ok(roots
            .iter()
            .filter_map(|r| grow(&nodes, r.as_u64()? as usize, meshes, 0))
            .collect())
    }

    fn plant(&mut self, node: &Value) -> usize {
        let mut node = node.clone();
        let children: Vec<Value> = node
            .as_object_mut()
            .and_then(|m| m.remove("children"))
            .and_then(|c| c.as_array().cloned())
            .unwrap_or_default();
        let children: Vec<usize> = children.iter().map(|c| self.plant(c)).collect();
        if !children.is_empty() {
            node["children"] = children.into();
        }
        self.nodes.push(node);
        self.nodes.len() - 1
    }
}

/// Every texture a material names, however deep, moved on by `by`.
fn deepen(value: &mut Value, by: usize) {
    match value {
        Value::Object(map) => {
            for (key, value) in map {
                if key.ends_with("Texture")
                    && let Some(i) = value.get("index").and_then(Value::as_u64)
                {
                    value["index"] = (i as usize + by).into();
                }
                deepen(value, by);
            }
        }
        Value::Array(list) => list.iter_mut().for_each(|v| deepen(v, by)),
        _ => {}
    }
}

fn tidy(v: f32) -> f64 {
    (f64::from(v) * 1e4).round() / 1e4
}

/// A channel as light, from how a colour is written.
pub fn linear(v: f64) -> f64 {
    if v <= 0.04045 {
        v / 12.92
    } else {
        libm::pow((v + 0.055) / 1.055, 2.4)
    }
}

/// The two halves of a `.glb`.
pub fn open(glb: &[u8]) -> Option<(Value, &[u8])> {
    if glb.get(..4)? != b"glTF" {
        return None;
    }
    let word = |at: usize| Some(u32::from_le_bytes(glb.get(at..at + 4)?.try_into().ok()?) as usize);
    let (mut at, mut json, mut bin) = (12, None, &[][..]);
    while let Some(long) = word(at) {
        let kind = glb.get(at + 4..at + 8)?;
        let body = glb.get(at + 8..at + 8 + long)?;
        match kind {
            b"JSON" => json = serde_json::from_slice(body).ok(),
            b"BIN\0" => bin = body,
            _ => {}
        }
        at = (at + 8 + long).next_multiple_of(4);
    }
    Some((json?, bin))
}

/// JSON with its keys in order, so the bytes don't hang on how `serde_json`
/// was built.
fn spell(value: &Value, out: &mut Vec<u8>) {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort_unstable();
            out.push(b'{');
            for (i, key) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(b',');
                }
                out.extend(Value::from(key.as_str()).to_string().bytes());
                out.push(b':');
                spell(&map[key], out);
            }
            out.push(b'}');
        }
        Value::Array(list) => {
            out.push(b'[');
            for (i, value) in list.iter().enumerate() {
                if i > 0 {
                    out.push(b',');
                }
                spell(value, out);
            }
            out.push(b']');
        }
        plain => out.extend(plain.to_string().bytes()),
    }
}

fn round(v: f64) -> f64 {
    f64::from(v as f32)
}

/// The drawn half of a bake as a `.glb`. `key` goes in its extras, so the
/// file can say which revision it is.
pub fn write(
    bake: &Bake,
    profile: &Profile,
    inputs: &Inputs,
    key: &str,
) -> Result<Vec<u8>, Trouble> {
    let mut w = Writer::default();
    w.surfaces(profile, inputs)?;
    let mut roots = Vec::new();
    for (i, page) in bake.pages.iter().enumerate() {
        let mut primitives = Vec::new();
        for batch in page.batches.iter().filter(|b| !b.indices.is_empty()) {
            let position = w.floats(&batch.positions, true);
            let normal = w.floats(&batch.normals, false);
            let uv = w.floats(&batch.uvs, false);
            let indices = w.whole(&batch.indices);
            let mut primitive = json!({
                "attributes": {"POSITION": position, "NORMAL": normal, "TEXCOORD_0": uv},
                "indices": indices,
            });
            if batch.surface < profile.surfaces.len() {
                primitive["material"] = batch.surface.into();
            }
            primitives.push(primitive);
        }
        if primitives.is_empty() {
            continue;
        }
        w.meshes
            .push(json!({"name": format!("Stretch {}", i + 1), "primitives": primitives}));
        w.nodes
            .push(json!({"name": format!("Stretch {}", i + 1), "mesh": w.meshes.len() - 1}));
        roots.push(w.nodes.len() - 1);
    }
    let mut taken: BTreeMap<&str, Vec<Value>> = BTreeMap::new();
    for one in &bake.placed {
        let Some((path, scale)) = one.model() else {
            continue;
        };
        if !taken.contains_key(path) {
            let glb = inputs.models.get(path).map(|m| m.glb.as_slice());
            taken.insert(path, w.take(path, glb.unwrap_or_default())?);
        }
        let model = taken[path].clone();
        let children: Vec<usize> = model.iter().map(|node| w.plant(node)).collect();
        let s = f64::from(scale);
        let [x, y, z] = [-one.axes[0] * s, one.axes[1] * s, -one.axes[2] * s];
        let p = one.place;
        w.nodes.push(json!({
            "matrix": [
                round(x.x), round(x.y), round(x.z), 0.0,
                round(y.x), round(y.y), round(y.z), 0.0,
                round(z.x), round(z.y), round(z.z), 0.0,
                round(p.x), round(p.y), round(p.z), 1.0,
            ],
            "children": children,
        }));
        roots.push(w.nodes.len() - 1);
    }
    Ok(finish(
        w,
        "Blockloom corridor",
        roots,
        json!({"corridor": key}),
    ))
}

/// One smooth mesh with a colour at every point, and nothing else to it.
#[derive(Debug, Clone, Default)]
pub struct Sheet {
    pub name: String,
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    /// Linear, 0 to 1.
    pub colors: Vec<[f32; 3]>,
    pub triangles: Vec<[u32; 3]>,
    pub roughness: f32,
}

impl Sheet {
    /// One that [`Sheet::write`] wrote.
    pub fn read(bytes: &[u8]) -> Option<Self> {
        let (doc, bin) = open(bytes)?;
        let one = &doc["meshes"][0]["primitives"][0];
        let words = |accessor: &Value| -> Option<Vec<[u8; 4]>> {
            let accessor = &doc["accessors"][accessor.as_u64()? as usize];
            let view = &doc["bufferViews"][accessor["bufferView"].as_u64()? as usize];
            let [from, long] = ["byteOffset", "byteLength"].map(|k| view[k].as_u64());
            let from = from.unwrap_or(0) as usize;
            let bytes = bin.get(from..from.checked_add(long? as usize)?)?;
            Some(bytes.as_chunks::<4>().0.to_vec())
        };
        let points = |name: &str| -> Option<Vec<[f32; 3]>> {
            let words = words(&one["attributes"][name])?;
            let triples = words.as_chunks::<3>().0.iter();
            Some(triples.map(|p| p.map(f32::from_le_bytes)).collect())
        };
        let look = &doc["materials"][0]["pbrMetallicRoughness"];
        let sheet = Self {
            name: doc["meshes"][0]["name"].as_str()?.to_string(),
            positions: points("POSITION")?,
            normals: points("NORMAL")?,
            colors: points("COLOR_0")?,
            triangles: {
                let words = words(&one["indices"])?;
                let triples = words.as_chunks::<3>().0.iter();
                triples.map(|t| t.map(u32::from_le_bytes)).collect()
            },
            roughness: look["roughnessFactor"].as_f64()? as f32,
        };
        let count = sheet.positions.len();
        let whole = sheet.normals.len() == count
            && sheet.colors.len() == count
            && sheet
                .triangles
                .iter()
                .flatten()
                .all(|v| (*v as usize) < count);
        whole.then_some(sheet)
    }

    /// It as a `.glb` that draws as it is, made by `generator`.
    pub fn write(&self, generator: &str) -> Vec<u8> {
        let mut w = Writer::default();
        w.materials.push(json!({
            "name": self.name,
            "pbrMetallicRoughness": {
                "baseColorFactor": [1.0, 1.0, 1.0, 1.0],
                "metallicFactor": 0.0,
                "roughnessFactor": tidy(self.roughness),
            },
        }));
        let position = w.floats(&self.positions, true);
        let normal = w.floats(&self.normals, false);
        let color = w.floats(&self.colors, false);
        let indices = w.whole(self.triangles.as_flattened());
        w.meshes.push(json!({"name": self.name, "primitives": [{
            "attributes": {"POSITION": position, "NORMAL": normal, "COLOR_0": color},
            "indices": indices,
            "material": 0,
        }]}));
        w.nodes.push(json!({"name": self.name, "mesh": 0}));
        finish(w, generator, vec![0], json!({}))
    }
}

fn finish(mut w: Writer, generator: &str, roots: Vec<usize>, extras: Value) -> Vec<u8> {
    w.bin.resize(w.bin.len().next_multiple_of(4), 0);
    let mut doc = json!({
        "asset": {"version": "2.0", "generator": generator},
        "scene": 0,
        "scenes": [{"nodes": roots, "extras": extras}],
        "nodes": w.nodes,
        "buffers": [{"byteLength": w.bin.len()}],
    });
    for (name, list) in [
        ("meshes", w.meshes),
        ("materials", w.materials),
        ("accessors", w.accessors),
        ("bufferViews", w.views),
        ("images", w.images),
        ("textures", w.textures),
        ("samplers", w.samplers),
    ] {
        if !list.is_empty() {
            doc[name] = list.into();
        }
    }
    if !w.extensions.is_empty() {
        doc["extensionsUsed"] = w.extensions.into_iter().collect::<Vec<_>>().into();
    }
    let mut text = Vec::new();
    spell(&doc, &mut text);
    text.resize(text.len().next_multiple_of(4), b' ');
    let total = 12 + 8 + text.len() + 8 + w.bin.len();
    let mut out = Vec::with_capacity(total);
    out.extend(b"glTF");
    out.extend(2u32.to_le_bytes());
    out.extend((total as u32).to_le_bytes());
    out.extend((text.len() as u32).to_le_bytes());
    out.extend(b"JSON");
    out.extend(text);
    out.extend((w.bin.len() as u32).to_le_bytes());
    out.extend(b"BIN\0");
    out.extend(w.bin);
    out
}
