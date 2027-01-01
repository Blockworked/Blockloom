//! A glTF file read for baking: its still, solid triangles in the model's own
//! space, and a smaller glTF with everything else.
//!
//! Each file the model names is read once and its bytes are kept. The bake
//! works from those bytes and from nothing else, and the receipt says which
//! they were, so a file replaced halfway through can't end up half in.

use crate::mesh::Has;
use base64::Engine as _;
use glam::{DMat3, DMat4, DQuat, DVec3, Vec3};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

pub use crate::spec::{Receipt, Refusal};

fn refuse<T>(why: impl Into<String>, fix: impl Into<String>) -> Result<T, Refusal> {
    Err(Refusal {
        why: why.into(),
        fix: fix.into(),
    })
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Material {
    pub name: String,
    pub has: Has,
    /// Its back faces draw too.
    pub double_sided: bool,
    /// Where the look file keeps it.
    pub index: u32,
}

/// The triangles of one mesh part, in the model's space.
#[derive(Clone, Debug, Default)]
pub struct Part {
    pub name: String,
    pub material: u16,
    pub positions: Vec<DVec3>,
    pub normals: Vec<DVec3>,
    pub tangents: Vec<[f32; 4]>,
    pub uvs: Vec<[f32; 2]>,
    pub uvs1: Vec<[f32; 2]>,
    pub colors: Vec<[f32; 4]>,
    pub triangles: Vec<[u32; 3]>,
}

#[derive(Clone, Debug, Default)]
pub struct Source {
    pub parts: Vec<Part>,
    pub materials: Vec<Material>,
    pub receipts: Vec<Receipt>,
    /// A `.glb` with the materials and textures, and any parts that don't
    /// stream as an ordinary scene.
    pub look: Vec<u8>,
    /// Parts that stay ordinary, and why.
    pub kept: Vec<Refusal>,
    pub notes: Vec<String>,
}

fn sha(bytes: &[u8]) -> String {
    let mut out = String::new();
    for byte in Sha256::digest(bytes) {
        out += &format!("{byte:02x}");
    }
    out
}

/// Notes what was read.
pub fn receipt(name: &str, bytes: &[u8]) -> Receipt {
    Receipt {
        name: name.into(),
        bytes: bytes.len() as u64,
        sha256: sha(bytes),
    }
}

fn array<'a>(json: &'a Value, key: &str) -> &'a [Value] {
    json.get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn uint(value: &Value, key: &str) -> Option<usize> {
    value.get(key).and_then(Value::as_u64).map(|v| v as usize)
}

fn number(value: &Value) -> f64 {
    value.as_f64().unwrap_or(0.0)
}

fn name_of(value: &Value, kind: &str, index: usize) -> String {
    value
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map_or_else(|| format!("{kind}{index}"), str::to_string)
}

const BROKEN: &str = "export the model again";

/// Splits a `.glb` in two, or takes the whole file as JSON.
fn split(bytes: &[u8]) -> Result<(Value, Option<&[u8]>), Refusal> {
    if !bytes.starts_with(b"glTF") {
        return match serde_json::from_slice(bytes) {
            Ok(value) => Ok((value, None)),
            Err(error) => refuse(format!("It isn't readable glTF ({error})"), BROKEN),
        };
    }
    let word = |at: usize| {
        bytes
            .get(at..at + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
    };
    let (mut json, mut bin) = (None, None);
    let mut at = 12;
    while let (Some(len), Some(kind)) = (word(at), word(at + 4)) {
        let Some(body) = (at + 8)
            .checked_add(len)
            .and_then(|end| bytes.get(at + 8..end))
        else {
            return refuse("A part of the file runs past its end", BROKEN);
        };
        match kind {
            0x4E4F_534A => json = Some(body),
            0x004E_4942 if bin.is_none() => bin = Some(body),
            _ => {}
        }
        at = (at + 8 + len).next_multiple_of(4);
    }
    match json.map(serde_json::from_slice) {
        Some(Ok(value)) => Ok((value, bin)),
        Some(Err(error)) => refuse(format!("It isn't readable glTF ({error})"), BROKEN),
        None => refuse("It has no description", BROKEN),
    }
}

/// What reads the numbers behind one accessor.
struct View<'a> {
    bytes: &'a [u8],
    count: usize,
    columns: usize,
    width: usize,
    stride: usize,
    kind: usize,
    normalized: bool,
}

