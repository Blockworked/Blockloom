//! Desktop counterpart of Loom's model-import.js. Store triangle streams and
//! sampled clips so the player never has to open an untrusted asset file.
use super::{HUMAN, Images, MIB, Path, Value, json, read_image};
use glam::{Mat4, Quat, Vec3};
use gltf::animation::{Interpolation, util::ReadOutputs};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
const BAD: &str =
    "Use a valid self-contained triangle GLB or OBJ (8 MiB, 16,000 vertices, 24,000 triangles)";
type Result<T> = std::result::Result<T, &'static str>;

impl Images {
    pub(super) fn model(
        &mut self,
        path: &str,
        root: Option<&Path>,
    ) -> std::result::Result<(String, [f64; 3]), String> {
        if let Some(saved) = self.model_paths.get(path) {
            return Ok(saved.clone());
        }
        if self.model_paths.len() >= 64 {
            return Err("Use up to 64 models".into());
        }
        let bytes = read_image(
            root.ok_or("Save the project before exporting its model")?,
            path,
        )?;
        if bytes.len() > 8 * MIB {
            return Err(BAD.into());
        }
        let (id, mut baked) = if bytes == blockloom_core::human::GLB {
            (
                HUMAN.to_string(),
                serde_json::from_reader::<_, Value>(flate2::read::GzDecoder::new(
                    &include_bytes!("../../../res/models/human.loom.gz")[..],
                ))
                .expect("bundled Loom mesh"),
            )
        } else {
            let id = format!("mesh-{}", &format!("{:x}", Sha256::digest(&bytes))[..32]);
            let ext = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
            let baked = match ext.as_str() {
                "glb" => glb(&bytes),
                "obj" => obj(&bytes),
                _ => Err(BAD),
            }?;
            (id, baked)
        };
        let scale = std::array::from_fn(|i| baked["scale"][i].as_f64().unwrap());
        if !self.meshes.contains_key(&id) {
            let size = serde_json::to_vec(&baked["model"]).unwrap().len();
            if size + self.extra > 128 * MIB {
                return Err("Reduce combined model and texture size below 128 MiB".into());
            }
            self.extra += size;
            self.meshes.insert(id.clone(), baked["model"].take());
        }
        self.model_paths.insert(path.into(), (id.clone(), scale));
        Ok((id, scale))
    }
}

fn pack(data: impl IntoIterator<Item = u8>) -> Value {
    const HEX: &[u8] = b"0123456789abcdef";
    let mut chunks = vec![];
    let mut s = String::new();
    for x in data {
        s.push(HEX[(x >> 4) as usize] as char);
        s.push(HEX[(x & 15) as usize] as char);
        if s.len() == 4096 {
            chunks.push(Value::String(std::mem::take(&mut s)))
        }
    }
    if !s.is_empty() {
        chunks.push(Value::String(s))
    }
    Value::Array(chunks)
}
fn byte(v: f32) -> u8 {
    (v.clamp(0., 1.) * 255.).round() as u8
}
struct Bounds {
    center: Vec3,
    scale: Vec3,
}
impl Bounds {
    fn new(points: &[Vec3]) -> Result<Self> {
        if !(3..=16000).contains(&points.len())
            || points
                .iter()
                .any(|v| !v.is_finite() || v.abs().max_element() > 1e6)
        {
            return Err(BAD);
        }
        let min = points.iter().copied().reduce(Vec3::min).unwrap();
        let max = points.iter().copied().reduce(Vec3::max).unwrap();
        let scale = (max - min).max(Vec3::splat(0.01));
        if scale.max_element() > 1e5 {
            return Err(BAD);
        }
        Ok(Self {
            center: (min + max) * 0.5,
            scale,
        })
    }
    fn frame(&self, points: &[Vec3]) -> Result<Value> {
        let mut bytes = Vec::with_capacity(points.len() * 6);
        for p in points {
            for v in ((*p - self.center) / self.scale * 2048.).round().to_array() {
                if !v.is_finite() || v.abs() > 32767. {
                    return Err("Reduce animation travel relative to model size");
                }
                bytes.extend((v as i16).to_le_bytes());
            }
        }
        Ok(pack(bytes))
    }
    fn mesh(&self, v: &[Vec3], indices: Vec<u16>, colors: Vec<u8>) -> Result<Value> {
        if indices.is_empty()
            || indices.len() > 72000
            || indices.len() % 3 != 0
            || indices.iter().any(|&i| i as usize >= v.len())
            || colors.len() != 3 * v.len()
        {
            return Err(BAD);
        }
        Ok(
            json!({"scale":self.scale.to_array(),"model":{"positions":self.frame(v)?,"indices":pack(indices.into_iter().flat_map(u16::to_le_bytes)),"colors":pack(colors),"normals":null,"texture":null,"metalness":0,"roughness":191,"clips":[]}}),
        )
    }
}

