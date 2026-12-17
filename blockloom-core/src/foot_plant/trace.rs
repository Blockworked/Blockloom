//! Where a bone goes through one clip of a binary glTF, in model space, and
//! when a foot is planted. Read straight from the file so a rig's stance can
//! be measured without a renderer.

use glam::{Mat4, Quat, Vec3};
use serde_json::Value;

/// A bone's model-space position, sampled evenly over one clip.
#[derive(Debug, Clone, PartialEq)]
pub struct ClipTrace {
    /// Seconds.
    pub duration: f32,
    /// `samples[i]` is at phase `i / (len - 1)`; the last equals the loop end.
    pub samples: Vec<Vec3>,
}

impl ClipTrace {
    /// The position at `phase`, wrapped into one cycle and interpolated.
    pub fn at(&self, phase: f32) -> Vec3 {
        let n = self.samples.len();
        if n < 2 {
            return self.samples.first().copied().unwrap_or(Vec3::ZERO);
        }
        let at = phase.rem_euclid(1.0) * (n - 1) as f32;
        let i = (at.floor() as usize).min(n - 2);
        self.samples[i].lerp(self.samples[i + 1], at - i as f32)
    }
}

/// A run of phase where a foot is down. Wraps when `start > end`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StanceBand {
    pub start: f32,
    pub end: f32,
}

impl StanceBand {
    pub const ALWAYS: StanceBand = StanceBand {
        start: 0.0,
        end: 1.0,
    };

    pub fn contains(&self, phase: f32) -> bool {
        let p = phase.rem_euclid(1.0);
        if self.length() >= 1.0 {
            true
        } else if self.start <= self.end {
            p >= self.start && p <= self.end
        } else {
            p >= self.start || p <= self.end
        }
    }

    /// Fraction of the cycle it covers.
    pub fn length(&self) -> f32 {
        if self.end - self.start >= 1.0 {
            1.0
        } else {
            (self.end - self.start).rem_euclid(1.0)
        }
    }
}

/// The longest stretch of the cycle where the bone is within `tolerance`
/// of its lowest point along `up`. The whole cycle when it never rises.
pub fn find_stance(trace: &ClipTrace, up: Vec3, tolerance: f32) -> Option<StanceBand> {
    // The last sample repeats the first, so the cycle has `n` distinct ones.
    let n = trace.samples.len().checked_sub(1).filter(|&n| n >= 2)?;
    let height: Vec<f32> = trace.samples[..n].iter().map(|p| p.dot(up)).collect();
    let low = height.iter().copied().fold(f32::INFINITY, f32::min);
    let down: Vec<bool> = height.iter().map(|&h| h <= low + tolerance).collect();
    if down.iter().all(|&d| d) {
        return Some(StanceBand::ALWAYS);
    }
    // Start the scan just after a lifted sample so a wrapping run stays whole.
    let lifted = down.iter().position(|&d| !d)?;
    let (mut best, mut run_start, mut run) = ((0, 0), 0, 0);
    for k in 1..=n {
        let i = (lifted + k) % n;
        if down[i] {
            if run == 0 {
                run_start = i;
            }
            run += 1;
            if run > best.1 {
                best = (run_start, run);
            }
        } else {
            run = 0;
        }
    }
    if best.1 == 0 {
        return None;
    }
    let start = best.0 as f32 / n as f32;
    let end = ((best.0 + best.1 - 1) % n) as f32 / n as f32;
    Some(StanceBand { start, end })
}

/// How fast the planted bone travels across the ground during `band`, in
/// model units a second at 1x playback: the body speed at which this clip
/// would not slide.
pub fn stance_speed(trace: &ClipTrace, band: StanceBand, up: Vec3) -> f32 {
    let length = band.length();
    if length <= 0.0 || length >= 1.0 || trace.duration <= 0.0 {
        return 0.0;
    }
    let flat = |p: Vec3| p - up * p.dot(up);
    let travel = flat(trace.at(band.start + length)) - flat(trace.at(band.start));
    travel.length() / (length * trace.duration)
}

/// The horizontal direction the planted bone moves during `band`. Bodies
/// walk the opposite way.
pub fn stance_direction(trace: &ClipTrace, band: StanceBand, up: Vec3) -> Vec3 {
    let flat = |p: Vec3| p - up * p.dot(up);
    (flat(trace.at(band.start + band.length())) - flat(trace.at(band.start))).normalize_or_zero()
}