impl View<'_> {
    fn raw(&self, row: usize, column: usize) -> f64 {
        let at = row * self.stride + column * self.width;
        let b = &self.bytes[at..at + self.width];
        match self.kind {
            5120 => b[0] as i8 as f64,
            5121 => b[0] as f64,
            5122 => i16::from_le_bytes([b[0], b[1]]) as f64,
            5123 => u16::from_le_bytes([b[0], b[1]]) as f64,
            5125 => u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64,
            _ => f32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64,
        }
    }

    fn get(&self, row: usize, column: usize) -> f32 {
        let raw = self.raw(row, column);
        let value = match (self.normalized, self.kind) {
            (true, 5120) => (raw / 127.0).max(-1.0),
            (true, 5121) => raw / 255.0,
            (true, 5122) => (raw / 32767.0).max(-1.0),
            (true, 5123) => raw / 65535.0,
            _ => raw,
        };
        value as f32
    }
}

struct Reader<'a> {
    json: &'a Value,
    buffers: &'a [Vec<u8>],
}

impl<'a> Reader<'a> {
    fn bytes(&self, view: usize) -> Option<&'a [u8]> {
        let view = array(self.json, "bufferViews").get(view)?;
        let buffer = self.buffers.get(uint(view, "buffer")?)?;
        let start = uint(view, "byteOffset").unwrap_or(0);
        buffer.get(start..start.checked_add(uint(view, "byteLength")?)?)
    }

    fn view(&self, accessor: usize, columns: &[usize]) -> Result<View<'a>, Refusal> {
        let bad = |why: &str| Refusal {
            why: format!("Its numbers don't add up (accessor {accessor} {why})"),
            fix: BROKEN.into(),
        };
        let a = array(self.json, "accessors")
            .get(accessor)
            .ok_or_else(|| bad("is missing"))?;
        if a.get("sparse").is_some() {
            return refuse(
                "It stores some numbers as differences (a sparse accessor)",
                "export it without sparse accessors",
            );
        }
        let count = uint(a, "count").ok_or_else(|| bad("has no count"))?;
        let kind = uint(a, "componentType").ok_or_else(|| bad("has no type"))?;
        let width = match kind {
            5120 | 5121 => 1,
            5122 | 5123 => 2,
            5125 | 5126 => 4,
            _ => return Err(bad("has an unknown type")),
        };
        let has = match a.get("type").and_then(Value::as_str) {
            Some("SCALAR") => 1,
            Some("VEC2") => 2,
            Some("VEC3") => 3,
            Some("VEC4") => 4,
            _ => return Err(bad("has an unknown shape")),
        };
        if !columns.contains(&has) {
            return Err(bad("has the wrong shape"));
        }
        let at = uint(a, "bufferView").ok_or_else(|| bad("names no bytes"))?;
        let stride = array(self.json, "bufferViews")
            .get(at)
            .and_then(|view| uint(view, "byteStride"))
            .unwrap_or(width * has);
        if stride < width * has {
            return Err(bad("has rows that overlap"));
        }
        let offset = uint(a, "byteOffset").unwrap_or(0);
        let bytes = self
            .bytes(at)
            .and_then(|bytes| bytes.get(offset..))
            .ok_or_else(|| bad("runs past its bytes"))?;
        let need = (count.max(1) - 1)
            .checked_mul(stride)
            .and_then(|n| n.checked_add(width * has))
            .ok_or_else(|| bad("is too long"))?;
        if count > 0 && bytes.len() < need {
            return Err(bad("runs past its bytes"));
        }
        Ok(View {
            bytes,
            count,
            columns: has,
            width,
            stride,
            kind,
            normalized: a.get("normalized").and_then(Value::as_bool) == Some(true),
        })
    }

    fn rows<const N: usize>(
        &self,
        primitive: &Value,
        name: &str,
    ) -> Result<Option<Vec<[f32; N]>>, Refusal> {
        let Some(accessor) = primitive.get("attributes").and_then(|a| uint(a, name)) else {
            return Ok(None);
        };
        let allowed: &[usize] = if name == "COLOR_0" { &[3, 4] } else { &[N] };
        let view = self.view(accessor, allowed)?;
        let mut rows = Vec::with_capacity(view.count);
        for row in 0..view.count {
            let mut out = [1.0; N];
            for (column, slot) in out.iter_mut().enumerate().take(view.columns) {
                *slot = view.get(row, column);
            }
            if out.iter().any(|v| !v.is_finite()) {
                return refuse(
                    format!("Its {name} holds something that isn't a number"),
                    BROKEN,
                );
            }
            rows.push(out);
        }
        Ok(Some(rows))
    }
}

