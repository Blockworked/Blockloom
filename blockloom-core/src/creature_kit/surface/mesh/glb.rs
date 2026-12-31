use super::*;
use serde_json::{Value, json};

#[derive(Default)]
struct Buffer {
    data: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
}
impl Buffer {
    fn push(&mut self, bytes: &[u8]) -> usize {
        let i = self.views.len();
        self.views
            .push(json!({"buffer":0,"byteOffset":self.data.len(),"byteLength":bytes.len()}));
        self.data.extend_from_slice(bytes);
        self.data.resize(self.data.len().next_multiple_of(4), 0);
        i
    }
    fn attribute(&mut self, n: usize, format: &str, bytes: &[u8]) -> usize {
        let view = self.push(bytes);
        let i = self.accessors.len();
        self.accessors.push(json!({"bufferView":view,"componentType":if format=="SCALAR"{5125}else{5126},"count":n,"type":format}));
        i
    }
}

fn linear(v: u8) -> f32 {
    let f = v as f32 / 255.;
    if f <= 0.04045 {
        f / 12.92
    } else {
        ((f + 0.055) / 1.055).powf(2.4)
    }
}

// The stock model scene turns by PI about Y. Collision gets the same rotation in its spec.
fn gltf(v: Vec3) -> Vec3 {
    Vec3::new(-v.x, v.y, -v.z)
}

impl Mesh {
    pub fn glb(&self, s: &Surface) -> Result<Vec<u8>, String> {
        let mut bin = Buffer::default();
        let mut primitives = vec![];
        let mut materials = vec![];
        for (&region, faces) in &self.triangles {
            let material = &s.materials[region];
            let mut lookup = vec![None; self.vertices.len()];
            let mut positions = vec![];
            let mut normals = vec![];
            let mut paint = vec![];
            let mut indices = vec![];
            let mut min = Vec3::splat(f32::INFINITY);
            let mut max = -min;
            let mut n = 0;
            for &i in faces {
                let index = lookup[i as usize].get_or_insert_with(|| {
                    let vertex = self.vertices[i as usize];
                    let p = gltf(vertex.position) * 0.01;
                    min = min.min(p);
                    max = max.max(p);
                    positions.extend(p.to_array().into_iter().flat_map(f32::to_le_bytes));
                    normals.extend(
                        gltf(vertex.normal)
                            .to_array()
                            .into_iter()
                            .flat_map(f32::to_le_bytes),
                    );
                    if self.atlas.is_some() {
                        paint.extend(vertex.uv.to_array().into_iter().flat_map(f32::to_le_bytes));
                    } else {
                        paint.extend(
                            vertex
                                .ink
                                .into_iter()
                                .map(linear)
                                .flat_map(f32::to_le_bytes),
                        );
                    }
                    n += 1;
                    (n - 1) as u32
                });
                indices.extend(index.to_le_bytes());
            }
            let pos = bin.attribute(n, "VEC3", &positions);
            bin.accessors[pos]["min"] = json!(min.to_array());
            bin.accessors[pos]["max"] = json!(max.to_array());
            let mut attrs = json!({"POSITION":pos,"NORMAL":bin.attribute(n,"VEC3",&normals)});
            let mut pbr =
                json!({"metallicFactor":0.0,"roughnessFactor":material.roughness as f32 * 0.01});
            if self.atlas.is_some() {
                attrs["TEXCOORD_0"] = json!(bin.attribute(n, "VEC2", &paint));
                pbr["baseColorTexture"] = json!({"index":0});
            } else {
                attrs["COLOR_0"] = json!(bin.attribute(n, "VEC3", &paint));
            }
            let ix = bin.attribute(faces.len(), "SCALAR", &indices);
            primitives.push(json!({"attributes":attrs,"indices":ix,"material":materials.len()}));
            materials.push(json!({"name":material.name,"pbrMetallicRoughness":pbr}));
        }
        let mut doc = json!({
            "asset":{"version":"2.0","generator":"Blockloom"},
            "scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"mesh":0}],
            "meshes":[{"primitives":primitives}],"materials":materials
        });
        if let Some(img) = &self.atlas {
            let view = bin.push(&png(img)?);
            doc["images"] = json!([{"bufferView":view,"mimeType":"image/png"}]);
            doc["textures"] = json!([{"source":0,"sampler":0}]);
            doc["samplers"] =
                json!([{"magFilter":9729,"minFilter":9987,"wrapS":33071,"wrapT":33071}]);
        }
        doc["buffers"] = json!([{"byteLength":bin.data.len()}]);
        doc["bufferViews"] = Value::Array(bin.views);
        doc["accessors"] = Value::Array(bin.accessors);
        let mut manifest = serde_json::to_vec(&doc).map_err(|e| e.to_string())?;
        manifest.resize(manifest.len().next_multiple_of(4), b' ');
        let mut out = b"glTF".to_vec();
        out.extend(2u32.to_le_bytes());
        out.extend(((28 + manifest.len() + bin.data.len()) as u32).to_le_bytes());
        for (tag, bytes) in [(b"JSON", manifest), (b"BIN\0", bin.data)] {
            out.extend((bytes.len() as u32).to_le_bytes());
            out.extend(tag);
            out.extend(bytes);
        }
        Ok(out)
    }
}