/// Samples `bone`'s model-space position through `clip` of a binary glTF,
/// at `samples + 1` even steps.
pub fn trace_bone(glb: &[u8], clip: &str, bone: &str, samples: usize) -> Result<ClipTrace, String> {
    let file = Glb::read(glb)?;
    let nodes = file.json["nodes"]
        .as_array()
        .ok_or("the model has no nodes: export it with its skeleton")?;
    let index = nodes
        .iter()
        .position(|n| n["name"].as_str() == Some(bone))
        .ok_or_else(|| format!("the model has no bone called \"{bone}\": check the bone name"))?;
    let animation = file.json["animations"]
        .as_array()
        .and_then(|all| all.iter().find(|a| a["name"].as_str() == Some(clip)))
        .ok_or_else(|| format!("the model has no clip called \"{clip}\": check the clip name"))?;
    let channels = Channel::all(&file, animation)?;
    let duration = channels
        .iter()
        .filter_map(|c| c.times.last().copied())
        .fold(0.0f32, f32::max);
    let mut parents = vec![None; nodes.len()];
    for (p, node) in nodes.iter().enumerate() {
        for child in node["children"].as_array().into_iter().flatten() {
            if let Some(c) = child
                .as_u64()
                .map(|c| c as usize)
                .filter(|&c| c < nodes.len())
            {
                parents[c] = Some(p);
            }
        }
    }
    let rest: Vec<Trs> = nodes.iter().map(Trs::of).collect();
    let steps = samples.max(1);
    let samples = (0..=steps)
        .map(|k| {
            let time = duration * k as f32 / steps as f32;
            let mut pose = rest.clone();
            for channel in &channels {
                channel.apply(time, &mut pose[channel.node]);
            }
            let mut at = Some(index);
            let mut world = Mat4::IDENTITY;
            while let Some(i) = at {
                world = pose[i].matrix() * world;
                at = parents[i];
            }
            world.w_axis.truncate()
        })
        .collect();
    Ok(ClipTrace { duration, samples })
}

struct Glb<'a> {
    json: Value,
    bin: &'a [u8],
}

impl<'a> Glb<'a> {
    fn read(bytes: &'a [u8]) -> Result<Self, String> {
        let not = "the model is not a binary glTF: export it as .glb";
        if bytes.get(..4) != Some(b"glTF") {
            return Err(not.to_string());
        }
        let word = |at: usize| -> Option<usize> {
            Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?) as usize)
        };
        let length = word(12).ok_or(not)?;
        let json = serde_json::from_slice(bytes.get(20..20 + length).ok_or(not)?)
            .map_err(|e| format!("the model's JSON does not parse ({e}): re-export it"))?;
        let at = 20 + length;
        let bin = match word(at) {
            Some(size) => bytes.get(at + 8..at + 8 + size).ok_or(not)?,
            None => &[],
        };
        Ok(Glb { json, bin })
    }

    /// A float accessor's values, `width` to an element.
    fn floats(&self, accessor: u64, width: usize) -> Result<Vec<f32>, String> {
        let broken = || format!("accessor {accessor} is unreadable: re-export the model");
        let a = &self.json["accessors"][accessor as usize];
        if a["componentType"].as_u64() != Some(5126) || a.get("sparse").is_some() {
            return Err(format!(
                "accessor {accessor} is not plain float data: export animations as float keys"
            ));
        }
        let count = a["count"].as_u64().ok_or_else(broken)? as usize;
        let view = &self.json["bufferViews"][a["bufferView"].as_u64().ok_or_else(broken)? as usize];
        let start =
            view["byteOffset"].as_u64().unwrap_or(0) + a["byteOffset"].as_u64().unwrap_or(0);
        let stride = view["byteStride"].as_u64().unwrap_or(width as u64 * 4) as usize;
        let mut out = Vec::with_capacity(count * width);
        for e in 0..count {
            for c in 0..width {
                let at = start as usize + e * stride + c * 4;
                let raw = self.bin.get(at..at + 4).ok_or_else(broken)?;
                out.push(f32::from_le_bytes(raw.try_into().map_err(|_| broken())?));
            }
        }
        Ok(out)
    }
}

#[derive(Clone, Copy)]
struct Trs {
    translation: Vec3,
    rotation: Quat,
    scale: Vec3,
}