fn node_matrix(node: &Value) -> DMat4 {
    let row = |key: &str| node.get(key).and_then(Value::as_array);
    if let Some(m) = row("matrix").filter(|m| m.len() == 16) {
        return DMat4::from_cols_array(&std::array::from_fn(|i| number(&m[i])));
    }
    let three = |key: &str, other: DVec3| {
        row(key).filter(|v| v.len() == 3).map_or(other, |v| {
            DVec3::new(number(&v[0]), number(&v[1]), number(&v[2]))
        })
    };
    let turn = row("rotation")
        .filter(|v| v.len() == 4)
        .map(|v| DQuat::from_xyzw(number(&v[0]), number(&v[1]), number(&v[2]), number(&v[3])))
        .filter(|q| q.length_squared() > 1e-12)
        .map_or(DQuat::IDENTITY, DQuat::normalize);
    DMat4::from_scale_rotation_translation(
        three("scale", DVec3::ONE),
        turn,
        three("translation", DVec3::ZERO),
    )
}

/// Why a material can't stream, if it can't.
fn material_trouble(material: &Value, name: &str) -> Option<Refusal> {
    let say = |why: String, fix: &str| {
        Some(Refusal {
            why,
            fix: fix.into(),
        })
    };
    match material.get("alphaMode").and_then(Value::as_str) {
        None | Some("OPAQUE") => {}
        Some("MASK") => {
            return say(
                format!("Material {name} is cut out by its texture"),
                "cut the shape into the mesh, or leave this part ordinary",
            );
        }
        Some(_) => {
            return say(
                format!("Material {name} is see-through"),
                "make it opaque, or leave this part ordinary",
            );
        }
    }
    let extensions = material.get("extensions").and_then(Value::as_object);
    let through = ["KHR_materials_transmission", "KHR_materials_volume"];
    if extensions.is_some_and(|e| through.iter().any(|key| e.contains_key(*key))) {
        return say(
            format!("Material {name} lets light through"),
            "make it opaque, or leave this part ordinary",
        );
    }
    None
}

/// Whether drawing `material` needs tangents, and which textures read the
/// second set of coordinates. The same test Bevy's loader makes.
fn material_wants(material: &Value) -> (bool, bool) {
    fn second(value: &Value) -> bool {
        match value {
            Value::Object(map) => {
                map.get("texCoord").and_then(Value::as_u64) == Some(1) || map.values().any(second)
            }
            Value::Array(list) => list.iter().any(second),
            _ => false,
        }
    }
    let extension = |name: &str, key: &str| {
        material
            .get("extensions")
            .and_then(|e| e.get(name))
            .and_then(|e| e.get(key))
            .is_some()
    };
    let bumps = material.get("normalTexture").is_some()
        || extension("KHR_materials_clearcoat", "clearcoatNormalTexture")
        || extension("KHR_materials_anisotropy", "anisotropyTexture");
    (bumps, second(material))
}

struct Tangents<'a> {
    part: &'a mut Part,
}

struct Maths;

impl bevy_mikktspace::Ops for Maths {
    fn sqrt(x: f32) -> f32 {
        x.sqrt()
    }

    fn acos(x: f32) -> f32 {
        libm::acos(x as f64) as f32
    }
}

impl bevy_mikktspace::Geometry<Maths> for Tangents<'_> {
    fn num_faces(&self) -> usize {
        self.part.triangles.len()
    }

    fn num_vertices_of_face(&self, _: usize) -> usize {
        3
    }

    fn position(&self, face: usize, corner: usize) -> [f32; 3] {
        let at = self.part.triangles[face][corner] as usize;
        self.part.positions[at].as_vec3().into()
    }

    fn normal(&self, face: usize, corner: usize) -> [f32; 3] {
        let at = self.part.triangles[face][corner] as usize;
        self.part.normals[at].as_vec3().into()
    }

    fn tex_coord(&self, face: usize, corner: usize) -> [f32; 2] {
        self.part.uvs[self.part.triangles[face][corner] as usize]
    }

    fn set_tangent(
        &mut self,
        space: Option<bevy_mikktspace::TangentSpace>,
        face: usize,
        corner: usize,
    ) {
        let at = self.part.triangles[face][corner] as usize;
        let mut tangent = space.unwrap_or_default().tangent_encoded();
        tangent[3] = -tangent[3];
        self.part.tangents[at] = tangent;
    }
}