fn obj(bytes: &[u8]) -> Result<Value> {
    let mut v = vec![];
    let mut indices = vec![];
    let mut colors = vec![];
    for line in std::str::from_utf8(bytes).map_err(|_| BAD)?.lines() {
        if line.len() > 65536 {
            return Err(BAD);
        }
        let mut parts = line.split('#').next().unwrap().split_whitespace();
        match parts.next() {
            Some("v") => {
                let p = parts
                    .map(|x| x.parse::<f32>().map_err(|_| BAD))
                    .collect::<Result<Vec<_>>>()?;
                if p.len() < 3 || v.len() >= 16000 || !p.iter().all(|x| x.is_finite()) {
                    return Err(BAD);
                }
                v.push(Vec3::from_slice(&p));
                colors.extend(if p.len() == 6 {
                    Vec3::from_slice(&p[3..]).to_array().map(byte)
                } else {
                    [255; 3]
                });
            }
            Some("f") => {
                let mut face = vec![];
                for word in parts {
                    let j = word
                        .split('/')
                        .next()
                        .unwrap()
                        .parse::<i64>()
                        .map_err(|_| BAD)?;
                    let i = if j < 0 { v.len() as i64 + j } else { j - 1 };
                    if i < 0 || i >= v.len() as i64 {
                        return Err(BAD);
                    }
                    if face.len() >= 2 {
                        if indices.len() >= 72000 {
                            return Err(BAD);
                        }
                        indices.extend([face[0], *face.last().unwrap(), i as u16]);
                    }
                    face.push(i as u16);
                }
                if face.len() < 3 {
                    return Err(BAD);
                }
            }
            _ => {}
        }
    }
    Bounds::new(&v)?.mesh(&v, indices, colors)
}

#[derive(Clone, Copy)]
struct Local {
    t: Vec3,
    r: Quat,
    s: Vec3,
}
enum Track {
    T(Vec<Vec3>),
    R(Vec<Quat>),
    S(Vec<Vec3>),
}
struct Channel {
    node: usize,
    times: Vec<f32>,
    values: Track,
    step: bool,
}
impl Channel {
    fn apply(&self, t: f32, locals: &mut [Local]) {
        let i = self.times.partition_point(|&x| x <= t).saturating_sub(1);
        let j = (i + 1).min(self.times.len() - 1);
        let w = if self.step || i == j {
            0.
        } else {
            ((t - self.times[i]) / (self.times[j] - self.times[i])).clamp(0., 1.)
        };
        let l = &mut locals[self.node];
        match &self.values {
            Track::T(v) => l.t = v[i].lerp(v[j], w),
            Track::S(v) => l.s = v[i].lerp(v[j], w),
            Track::R(v) => l.r = v[i].slerp(v[j], w),
        }
    }
}
fn decode(view: &[u8]) -> Result<image::RgbaImage> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(view))
        .with_guessed_format()
        .map_err(|_| BAD)?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(96 * 1024 * 1024);
    reader.limits(limits);
    let img = reader
        .decode()
        .map_err(|_| "Embed each base color texture as a PNG or JPEG of 4096 pixels or smaller")?;
    Ok(if img.width() > 256 || img.height() > 256 {
        img.thumbnail(256, 256)
    } else {
        img
    }
    .to_rgba8())
}