impl Trs {
    fn of(node: &Value) -> Trs {
        let v = |key: &str, n: usize, default: &[f32]| -> Vec<f32> {
            node[key]
                .as_array()
                .filter(|a| a.len() == n)
                .map(|a| a.iter().map(|x| x.as_f64().unwrap_or(0.0) as f32).collect())
                .unwrap_or_else(|| default.to_vec())
        };
        if let Some(m) = node["matrix"].as_array().filter(|m| m.len() == 16) {
            let m: Vec<f32> = m.iter().map(|x| x.as_f64().unwrap_or(0.0) as f32).collect();
            let (scale, rotation, translation) =
                Mat4::from_cols_slice(&m).to_scale_rotation_translation();
            return Trs {
                translation,
                rotation,
                scale,
            };
        }
        let t = v("translation", 3, &[0.0; 3]);
        let r = v("rotation", 4, &[0.0, 0.0, 0.0, 1.0]);
        let s = v("scale", 3, &[1.0; 3]);
        Trs {
            translation: Vec3::new(t[0], t[1], t[2]),
            rotation: Quat::from_xyzw(r[0], r[1], r[2], r[3]).normalize(),
            scale: Vec3::new(s[0], s[1], s[2]),
        }
    }

    fn matrix(&self) -> Mat4 {
        Mat4::from_scale_rotation_translation(self.scale, self.rotation, self.translation)
    }
}

enum Path {
    Translation,
    Rotation,
    Scale,
}

struct Channel {
    node: usize,
    path: Path,
    step: bool,
    times: Vec<f32>,
    values: Vec<f32>,
}

impl Channel {
    fn all(file: &Glb, animation: &Value) -> Result<Vec<Channel>, String> {
        let samplers = animation["samplers"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let mut out = Vec::new();
        for channel in animation["channels"].as_array().into_iter().flatten() {
            let target = &channel["target"];
            let (Some(node), Some(sampler)) = (
                target["node"].as_u64(),
                channel["sampler"]
                    .as_u64()
                    .and_then(|s| samplers.get(s as usize)),
            ) else {
                continue;
            };
            let (path, width) = match target["path"].as_str() {
                Some("translation") => (Path::Translation, 3),
                Some("rotation") => (Path::Rotation, 4),
                Some("scale") => (Path::Scale, 3),
                _ => continue,
            };
            let step = match sampler["interpolation"].as_str().unwrap_or("LINEAR") {
                "STEP" => true,
                "LINEAR" => false,
                other => {
                    return Err(format!(
                        "{other} interpolation is not traced: export the clip with linear keys"
                    ));
                }
            };
            let input = sampler["input"].as_u64().ok_or("a sampler has no times")?;
            let output = sampler["output"]
                .as_u64()
                .ok_or("a sampler has no values")?;
            out.push(Channel {
                node: node as usize,
                path,
                step,
                times: file.floats(input, 1)?,
                values: file.floats(output, width)?,
            });
        }
        Ok(out)
    }

    fn apply(&self, time: f32, trs: &mut Trs) {
        let width = match self.path {
            Path::Rotation => 4,
            _ => 3,
        };
        let key = |i: usize| &self.values[i * width..i * width + width];
        let n = self.times.len().min(self.values.len() / width);
        if n == 0 {
            return;
        }
        let (i, t) = match self.times[..n].iter().position(|&k| k > time) {
            Some(0) => (0, 0.0),
            None => (n - 1, 0.0),
            Some(j) => {
                let (a, b) = (self.times[j - 1], self.times[j]);
                let t = if self.step || b - a <= 1e-6 {
                    0.0
                } else {
                    (time - a) / (b - a)
                };
                (j - 1, t)
            }
        };
        let next = if t > 0.0 { i + 1 } else { i };
        match self.path {
            Path::Rotation => {
                let q = |k: &[f32]| Quat::from_xyzw(k[0], k[1], k[2], k[3]).normalize();
                trs.rotation = q(key(i)).slerp(q(key(next)), t);
            }
            Path::Translation | Path::Scale => {
                let v = |k: &[f32]| Vec3::new(k[0], k[1], k[2]);
                let value = v(key(i)).lerp(v(key(next)), t);
                match self.path {
                    Path::Translation => trs.translation = value,
                    _ => trs.scale = value,
                }
            }
        }
    }
}