/// Every vertex its own corner: what a mesh without normals is drawn with.
fn flat(part: &mut Part) {
    fn spread<T: Copy>(rows: &mut Vec<T>, triangles: &[[u32; 3]]) {
        if !rows.is_empty() {
            *rows = triangles
                .iter()
                .flatten()
                .map(|&i| rows[i as usize])
                .collect();
        }
    }
    spread(&mut part.positions, &part.triangles);
    spread(&mut part.tangents, &part.triangles);
    spread(&mut part.uvs, &part.triangles);
    spread(&mut part.uvs1, &part.triangles);
    spread(&mut part.colors, &part.triangles);
    for (n, triangle) in part.triangles.iter_mut().enumerate() {
        *triangle = [0, 1, 2].map(|i| n as u32 * 3 + i);
    }
    part.normals = part
        .positions
        .as_chunks::<3>()
        .0
        .iter()
        .flat_map(|t| {
            let way = (t[1] - t[0]).cross(t[2] - t[0]).normalize_or(DVec3::Y);
            [way; 3]
        })
        .collect();
}

fn indices_of(
    reader: &Reader,
    primitive: &Value,
    corners: usize,
) -> Result<Vec<[u32; 3]>, Refusal> {
    let list: Vec<u32> = match uint(primitive, "indices") {
        Some(accessor) => {
            let view = reader.view(accessor, &[1])?;
            if !matches!(view.kind, 5121 | 5123 | 5125) {
                return refuse("Its triangles aren't numbered with whole numbers", BROKEN);
            }
            (0..view.count).map(|i| view.raw(i, 0) as u32).collect()
        }
        None => (0..corners as u32).collect(),
    };
    if list.iter().any(|&i| i as usize >= corners) {
        return refuse("A triangle names a corner that isn't there", BROKEN);
    }
    Ok(match uint(primitive, "mode").unwrap_or(4) {
        5 => (0..list.len().saturating_sub(2))
            .map(|i| match i % 2 {
                0 => [list[i], list[i + 1], list[i + 2]],
                _ => [list[i + 1], list[i], list[i + 2]],
            })
            .collect(),
        6 => (1..list.len().saturating_sub(1))
            .map(|i| [list[0], list[i], list[i + 1]])
            .collect(),
        _ => list.as_chunks::<3>().0.to_vec(),
    })
}

/// Reads `bytes` as a model. `resolve` answers the bytes of a file the model
/// names, and is asked once for each.
pub fn read(
    bytes: &[u8],
    resolve: &dyn Fn(&str) -> Option<Vec<u8>>,
) -> Result<Source, Vec<Refusal>> {
    let one = |refusal: Refusal| vec![refusal];
    let (json, bin) = split(bytes).map_err(one)?;
    let mut receipts = vec![receipt("", bytes)];
    let mut blobs: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut fetch = |uri: &str| -> Option<Vec<u8>> {
        if let Some(rest) = uri.strip_prefix("data:") {
            let (_, data) = rest.split_once(";base64,")?;
            return base64::engine::general_purpose::STANDARD.decode(data).ok();
        }
        let name = uri.replace("%20", " ");
        if let Some(seen) = blobs.get(&name) {
            return Some(seen.clone());
        }
        let found = resolve(&name)?;
        receipts.push(receipt(&name, &found));
        blobs.insert(name, found.clone());
        Some(found)
    };

    let mut trouble = whole_model_trouble(&json);
    let mut buffers = Vec::new();
    for (n, buffer) in array(&json, "buffers").iter().enumerate() {
        let data = match buffer.get("uri").and_then(Value::as_str) {
            Some(uri) => fetch(uri),
            None if n == 0 => bin.map(<[u8]>::to_vec),
            None => None,
        };
        match data {
            Some(data) if data.len() >= uint(buffer, "byteLength").unwrap_or(0) => {
                buffers.push(data);
            }
            _ => {
                let name = buffer
                    .get("uri")
                    .and_then(Value::as_str)
                    .unwrap_or("its data");
                trouble.push(Refusal {
                    why: format!("{name} is missing or cut short"),
                    fix: "put the file back beside the model".into(),
                });
                buffers.push(Vec::new());
            }
        }
    }
    if !trouble.is_empty() {
        return Err(trouble);
    }
    let mut pictures = Vec::new();
    for image in array(&json, "images") {
        pictures.push(
            image
                .get("uri")
                .and_then(Value::as_str)
                .and_then(&mut fetch),
        );
    }

    let reader = Reader {
        json: &json,
        buffers: &buffers,
    };
    let mut source = gather(&reader).map_err(one)?;
    if source.parts.is_empty() {
        let mut why = std::mem::take(&mut source.kept);
        if why.is_empty() {
            why.push(Refusal {
                why: "It has no triangles".into(),
                fix: "export the model with its meshes".into(),
            });
        }
        return Err(why);
    }
    source.look = look(&reader, &pictures, &source).map_err(one)?;
    source.receipts = receipts;
    Ok(source)
}