/// One base color texture, or up to 8 resized to a shared size and stacked as
/// layers with each vertex's layer. `None` is a white layer for untextured parts.
fn texture(views: &[Option<&[u8]>], uv: Vec<[f32; 2]>, layer: Vec<u8>) -> Result<Value> {
    let images = views
        .iter()
        .map(|v| match v {
            Some(view) => decode(view),
            None => Ok(image::RgbaImage::from_pixel(1, 1, image::Rgba([255; 4]))),
        })
        .collect::<Result<Vec<_>>>()?;
    let (mut w, mut h) = images
        .iter()
        .zip(views)
        .filter(|(_, v)| v.is_some())
        .fold((1, 1), |(w, h), (i, _)| {
            (w.max(i.width()), h.max(i.height()))
        });
    // All layers together stay within one 256 x 256 texture.
    let n = images.len() as f64;
    let fit = (65536. / (n * w as f64 * h as f64)).sqrt();
    if fit < 1. {
        w = ((w as f64 * fit).floor() as u32).max(1);
        h = ((h as f64 * fit).floor() as u32).max(1);
    }
    let mut pixels = Vec::with_capacity(images.len() * (w * h * 4) as usize);
    for img in images {
        let img = if img.dimensions() == (w, h) {
            img
        } else {
            image::imageops::resize(&img, w, h, image::imageops::FilterType::Triangle)
        };
        pixels.extend(img.into_raw());
    }
    if uv
        .iter()
        .flatten()
        .any(|v| !v.is_finite() || v.abs() >= 16.)
    {
        return Err("Keep texture coordinates within -16 to 16");
    }
    let mut out = json!({"width":w,"height":h,"pixels":pack(pixels),"uv":pack(uv.into_iter().flatten().flat_map(|x|((x*2047.).round() as i16).to_le_bytes()))});
    if views.len() > 1 {
        out["layer"] = pack(layer);
    }
    Ok(out)
}