/// What rules out the model as a whole.
fn whole_model_trouble(json: &Value) -> Vec<Refusal> {
    let mut out = Vec::new();
    let mut say = |why: &str, fix: &str| {
        out.push(Refusal {
            why: why.into(),
            fix: fix.into(),
        });
    };
    if !array(json, "skins").is_empty() {
        say(
            "It bends with a skeleton",
            "stream only models that hold their shape",
        );
    }
    if !array(json, "animations").is_empty() {
        say(
            "Its parts move on their own",
            "export it without animation, or move whole actors instead",
        );
    }
    let morphs = array(json, "meshes")
        .iter()
        .flat_map(|mesh| array(mesh, "primitives"))
        .any(|primitive| !array(primitive, "targets").is_empty());
    if morphs {
        say(
            "It changes shape (morph targets)",
            "export it without shape keys",
        );
    }
    for needed in array(json, "extensionsRequired") {
        match needed.as_str().unwrap_or("") {
            "KHR_draco_mesh_compression"
            | "EXT_meshopt_compression"
            | "KHR_meshopt_compression" => {
                say(
                    "Its triangles are compressed",
                    "export it without mesh compression",
                );
            }
            "EXT_mesh_gpu_instancing" => say(
                "It repeats meshes with an extension",
                "export the copies as ordinary nodes",
            ),
            _ => {}
        }
    }
    out
}

fn gather(reader: &Reader) -> Result<Source, Refusal> {
    let json = reader.json;
    let nodes = array(json, "nodes");
    let roots: Vec<usize> = match array(json, "scenes").first() {
        Some(scene) => array(scene, "nodes")
            .iter()
            .filter_map(Value::as_u64)
            .map(|n| n as usize)
            .collect(),
        None => return refuse("It has no scene", "export the model with its scene"),
    };
    let all = array(json, "materials");
    let mut source = Source::default();
    let mut slots: BTreeMap<Option<usize>, u16> = BTreeMap::new();
    let mut kept: BTreeSet<String> = BTreeSet::new();
    let mut uses: BTreeMap<usize, usize> = BTreeMap::new();
    let mut stack: Vec<(usize, DMat4, usize)> = roots
        .into_iter()
        .rev()
        .map(|n| (n, DMat4::IDENTITY, 0))
        .collect();
    let mut visited = 0;
    while let Some((n, parent, depth)) = stack.pop() {
        visited += 1;
        let Some(node) = nodes
            .get(n)
            .filter(|_| depth < 64 && visited <= nodes.len())
        else {
            return refuse("Its nodes don't make a tree", BROKEN);
        };
        let world = parent * node_matrix(node);
        for child in array(node, "children").iter().rev() {
            if let Some(child) = child.as_u64() {
                stack.push((child as usize, world, depth + 1));
            }
        }
        let Some(at) = uint(node, "mesh") else {
            continue;
        };
        let Some(mesh) = array(json, "meshes").get(at) else {
            return refuse("A node names a mesh that isn't there", BROKEN);
        };
        *uses.entry(at).or_default() += 1;
        let linear = DMat3::from_mat4(world);
        if !(linear.determinant().abs() > 1e-30 && world.is_finite()) {
            let name = name_of(node, "node", n);
            source
                .notes
                .push(format!("{name} is scaled to nothing and was left out"));
            continue;
        }
        for primitive in array(mesh, "primitives") {
            let slot = uint(primitive, "material");
            let blank = json!({});
            let material = match slot {
                Some(slot) => all.get(slot).ok_or_else(|| Refusal {
                    why: "A mesh names a material that isn't there".into(),
                    fix: BROKEN.into(),
                })?,
                None => &blank,
            };
            let name = slot.map_or("default".into(), |slot| name_of(material, "material", slot));
            if let Some(refusal) = primitive_trouble(primitive, material, &name) {
                if kept.insert(refusal.why.clone()) {
                    source.kept.push(refusal);
                }
                continue;
            }
            let Some(mut part) = read_part(reader, primitive, material, &world)? else {
                continue;
            };
            let next = slots.len() as u16;
            let id = *slots.entry(slot).or_insert(next);
            if id == next {
                source.materials.push(Material {
                    name,
                    has: Has::default(),
                    double_sided: material.get("doubleSided").and_then(Value::as_bool)
                        == Some(true),
                    // No material of its own draws with one added at the end.
                    index: slot.unwrap_or(all.len()) as u32,
                });
            }
            let has = &mut source.materials[id as usize].has;
            has.tangent |= !part.tangents.is_empty();
            has.uv |= !part.uvs.is_empty();
            has.uv1 |= !part.uvs1.is_empty();
            has.color |= !part.colors.is_empty();
            part.material = id;
            part.name = name_of(node, "node", n);
            source.parts.push(part);
        }
    }
    for (mesh, count) in uses {
        if count > 1 {
            let name = name_of(&array(json, "meshes")[mesh], "mesh", mesh);
            source.notes.push(format!(
                "{name} is used {count} times and is baked {count} times: \
                 place it as separate actors to share its detail"
            ));
        }
    }
    Ok(source)
}

fn primitive_trouble(primitive: &Value, material: &Value, name: &str) -> Option<Refusal> {
    if !matches!(uint(primitive, "mode").unwrap_or(4), 4..=6) {
        return Some(Refusal {
            why: "Some of it is points or lines".into(),
            fix: "give lines a thickness, or leave this part ordinary".into(),
        });
    }
    material_trouble(material, name)
}

/// One primitive in the model's space, or nothing when it has no triangles.
fn read_part(
    reader: &Reader,
    primitive: &Value,
    material: &Value,
    world: &DMat4,
) -> Result<Option<Part>, Refusal> {
    let Some(positions) = reader.rows::<3>(primitive, "POSITION")? else {
        return Ok(None);
    };
    let (bumps, second) = material_wants(material);
    let corners = positions.len();
    let mut part = Part {
        triangles: indices_of(reader, primitive, corners)?,
        positions: positions
            .iter()
            .map(|p| Vec3::from(*p).as_dvec3())
            .collect(),
        uvs: reader.rows(primitive, "TEXCOORD_0")?.unwrap_or_default(),
        colors: reader.rows(primitive, "COLOR_0")?.unwrap_or_default(),
        ..Part::default()
    };
    if second {
        part.uvs1 = reader.rows(primitive, "TEXCOORD_1")?.unwrap_or_default();
    }
    let normals = reader.rows::<3>(primitive, "NORMAL")?;
    if bumps && normals.is_some() {
        part.tangents = reader.rows(primitive, "TANGENT")?.unwrap_or_default();
    }
    let short = [
        part.uvs.len(),
        part.uvs1.len(),
        part.colors.len(),
        part.tangents.len(),
        normals.as_ref().map_or(0, Vec::len),
    ];
    if short.iter().any(|&n| n != 0 && n != corners) {
        return refuse("Its corners don't all carry the same things", BROKEN);
    }
    if part.triangles.is_empty() {
        return Ok(None);
    }
    match normals {
        Some(normals) => {
            part.normals = normals
                .iter()
                .map(|n| Vec3::from(*n).as_dvec3().normalize_or(DVec3::Y))
                .collect();
        }
        None => flat(&mut part),
    }
    if bumps && part.tangents.is_empty() && !part.uvs.is_empty() {
        part.tangents = vec![[0.0; 4]; part.positions.len()];
        let mut space = Tangents { part: &mut part };
        if bevy_mikktspace::generate_tangents::<_, Maths>(&mut space).is_err() {
            part.tangents.clear();
        }
    }
    stand(&mut part, world);
    Ok(Some(part))
}