fn glb(bytes: &[u8]) -> Result<Value> {
    let gltf = gltf::Gltf::from_slice(bytes).map_err(|_| BAD)?;
    let data = gltf.blob.as_deref().ok_or(BAD)?;
    let doc = &gltf.document;
    if doc.buffers().len() != 1
        || !matches!(
            doc.buffers().next().unwrap().source(),
            gltf::buffer::Source::Bin
        )
        || doc.nodes().len() > 512
        || doc.animations().len() > 8
        || doc.accessors().len() > 2048
        || doc.extensions_required().next().is_some()
    {
        return Err(BAD);
    }
    let mut count = 0usize;
    for view in doc.views() {
        if view.offset().saturating_add(view.length()) > data.len() {
            return Err(BAD);
        }
    }
    for a in doc.accessors() {
        count = count.saturating_add(a.count());
        let view = a.view().ok_or(BAD)?;
        if a.sparse().is_some()
            || count > 600000
            || a.count() == 0
            || a.offset()
                .saturating_add((a.count() - 1).saturating_mul(view.stride().unwrap_or(a.size())))
                .saturating_add(a.size())
                > view.length()
        {
            return Err(BAD);
        }
    }
    let buffer = |_: gltf::buffer::Buffer<'_>| Some(data);
    let scene = doc
        .default_scene()
        .or_else(|| doc.scenes().next())
        .ok_or(BAD)?;
    let mut stack: Vec<_> = scene.nodes().map(|n| (n, None)).collect();
    let mut order = vec![];
    let mut parents = vec![None; doc.nodes().len()];
    let mut seen = HashSet::new();
    let mut locals = vec![
        Local {
            t: Vec3::ZERO,
            r: Quat::IDENTITY,
            s: Vec3::ONE
        };
        doc.nodes().len()
    ];
    let mut vertices = vec![];
    let mut indices = vec![];
    let mut colors = vec![];
    let mut joints = vec![];
    let mut weights = vec![];
    let mut owners = vec![];
    let mut skin = None;
    // Each primitive's base color image (None when it has none) and its vertices' layer.
    let mut views: Vec<Option<usize>> = vec![];
    let mut layer = vec![];
    let mut uv = vec![];
    let mut metallic = 0.;
    let mut roughness = 0.;
    while let Some((node, parent)) = stack.pop() {
        let i = node.index();
        if !seen.insert(i) {
            return Err(BAD);
        }
        order.push(i);
        parents[i] = parent;
        stack.extend(node.children().map(|child| (child, Some(i))));
        let (t, r, s) = node.transform().decomposed();
        locals[i] = Local {
            t: t.into(),
            r: Quat::from_array(r).normalize(),
            s: s.into(),
        };
        let Some(mesh) = node.mesh() else { continue };
        if !vertices.is_empty() && skin != node.skin().map(|s| s.index()) {
            return Err("Combine the character into a single skin before publishing");
        }
        skin = node.skin().map(|s| s.index());
        for p in mesh.primitives() {
            if p.mode() != gltf::mesh::Mode::Triangles || p.morph_targets().len() > 0 {
                return Err("Triangulate the model and bake morph targets before publishing");
            }
            let reader = p.reader(buffer);
            let pos = reader.read_positions().ok_or(BAD)?;
            let start = vertices.len();
            let n = pos.len();
            if n + start > 16000 {
                return Err(BAD);
            }
            vertices.extend(pos.map(Vec3::from));
            owners.extend(std::iter::repeat_n(i, n));
            let ids = reader
                .read_indices()
                .map(|it| it.into_u32().collect::<Vec<_>>())
                .unwrap_or_else(|| (0..n as u32).collect());
            if ids.len() % 3 != 0 || ids.len() + indices.len() > 72000 {
                return Err(BAD);
            }
            for id in ids {
                if id as usize >= n {
                    return Err(BAD);
                }
                indices.push((start + id as usize) as u16);
            }
            let material = p.material().pbr_metallic_roughness();
            let color = Vec3::from_slice(&material.base_color_factor());
            metallic += material.metallic_factor() * n as f32;
            roughness += material.roughness_factor() * n as f32;
            if let Some(c) = reader.read_colors(0) {
                colors.extend(
                    c.into_rgb_f32()
                        .flat_map(|v| (Vec3::from(v) * color).to_array().map(byte)),
                );
            } else {
                colors.extend(std::iter::repeat_n(color.to_array().map(byte), n).flatten());
            }
            let image = match material.base_color_texture() {
                Some(tex) => {
                    let gltf::image::Source::View { view, .. } = tex.texture().source().source()
                    else {
                        return Err("Embed each base color texture in the GLB");
                    };
                    let coords: Vec<_> = reader
                        .read_tex_coords(tex.tex_coord())
                        .ok_or("Give each textured part texture coordinates")?
                        .into_f32()
                        .collect();
                    if coords.len() != n {
                        return Err(BAD);
                    }
                    uv.extend(coords);
                    Some(view.index())
                }
                None => {
                    uv.extend(std::iter::repeat_n([0.; 2], n));
                    None
                }
            };
            let slot = match views.iter().position(|v| *v == image) {
                Some(i) => i,
                None if views.len() < 9 => {
                    views.push(image);
                    views.len() - 1
                }
                None => return Err("Use up to 8 base color textures per model"),
            };
            layer.extend(std::iter::repeat_n(slot as u8, n));
            if skin.is_some() {
                joints.extend(reader.read_joints(0).ok_or(BAD)?.into_u16());
                weights.extend(reader.read_weights(0).ok_or(BAD)?.into_f32());
                if joints.len() != vertices.len() || weights.len() != vertices.len() {
                    return Err(BAD);
                }
            }
        }
    }
    let mut bones = vec![];
    let mut inverse = vec![];
    let mut names = vec![];
    let mut hierarchy = vec![];
    let mut influences = vec![];
    if let Some(id) = skin {
        let skin = doc.skins().nth(id).ok_or(BAD)?;
        for node in skin.joints() {
            if !seen.contains(&node.index()) || bones.len() >= 96 {
                return Err(BAD);
            }
            let name = node
                .name()
                .map(str::to_owned)
                .unwrap_or_else(|| format!("Bone{}", bones.len()));
            if name.is_empty()
                || name.len() > 64
                || names.contains(&name)
                || !name
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b" _.:-".contains(&c))
            {
                return Err("Give each bone a unique short name");
            }
            names.push(name);
            bones.push(node.index());
        }
        for &i in &bones {
            let mut parent = parents[i];
            let mut index = -1;
            while let Some(j) = parent {
                if let Some(k) = bones.iter().position(|&x| x == j) {
                    index = k as i32;
                    break;
                }
                parent = parents[j];
            }
            hierarchy.push(index);
        }
        inverse = skin
            .reader(buffer)
            .read_inverse_bind_matrices()
            .map(|v| v.map(|m| Mat4::from_cols_array_2d(&m)).collect())
            .unwrap_or_else(|| vec![Mat4::IDENTITY; bones.len()]);
        if inverse.len() != bones.len() || bones.is_empty() {
            return Err(BAD);
        }
        for (js, ws) in joints.iter().zip(&mut weights) {
            let sum = ws.iter().sum::<f32>();
            if !sum.is_finite() || sum <= 0. {
                return Err(BAD);
            }
            for (&j, w) in js.iter().zip(ws) {
                if j as usize >= bones.len() || *w < 0. {
                    return Err(BAD);
                }
                *w /= sum;
                influences.extend([j as u8, byte(*w)]);
            }
        }
    }
    let sample = |pose: &[Local]| {
        let mut world = vec![Mat4::IDENTITY; locals.len()];
        for &i in &order {
            let l = pose[i];
            let m = Mat4::from_scale_rotation_translation(l.s, l.r, l.t);
            world[i] = parents[i].map_or(m, |p| world[p] * m);
        }
        let palette: Vec<_> = bones
            .iter()
            .zip(&inverse)
            .map(|(&b, &m)| world[b] * m)
            .collect();
        let points: Vec<_> = vertices
            .iter()
            .enumerate()
            .map(|(i, &v)| {
                if palette.is_empty() {
                    return world[owners[i]].transform_point3(v);
                }
                (0..4)
                    .map(|k| palette[joints[i][k] as usize].transform_point3(v) * weights[i][k])
                    .sum()
            })
            .collect();
        (
            points,
            bones
                .iter()
                .map(|&i| world[i].transform_point3(Vec3::ZERO))
                .collect::<Vec<_>>(),
        )
    };
    let (v, bind) = sample(&locals);
    let bounds = Bounds::new(&v)?;
    let mut out = bounds.mesh(&v, indices, colors)?;
    let model = &mut out["model"];
    model["metalness"] = json!(byte(metallic / v.len() as f32));
    model["roughness"] = json!(byte(roughness / v.len() as f32));
    if views.iter().any(Option::is_some) {
        if uv.len() != v.len() {
            return Err(BAD);
        }
        // Untextured parts keep a white layer only when they exist.
        let mut slots = views.clone();
        if let Some(blank) = views.iter().position(Option::is_none) {
            slots.remove(blank);
            slots.insert(0, None);
            for l in &mut layer {
                *l = match (*l as usize).cmp(&blank) {
                    std::cmp::Ordering::Equal => 0,
                    std::cmp::Ordering::Less => *l + 1,
                    std::cmp::Ordering::Greater => *l,
                };
            }
        }
        if slots.iter().flatten().count() > 8 {
            return Err("Use up to 8 base color textures per model");
        }
        let images = slots
            .iter()
            .map(|slot| {
                slot.map(|index| {
                    let view = doc.views().nth(index).ok_or(BAD)?;
                    Ok(&data[view.offset()..view.offset() + view.length()])
                })
                .transpose()
            })
            .collect::<Result<Vec<_>>>()?;
        model["texture"] = texture(&images, uv, layer)?;
    }
    let normalize = |points: Vec<Vec3>| {
        points
            .into_iter()
            .map(|p| {
                let q = (p - bounds.center) / bounds.scale;
                if !q.is_finite() || q.abs().max_element() > 32. {
                    return Err(BAD);
                }
                Ok(q.to_array())
            })
            .collect::<Result<Vec<_>>>()
    };
    let mut poses = vec![];
    let mut clips = vec![];
    let mut labels = HashSet::new();
    let budget = (320000 / v.len()).min(10000 / bones.len().max(1)) / doc.animations().len().max(1);
    for animation in doc.animations() {
        let name = animation
            .name()
            .map(str::to_owned)
            .unwrap_or_else(|| format!("Animation{}", animation.index()));
        if !labels.insert(name.clone())
            || name.is_empty()
            || name.len() > 48
            || !name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b" _.-".contains(&c))
        {
            return Err(
                "Give each animation a unique short name with letters, digits, spaces, dots, underscores or hyphens",
            );
        }
        let mut duration = 0f32;
        let mut channels = vec![];
        let mut keys = 0;
        for c in animation.channels() {
            let r = c.reader(buffer);
            let times: Vec<_> = r.read_inputs().ok_or(BAD)?.collect();
            keys += times.len();
            if keys > 300000
                || times.is_empty()
                || times.iter().any(|t| !t.is_finite() || *t < 0.)
                || times.windows(2).any(|w| w[1] <= w[0])
            {
                return Err(BAD);
            }
            duration = duration.max(*times.last().unwrap());
            let step = match c.sampler().interpolation() {
                Interpolation::Linear => false,
                Interpolation::Step => true,
                _ => return Err("Bake cubic animation curves to linear keyframes"),
            };
            let values = match r.read_outputs().ok_or(BAD)? {
                ReadOutputs::Translations(v) if v.len() == times.len() => {
                    Track::T(v.map(Vec3::from).collect())
                }
                ReadOutputs::Scales(v) if v.len() == times.len() => {
                    Track::S(v.map(Vec3::from).collect())
                }
                ReadOutputs::Rotations(v) => {
                    let q: Vec<_> = v
                        .into_f32()
                        .map(|x| Quat::from_array(x).normalize())
                        .collect();
                    if q.len() != times.len() || q.iter().any(|r| !r.is_finite()) {
                        return Err(BAD);
                    }
                    Track::R(q)
                }
                _ => return Err(BAD),
            };
            channels.push(Channel {
                node: c.target().node().index(),
                times,
                values,
                step,
            });
        }
        if duration <= 0. || duration > 3600. || budget < 2 {
            return Err(BAD);
        }
        let count = budget.min(120).min((duration * 15.).ceil() as usize + 1);
        let mut frames = vec![];
        let mut sampled = vec![];
        for k in 0..count {
            let mut pose = locals.clone();
            for c in &channels {
                c.apply(duration * k as f32 / (count - 1) as f32, &mut pose);
            }
            let (points, joints) = sample(&pose);
            frames.push(bounds.frame(&points)?);
            sampled.push(normalize(joints)?);
        }
        poses.push(sampled);
        clips.push(json!({"name":name,"duration":duration,"frames":frames}));
    }
    model["clips"] = Value::Array(clips);
    if !bones.is_empty() {
        model["skeleton"] = json!({"names":names,"parents":hierarchy,"weights":pack(influences),"bind":normalize(bind)?,"poses":poses});
    }
    Ok(out)
}