/// Puts a part where its node stands it.
fn stand(part: &mut Part, world: &DMat4) {
    let linear = DMat3::from_mat4(*world);
    let normals = linear.inverse().transpose();
    let mirrored = linear.determinant() < 0.0;
    for p in &mut part.positions {
        *p = world.transform_point3(*p);
    }
    for n in &mut part.normals {
        *n = (normals * *n).normalize_or(DVec3::Y);
    }
    for t in &mut part.tangents {
        let way = (linear * DVec3::new(t[0] as f64, t[1] as f64, t[2] as f64))
            .normalize_or(DVec3::X)
            .as_vec3();
        let hand = if (t[3] < 0.0) != mirrored { -1.0 } else { 1.0 };
        *t = [way.x, way.y, way.z, hand];
    }
    if mirrored {
        for t in &mut part.triangles {
            t.swap(1, 2);
        }
    }
}

/// A `.glb` with the model's materials and pictures inside it, and the parts
/// that don't stream as an ordinary scene.
fn look(
    reader: &Reader,
    pictures: &[Option<Vec<u8>>],
    source: &Source,
) -> Result<Vec<u8>, Refusal> {
    let json = reader.json;
    let mut out = Map::new();
    out.insert(
        "asset".into(),
        json!({"version": "2.0", "generator": "Blockloom"}),
    );
    for key in ["extensionsUsed", "samplers", "textures"] {
        if let Some(value) = json.get(key) {
            out.insert(key.into(), value.clone());
        }
    }
    let mut materials = array(json, "materials").to_vec();
    if source
        .materials
        .iter()
        .any(|m| m.index as usize == materials.len())
    {
        materials.push(json!({"name": "default"}));
    }
    if !materials.is_empty() {
        out.insert("materials".into(), Value::Array(materials));
    }
    let mut store = Store::default();
    let mut images = Vec::new();
    for (n, image) in array(json, "images").iter().enumerate() {
        let bytes = match pictures.get(n) {
            Some(Some(bytes)) => Some(&bytes[..]),
            _ => uint(image, "bufferView").and_then(|view| reader.bytes(view)),
        };
        let mut image = image.clone();
        if let (Some(bytes), Some(map)) = (bytes, image.as_object_mut()) {
            let kind = map
                .get("mimeType")
                .and_then(Value::as_str)
                .map_or_else(|| picture_kind(bytes), str::to_string);
            map.remove("uri");
            map.insert("mimeType".into(), json!(kind));
            map.insert("bufferView".into(), json!(store.add(bytes, None)));
        }
        images.push(image);
    }
    if !images.is_empty() {
        out.insert("images".into(), Value::Array(images));
    }
    if !source.kept.is_empty() {
        // The nodes may name lights in it.
        if let Some(value) = json.get("extensions") {
            out.insert("extensions".into(), value.clone());
        }
        keep_ordinary(reader, &mut out, &mut store)?;
    }
    if !store.views.is_empty() {
        out.insert("bufferViews".into(), Value::Array(store.views));
        out.insert("buffers".into(), json!([{"byteLength": store.bytes.len()}]));
    }
    Ok(glb(&Value::Object(out), &store.bytes))
}

fn picture_kind(bytes: &[u8]) -> String {
    match bytes {
        [0xFF, 0xD8, ..] => "image/jpeg",
        [b'R', b'I', b'F', b'F', ..] => "image/webp",
        [0xAB, b'K', b'T', b'X', ..] => "image/ktx2",
        _ => "image/png",
    }
    .into()
}

#[derive(Default)]
struct Store {
    bytes: Vec<u8>,
    views: Vec<Value>,
}

impl Store {
    fn add(&mut self, bytes: &[u8], stride: Option<usize>) -> usize {
        self.bytes.resize(self.bytes.len().next_multiple_of(4), 0);
        let mut view =
            json!({"buffer": 0, "byteOffset": self.bytes.len(), "byteLength": bytes.len()});
        if let Some(stride) = stride {
            view["byteStride"] = json!(stride);
        }
        self.bytes.extend(bytes);
        self.views.push(view);
        self.views.len() - 1
    }
}

/// Carries the nodes whose parts don't stream into `out`.
fn keep_ordinary(
    reader: &Reader,
    out: &mut Map<String, Value>,
    store: &mut Store,
) -> Result<(), Refusal> {
    let json = reader.json;
    let materials = array(json, "materials");
    let (mut accessors, mut meshes, mut views) = (Vec::new(), Vec::new(), BTreeMap::new());
    let mut copied: BTreeMap<u64, usize> = BTreeMap::new();
    let mut take = |accessor: u64| -> Result<usize, Refusal> {
        if let Some(&at) = copied.get(&accessor) {
            return Ok(at);
        }
        let missing = || Refusal {
            why: "Its numbers don't add up".into(),
            fix: BROKEN.into(),
        };
        let mut row = array(json, "accessors")
            .get(accessor as usize)
            .ok_or_else(missing)?
            .clone();
        // One kept as differences has up to three views.
        for path in [
            "/bufferView",
            "/sparse/indices/bufferView",
            "/sparse/values/bufferView",
        ] {
            let Some(slot) = row.pointer_mut(path) else {
                continue;
            };
            let view = slot.as_u64().ok_or_else(missing)? as usize;
            let at = match views.get(&view) {
                Some(&at) => at,
                None => {
                    let bytes = reader.bytes(view).ok_or_else(missing)?;
                    let stride = uint(&array(json, "bufferViews")[view], "byteStride");
                    let at = store.add(bytes, stride);
                    views.insert(view, at);
                    at
                }
            };
            *slot = json!(at);
        }
        accessors.push(row);
        copied.insert(accessor, accessors.len() - 1);
        Ok(accessors.len() - 1)
    };
    let mut renamed = BTreeMap::new();
    for (n, mesh) in array(json, "meshes").iter().enumerate() {
        let mut primitives = Vec::new();
        for primitive in array(mesh, "primitives") {
            let blank = json!({});
            let material = uint(primitive, "material")
                .and_then(|m| materials.get(m))
                .unwrap_or(&blank);
            if primitive_trouble(primitive, material, "").is_none() {
                continue;
            }
            let mut kept = primitive.clone();
            if let Some(index) = primitive.get("indices").and_then(Value::as_u64) {
                kept["indices"] = json!(take(index)?);
            }
            if let Some(attributes) = primitive.get("attributes").and_then(Value::as_object) {
                for (key, accessor) in attributes {
                    if let Some(accessor) = accessor.as_u64() {
                        kept["attributes"][key] = json!(take(accessor)?);
                    }
                }
            }
            primitives.push(kept);
        }
        if !primitives.is_empty() {
            renamed.insert(n, meshes.len());
            let mut mesh = mesh.clone();
            mesh["primitives"] = Value::Array(primitives);
            meshes.push(mesh);
        }
    }
    let nodes: Vec<Value> = array(json, "nodes")
        .iter()
        .map(|node| {
            let mut node = node.clone();
            if let Some(map) = node.as_object_mut() {
                map.remove("camera");
                match map
                    .get("mesh")
                    .and_then(Value::as_u64)
                    .and_then(|mesh| renamed.get(&(mesh as usize)))
                {
                    Some(mesh) => map.insert("mesh".into(), json!(mesh)),
                    None => map.remove("mesh"),
                };
            }
            node
        })
        .collect();
    out.insert("accessors".into(), Value::Array(accessors));
    out.insert("meshes".into(), Value::Array(meshes));
    out.insert("nodes".into(), Value::Array(nodes));
    out.insert("scenes".into(), json!([array(json, "scenes")[0].clone()]));
    out.insert("scene".into(), json!(0));
    Ok(())
}

/// A `.glb` from its two halves.
pub fn glb(json: &Value, bin: &[u8]) -> Vec<u8> {
    let mut text = json.to_string().into_bytes();
    text.resize(text.len().next_multiple_of(4), b' ');
    let tail = bin.len().next_multiple_of(4);
    let total = 12 + 8 + text.len() + if bin.is_empty() { 0 } else { 8 + tail };
    let mut out = Vec::with_capacity(total);
    out.extend(b"glTF");
    out.extend(2u32.to_le_bytes());
    out.extend((total as u32).to_le_bytes());
    out.extend((text.len() as u32).to_le_bytes());
    out.extend(b"JSON");
    out.extend(&text);
    if !bin.is_empty() {
        out.extend((tail as u32).to_le_bytes());
        out.extend(b"BIN\0");
        out.extend(bin);
        out.resize(total, 0);
    }
    out
}
