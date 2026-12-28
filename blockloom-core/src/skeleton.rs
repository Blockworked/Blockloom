//! A model file's bones, read straight from its glTF with no renderer: their
//! names and rest pose, where one goes while clips play, and which of them
//! are a body's hands, feet, head and eyes. The simulation and the editor
//! both ask it, so neither needs the drawn model.

use crate::animation::{AnimationSpec, ModelIk};
use crate::grab::{Hand, Pose};
use crate::limb;
use glam::{Mat4, Quat, Vec3};
use serde_json::Value;

/// One node of the model.
#[derive(Debug, Clone)]
pub struct Bone {
    pub name: String,
    pub parent: Option<usize>,
    /// A skin moves vertices with it.
    pub joint: bool,
    rest: Trs,
}

/// One animation, as keys per bone.
#[derive(Debug, Clone)]
pub struct ClipKeys {
    /// The file's name for it, or `AnimationN` by its index.
    pub name: String,
    pub seconds: f32,
    channels: Vec<Channel>,
    /// Why its keys can't be read. Such a clip moves nothing here.
    pub broken: Option<String>,
}

/// A model file's bones and clips.
#[derive(Debug, Clone, Default)]
pub struct Skeleton {
    pub bones: Vec<Bone>,
    pub clips: Vec<ClipKeys>,
}

/// A clip playing on an animation layer, in the file's own names.
#[derive(Debug, Clone, Copy)]
pub struct LayerClip<'a> {
    pub layer: &'a str,
    pub clip: &'a str,
    pub time: f32,
    pub weight: f32,
}

/// An arm in its body's frame, before the actor's own scale: -Z ahead, +X to
/// the right.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Arm {
    pub shoulder: Vec3,
    pub elbow: Vec3,
    /// The closed fist, turned as a VR grip is.
    pub palm: Pose,
    /// Where the hand rests on something without a grip point.
    pub rests: Vec3,
}

impl Skeleton {
    /// Reads a `.glb`, or a `.gltf`'s JSON. A `.gltf` keeps its keys in other
    /// files, so its clips move nothing here.
    pub fn read(bytes: &[u8]) -> Result<Skeleton, String> {
        let file = if bytes.trim_ascii_start().starts_with(b"{") {
            Glb {
                json: serde_json::from_slice(bytes).map_err(|e| {
                    format!("the model's JSON does not parse ({e}): export it again")
                })?,
                bin: None,
            }
        } else {
            Glb::read(bytes)?
        };
        let nodes = file.json["nodes"]
            .as_array()
            .ok_or("the model has no nodes: export it with its skeleton")?;
        let mut parents = vec![None; nodes.len()];
        for (p, node) in nodes.iter().enumerate() {
            for child in node["children"].as_array().into_iter().flatten() {
                // Only a parent listed after its child could make a loop.
                if let Some(slot) = child.as_u64().and_then(|c| parents.get_mut(c as usize)) {
                    *slot = Some(p);
                }
            }
        }
        for start in 0..parents.len() {
            let up = std::iter::successors(parents[start], |&at| parents[at]);
            if up.take(parents.len() + 1).count() > parents.len() {
                return Err("the model's nodes are their own parents: export it again".into());
            }
        }
        let mut joints = vec![false; nodes.len()];
        for skin in file.json["skins"].as_array().into_iter().flatten() {
            for joint in skin["joints"].as_array().into_iter().flatten() {
                if let Some(slot) = joint.as_u64().and_then(|j| joints.get_mut(j as usize)) {
                    *slot = true;
                }
            }
        }
        let bones = nodes
            .iter()
            .enumerate()
            .map(|(i, node)| Bone {
                name: node["name"].as_str().unwrap_or_default().to_string(),
                parent: parents[i],
                joint: joints[i],
                rest: Trs::of(node),
            })
            .collect::<Vec<_>>();
        let clips = file.json["animations"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
            .map(|(i, animation)| {
                let name = animation["name"].as_str().map(str::trim);
                let (channels, broken) = match Channel::all(&file, animation, bones.len()) {
                    Ok(channels) => (channels, None),
                    Err(why) => (Vec::new(), Some(why)),
                };
                ClipKeys {
                    name: name
                        .filter(|n| !n.is_empty())
                        .map_or_else(|| format!("Animation{i}"), str::to_string),
                    seconds: channels
                        .iter()
                        .filter_map(|c| c.times.last().copied())
                        .fold(0.0, f32::max),
                    channels,
                    broken,
                }
            })
            .collect();
        Ok(Skeleton { bones, clips })
    }

    /// Only a model file's bones, without reading its meshes or its clips.
    pub fn bones_in(path: &std::path::Path) -> Result<Skeleton, String> {
        use std::io::Read;
        let failed = |e: std::io::Error| format!("can't read {} ({e})", path.display());
        let mut file = std::fs::File::open(path).map_err(failed)?;
        let mut head = [0u8; 20];
        file.read_exact(&mut head).map_err(failed)?;
        let mut json = Vec::new();
        if head.starts_with(b"glTF") {
            let length = u32::from_le_bytes([head[12], head[13], head[14], head[15]]);
            file.take(length.into())
                .read_to_end(&mut json)
                .map_err(failed)?;
        } else {
            json.extend(head);
            file.read_to_end(&mut json).map_err(failed)?;
        }
        let mut model = Skeleton::read(&json)?;
        model.clips.clear();
        Ok(model)
    }

    /// The bone called `name`, in any case.
    pub fn find(&self, name: &str) -> Option<usize> {
        let wanted = name.trim();
        if wanted.is_empty() {
            return None;
        }
        self.bones
            .iter()
            .position(|bone| bone.name.eq_ignore_ascii_case(wanted))
    }

    pub fn find_clip(&self, name: &str) -> Option<&ClipKeys> {
        self.clips
            .iter()
            .find(|clip| clip.name.eq_ignore_ascii_case(name.trim()))
    }

    /// The bone called `name`, or else the one the body part `name` starts at.
    pub fn find_part(&self, ik: Option<&ModelIk>, name: &str) -> Option<usize> {
        self.find(name).or_else(|| {
            let (bone, up) = ik?.part(name)?;
            self.chain(self.find(bone)?).nth(up)
        })
    }

    /// Which of `spec`'s layers owns `bone`, by index: the last that names it
    /// or anything above it.
    pub fn layer_of(&self, spec: &AnimationSpec, bone: usize) -> Option<usize> {
        let above: Vec<usize> = self.chain(bone).collect();
        spec.layers.iter().rposition(|layer| {
            layer.bones.iter().any(|name| {
                self.find_part(spec.ik.as_ref(), name)
                    .is_some_and(|named| above.contains(&named))
            })
        })
    }

    /// `bone` and everything above it, the root last.
    pub fn chain(&self, bone: usize) -> impl Iterator<Item = usize> + '_ {
        std::iter::successors(Some(bone), |&at| self.bones[at].parent)
    }

    /// A limb by its end: the end's two parents, then the end (shoulder,
    /// elbow, wrist, or hip, knee, ankle).
    pub fn limb(&self, end: usize) -> Option<[usize; 3]> {
        let middle = self.bones.get(end)?.parent?;
        Some([self.bones[middle].parent?, middle, end])
    }

    pub fn children(&self, bone: usize) -> impl Iterator<Item = usize> + '_ {
        (0..self.bones.len()).filter(move |&i| self.bones[i].parent == Some(bone))
    }

    /// Where `bone` is in the model's frame while clips play. `playing`
    /// answers each bone's clips with their time and weight, since a layer
    /// may own part of the body.
    pub fn world<'a>(
        &self,
        bone: usize,
        playing: impl Fn(usize) -> Vec<(&'a ClipKeys, f32, f32)>,
    ) -> Mat4 {
        self.chain(bone).fold(Mat4::IDENTITY, |below, at| {
            self.local(at, &playing(at)).matrix() * below
        })
    }

    /// Where `bone` is with nothing playing.
    pub fn rest(&self, bone: usize) -> Mat4 {
        self.world(bone, |_| Vec::new())
    }

    /// A bone's own transform with its clips blended the way the renderer
    /// blends them: each in turn, by its share of the weight so far.
    fn local(&self, bone: usize, playing: &[(&ClipKeys, f32, f32)]) -> Trs {
        let rest = self.bones[bone].rest;
        let mut out = rest;
        let mut totals = [0.0f32; 3];
        for (clip, time, weight) in playing {
            if *weight <= 0.0 {
                continue;
            }
            for channel in clip.channels.iter().filter(|c| c.node == bone) {
                let mut keyed = rest;
                channel.apply(*time, &mut keyed);
                let total = &mut totals[channel.path as usize];
                *total += weight;
                let share = weight / *total;
                match channel.path {
                    Path::Translation => {
                        out.translation = out.translation.lerp(keyed.translation, share)
                    }
                    Path::Rotation => out.rotation = out.rotation.slerp(keyed.rotation, share),
                    Path::Scale => out.scale = out.scale.lerp(keyed.scale, share),
                }
            }
        }
        out
    }

    /// Where one arm of an actor drawn with this model at `scale` is while
    /// `base` plays (each clip's name, weight and time) and `layers` over it.
    /// `None` when `spec` doesn't name that hand.
    pub fn arm(
        &self,
        spec: &AnimationSpec,
        hand: Hand,
        scale: [f32; 3],
        base: &[(String, f32, f32)],
        layers: &[LayerClip],
    ) -> Option<Arm> {
        let ik = spec.ik.as_ref()?;
        let bones = self.limb(self.find(ik.hand(hand))?)?;
        // A layer's bones take its share of its clip, and the rest of the base.
        let playing = |bone: usize| {
            let layer = self.layer_of(spec, bone).map(|i| &spec.layers[i].name);
            let over = layer.and_then(|name| {
                let mut plays = layers.iter();
                let play = plays.find(|play| play.layer.eq_ignore_ascii_case(name))?;
                Some((
                    self.find_clip(play.clip)?,
                    play.time,
                    play.weight.clamp(0.0, 1.0),
                ))
            });
            let keep = 1.0 - over.map_or(0.0, |(_, _, weight)| weight);
            let base = base.iter().filter_map(|(clip, weight, time)| {
                Some((self.find_clip(clip)?, *time, weight * keep))
            });
            base.chain(over).collect()
        };
        // glTF's front is +Z and an actor's -Z, so the model stands turned.
        let stand = Mat4::from_scale_rotation_translation(
            Vec3::from(scale),
            Quat::from_rotation_y(std::f32::consts::PI),
            Vec3::ZERO,
        );
        let pose = |at: Mat4| {
            let (_, rotation, position) = (stand * at).to_scale_rotation_translation();
            Pose::new(position, rotation)
        };
        let ahead = self.stands_ahead();
        let rest = |bone: usize| {
            let at = pose(self.rest(bone));
            Pose::new(ahead * at.position, ahead * at.rotation)
        };
        let [shoulder, elbow, wrist] = bones.map(rest);
        let knuckles: Vec<Vec3> = self
            .children(bones[2])
            .map(|finger| rest(finger).position)
            .collect();
        let palm = limb::palm(elbow.position, &wrist, &knuckles);
        let reach =
            shoulder.position.distance(elbow.position) + elbow.position.distance(wrist.position);
        let rests = limb::resting_place(shoulder.position, reach);
        let [shoulder, elbow, wrist] = bones.map(|bone| pose(self.world(bone, playing)));
        Some(Arm {
            shoulder: shoulder.position,
            elbow: elbow.position,
            palm: wrist.then(&palm),
            rests,
        })
    }

    /// The turn that has the model's rest pose face the way its clips do (see
    /// [`faces`]).
    fn stands_ahead(&self) -> Quat {
        let bones = self.bones.iter().enumerate();
        let at = |i| self.rest(i).w_axis.truncate();
        faces(bones.map(|(i, bone)| (bone.name.as_str(), at(i)))).map_or(Quat::IDENTITY, |front| {
            Quat::from_rotation_arc(front, Vec3::Z)
        })
    }

    /// How high an ankle stands above its sole, before any scale: as far as
    /// the lowest bone of its toes, or a share of the leg without any.
    pub fn sole(&self, foot: usize) -> f32 {
        let height = |bone: usize| self.rest(bone).w_axis.y;
        let ankle = height(foot);
        let toes = (0..self.bones.len()).filter(|&i| i != foot && self.chain(i).any(|b| b == foot));
        let down = toes.map(|toe| ankle - height(toe)).fold(0.0, f32::max);
        if down > 0.0 {
            return down;
        }
        self.limb(foot)
            .map_or(0.0, |[hip, ..]| (height(hip) - ankle).max(0.0) * 0.06)
    }

    /// Fills in the parts `ik` has no name for yet with the bones that look
    /// like them, and answers how many it found.
    pub fn name_parts(&self, ik: &mut ModelIk) -> usize {
        let mut found = 0;
        let mut set = |slot: &mut String, part: Part, side: Side| {
            if slot.is_empty()
                && let Some(bone) = self.guess(part, side)
            {
                *slot = self.bones[bone].name.clone();
                found += 1;
            }
        };
        set(&mut ik.hips, Part::Hips, Side::Middle);
        set(&mut ik.head, Part::Head, Side::Middle);
        set(&mut ik.left_eye, Part::Eye, Side::Left);
        set(&mut ik.right_eye, Part::Eye, Side::Right);
        set(&mut ik.left_hand, Part::Hand, Side::Left);
        set(&mut ik.right_hand, Part::Hand, Side::Right);
        if ik.feet.is_empty() {
            let sides = [Side::Left, Side::Right];
            let feet = sides.map(|side| self.guess(Part::Foot, side));
            if let [Some(left), Some(right)] = feet {
                ik.feet = [left, right].map(|i| self.bones[i].name.clone()).into();
                found += 2;
            }
        }
        found
    }

    /// The bone whose name says it is `part` on `side`, closest to nothing
    /// but that, then nearest the root.
    fn guess(&self, part: Part, side: Side) -> Option<usize> {
        let skinned = self.bones.iter().any(|bone| bone.joint);
        (0..self.bones.len())
            .filter(|&i| self.bones[i].joint || !skinned)
            .filter_map(|i| {
                let words = words(&self.bones[i].name);
                Some(((part.score(&words, side)?, self.chain(i).count()), i))
            })
            .min()
            .map(|(_, i)| i)
    }

    /// What is wrong with the names in `ik`: a line for each part whose bone
    /// the model doesn't have, or that can't work where it sits.
    pub fn check(&self, ik: &ModelIk) -> Vec<String> {
        let mut out = Vec::new();
        for (part, name) in ik.named_parts() {
            let Some(bone) = self.find(name) else {
                out.push(format!(
                    "The model has no bone called \"{name}\" for its {part}: pick one of the model's bones"
                ));
                continue;
            };
            if (part.ends_with("hand") || part.ends_with("foot")) && self.limb(bone).is_none() {
                out.push(format!(
                    "\"{name}\" can't be the {part}: pick a bone with two bones above it, such as an arm's upper and lower"
                ));
            }
        }
        out
    }
}

/// Which way a body faces, flat, from where its left and right bones are. A
/// file's rest pose can face another way than its clips do, and a head or a
/// hand is read from that pose. `None` when no names say left and right.
pub fn faces<'a>(bones: impl Iterator<Item = (&'a str, Vec3)>) -> Option<Vec3> {
    let mut sides = [(Vec3::ZERO, 0.0f32); 2];
    for (name, at) in bones {
        let side = match Side::of(&words(name)) {
            Side::Left => &mut sides[0],
            Side::Right => &mut sides[1],
            Side::Middle => continue,
        };
        side.0 += at;
        side.1 += 1.0;
    }
    let [(left, l), (right, r)] = sides;
    if l == 0.0 || r == 0.0 {
        return None;
    }
    let left = (left / l - right / r) * Vec3::new(1.0, 0.0, 1.0);
    left.try_normalize().map(|left| left.cross(Vec3::Y))
}

#[derive(Clone, Copy, PartialEq)]
enum Side {
    Left,
    Right,
    Middle,
}

impl Side {
    fn of(words: &[String]) -> Side {
        let has = |any: [&str; 2]| words.iter().any(|w| any.contains(&w.as_str()));
        match (has(["left", "l"]), has(["right", "r"])) {
            (true, false) => Side::Left,
            (false, true) => Side::Right,
            _ => Side::Middle,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Part {
    Hips,
    Head,
    Eye,
    Hand,
    Foot,
}

/// Words that make a bone something other than the part it also names: a
/// finger, a control, the far end of the part.
const NOT_IT: &[&str] = &[
    "thumb", "index", "middle", "ring", "pinky", "little", "finger", "toe", "ball", "heel", "lid",
    "brow", "lash", "socket", "target", "pole", "ctrl", "control", "ik", "fk", "mch", "org",
    "twist", "roll", "helper", "end", "top", "nub", "tip", "prop", "weapon", "attach", "look",
    "aim", "dir",
];

impl Part {
    fn words(self) -> &'static [&'static str] {
        match self {
            Part::Hips => &["hips", "hip", "pelvis"],
            Part::Head => &["head"],
            Part::Eye => &["eye", "eyeball"],
            Part::Hand => &["hand", "wrist"],
            Part::Foot => &["foot", "ankle"],
        }
    }

    /// How many words of the name say something else, or `None` when it
    /// isn't this part.
    fn score(self, name: &[String], side: Side) -> Option<usize> {
        if name.iter().any(|w| NOT_IT.contains(&w.as_str())) {
            return None;
        }
        let is = name.iter().any(|w| self.words().contains(&w.as_str()));
        (is && Side::of(name) == side).then_some(name.len())
    }
}

/// A bone name's words in lower case: `mixamorig:LeftHand` is left, hand and
/// `DEF-hand.L.001` is def, hand, l. A trailing side letter counts as a word
/// of its own (`HandL`).
fn words(name: &str) -> Vec<String> {
    let name = name.rsplit(':').next().unwrap_or(name);
    let mut out: Vec<String> = Vec::new();
    let mut last = ' ';
    for c in name.chars() {
        let starts = !last.is_alphabetic() || (c.is_uppercase() && !last.is_uppercase());
        if c.is_alphabetic() {
            if starts {
                out.push(String::new());
            }
            if let Some(word) = out.last_mut() {
                word.extend(c.to_lowercase());
            }
        }
        last = c;
    }
    // `lefthand`, with nothing to split it at.
    let mut split = Vec::new();
    for word in out {
        match ["left", "right"]
            .iter()
            .find_map(|side| word.strip_prefix(side))
        {
            Some(rest) if !rest.is_empty() => {
                split.push(word[..word.len() - rest.len()].to_string());
                split.push(rest.to_string());
            }
            _ => split.push(word),
        }
    }
    split
}

struct Glb<'a> {
    json: Value,
    /// `None` for a `.gltf`, whose buffers are other files.
    bin: Option<&'a [u8]>,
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
        Ok(Glb {
            json,
            bin: Some(bin),
        })
    }

    /// A float accessor's values, `width` to an element.
    fn floats(&self, accessor: u64, width: usize) -> Result<Vec<f32>, String> {
        let bin = self
            .bin
            .ok_or("the model keeps its keys in another file: export it as .glb")?;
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
        let end = count.checked_sub(1).and_then(|last| {
            last.checked_mul(stride)?
                .checked_add(start as usize + width * 4)
        });
        if count > 0 && end.is_none_or(|end| end > bin.len()) {
            return Err(broken());
        }
        let mut out = Vec::with_capacity(count * width);
        for e in 0..count {
            for c in 0..width {
                let at = start as usize + e * stride + c * 4;
                let raw = bin.get(at..at + 4).ok_or_else(broken)?;
                out.push(f32::from_le_bytes(raw.try_into().map_err(|_| broken())?));
            }
        }
        Ok(out)
    }
}

#[derive(Debug, Clone, Copy)]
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

#[derive(Debug, Clone, Copy, PartialEq)]
enum Path {
    Translation,
    Rotation,
    Scale,
}

#[derive(Debug, Clone)]
struct Channel {
    node: usize,
    path: Path,
    step: bool,
    times: Vec<f32>,
    values: Vec<f32>,
}

impl Channel {
    fn all(file: &Glb, animation: &Value, bones: usize) -> Result<Vec<Channel>, String> {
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
            if node as usize >= bones {
                continue;
            }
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
        let (i, t) = match self.times[..n].partition_point(|&k| k <= time) {
            0 => (0, 0.0),
            j if j == n => (n - 1, 0.0),
            j => {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn skeleton(bytes: &[u8]) -> Skeleton {
        Skeleton::read(bytes).unwrap()
    }

    /// A skeleton of bare names, each under the one before it.
    fn named(names: &[&str]) -> Skeleton {
        let nodes: Vec<Value> = names
            .iter()
            .enumerate()
            .map(|(i, name)| match i + 1 < names.len() {
                true => serde_json::json!({"name": name, "children": [i + 1]}),
                false => serde_json::json!({"name": name}),
            })
            .collect();
        skeleton(serde_json::json!({"nodes": nodes}).to_string().as_bytes())
    }

    #[test]
    fn it_names_the_parts_of_common_rigs() {
        let cases: [(&[&str], [&str; 5]); 5] = [
            (
                &[
                    "mixamorig:Hips",
                    "mixamorig:Head",
                    "mixamorig:HeadTop_End",
                    "mixamorig:LeftEye",
                    "mixamorig:LeftHand",
                    "mixamorig:LeftHandIndex1",
                    "mixamorig:RightFoot",
                    "mixamorig:LeftFoot",
                ],
                [
                    "mixamorig:Hips",
                    "mixamorig:Head",
                    "mixamorig:LeftEye",
                    "mixamorig:LeftHand",
                    "mixamorig:LeftFoot",
                ],
            ),
            (
                &[
                    "pelvis",
                    "head",
                    "eye_l",
                    "ik_hand_l",
                    "hand_l",
                    "foot_r",
                    "ball_l",
                    "foot_l",
                ],
                ["pelvis", "head", "eye_l", "hand_l", "foot_l"],
            ),
            (
                &[
                    "hips",
                    "head",
                    "lid.T.L",
                    "eye.L",
                    "DEF-hand.L",
                    "hand_ik.L",
                    "foot.L",
                    "foot.R",
                ],
                ["hips", "head", "eye.L", "DEF-hand.L", "foot.L"],
            ),
            (
                &[
                    "J_Bip_C_Hips",
                    "J_Bip_C_Head",
                    "J_Adj_L_FaceEye",
                    "J_Bip_L_Hand",
                    "J_Bip_L_Foot",
                    "J_Bip_R_Foot",
                ],
                [
                    "J_Bip_C_Hips",
                    "J_Bip_C_Head",
                    "J_Adj_L_FaceEye",
                    "J_Bip_L_Hand",
                    "J_Bip_L_Foot",
                ],
            ),
            (
                &["Hip", "Head", "EyeL", "HandL", "FootL", "FootR"],
                ["Hip", "Head", "EyeL", "HandL", "FootL"],
            ),
        ];
        for (names, wanted) in cases {
            let mut ik = ModelIk::default();
            named(names).name_parts(&mut ik);
            let got = [&ik.hips, &ik.head, &ik.left_eye, &ik.left_hand, &ik.feet[0]];
            assert_eq!(got.map(String::as_str), wanted);
        }
        // A name already there stays, and a model with no such bone adds none.
        let mut ik = ModelIk {
            head: "Skull".into(),
            ..Default::default()
        };
        assert_eq!(named(&["Root", "Head"]).name_parts(&mut ik), 0);
        assert_eq!((ik.head.as_str(), ik.feet.len()), ("Skull", 0));
    }

    #[test]
    fn it_finds_the_sample_humans_parts_and_says_what_is_missing() {
        let model = skeleton(crate::human::GLB);
        let mut ik = ModelIk::default();
        assert_eq!(model.name_parts(&mut ik), 6);
        assert_eq!(ik.feet, crate::human::FEET);
        assert_eq!(ik.left_hand, "LeftHand");
        assert!(ik.left_eye.is_empty());
        assert_eq!(model.check(&ik), Vec::<String>::new());
        let file = concat!(env!("CARGO_MANIFEST_DIR"), "/../res/models/human.glb");
        let bones = Skeleton::bones_in(file.as_ref()).unwrap();
        assert_eq!(
            (bones.bones.len(), bones.clips.len()),
            (model.bones.len(), 0)
        );
        ik.right_eye = "RightEye".into();
        ik.left_hand = "Hips".into();
        let wrong = model.check(&ik);
        assert_eq!(wrong.len(), 2, "{wrong:?}");
        assert!(wrong[0].contains("RightEye") && wrong[0].contains("right eye"));
        assert!(wrong[1].contains("left hand") && wrong[1].contains(": pick"));
    }

    #[test]
    fn a_bone_is_where_its_blended_clips_put_it() {
        let model = skeleton(crate::human::GLB);
        let hand = model.find("righthand").unwrap();
        let at = |mix: &[(&str, f32, f32)]| {
            let playing = |_| {
                let clips = mix.iter();
                clips
                    .map(|(c, t, w)| (model.find_clip(c).unwrap(), *t, *w))
                    .collect()
            };
            model.world(hand, playing).w_axis.truncate()
        };
        let trace = crate::foot_plant::trace_bone(crate::human::GLB, "Walk", "RightHand", 4);
        let seconds = model.find_clip("walk").unwrap().seconds;
        let walk = at(&[("Walk", seconds / 4.0, 1.0)]);
        assert!(walk.abs_diff_eq(trace.unwrap().samples[1], 1e-4));
        // Weights only count against each other, and none is the rest pose.
        let run = at(&[("Run", 0.1, 1.0)]);
        let same = at(&[("Walk", seconds / 4.0, 0.0), ("Run", 0.1, 0.4)]);
        assert!(run.abs_diff_eq(same, 1e-5));
        let mixed = at(&[("Walk", seconds / 4.0, 0.5), ("Run", 0.1, 0.5)]);
        assert!(mixed.distance(walk) < run.distance(walk));
        assert!(at(&[]).abs_diff_eq(model.rest(hand).w_axis.truncate(), 1e-6));
    }

    #[test]
    fn layers_can_name_body_parts() {
        let model = skeleton(crate::human::GLB);
        let spec: AnimationSpec = serde_json::from_str(
            r#"{"layers":[{"name":"top","bones":["Spine"]},{"name":"wave","bones":["left arm"]}],
                "ik":{"left_hand":"LeftHand"}}"#,
        )
        .unwrap();
        let layer = |bone: &str| model.layer_of(&spec, model.find(bone).unwrap());
        assert_eq!(layer("LeftArm"), Some(1));
        assert_eq!(layer("LeftHandIndex2"), Some(1));
        assert_eq!(layer("LeftShoulder"), Some(0));
        assert_eq!(layer("RightHand"), Some(0));
        assert_eq!(layer("LeftFoot"), None);
    }

    #[test]
    fn an_arm_hangs_where_the_clip_and_its_layer_have_it() {
        let model = skeleton(crate::human::GLB);
        let spec: AnimationSpec = serde_json::from_str(
            r#"{"layers":[{"name":"Wave","bones":["right arm"]}],
                "ik":{"left_hand":"LeftHand","right_hand":"RightHand"}}"#,
        )
        .unwrap();
        let idle = [("Idle".to_string(), 1.0, 0.0)];
        let arm =
            |hand, layers: &[LayerClip]| model.arm(&spec, hand, [1.0; 3], &idle, layers).unwrap();
        let (left, right) = (arm(Hand::Left, &[]), arm(Hand::Right, &[]));
        // An actor's own right is +X, and idle hands hang below the shoulders.
        assert!(left.shoulder.x < -0.05 && right.shoulder.x > 0.05);
        assert!(right.palm.position.y < right.elbow.y && right.elbow.y < right.shoulder.y);
        // The fist's front is roughly ahead there.
        let front = right.palm.rotation * Vec3::NEG_Z;
        assert!(front.z < -0.4, "{front}");
        let punch = LayerClip {
            layer: "wave",
            clip: "Punch",
            time: 0.3,
            weight: 1.0,
        };
        assert_eq!(arm(Hand::Left, &[punch]), left);
        assert!(
            arm(Hand::Right, &[punch])
                .palm
                .position
                .distance(right.palm.position)
                > 0.1
        );
        let small = model.arm(&spec, Hand::Left, [0.5; 3], &idle, &[]).unwrap();
        assert!((small.palm.position * 2.0).abs_diff_eq(left.palm.position, 1e-4));
    }

    #[test]
    fn a_rest_pose_that_faces_aside_is_known_by_its_sides() {
        // The sample human stands facing +X in its file and moves facing +Z.
        let human = skeleton(crate::human::GLB);
        let front = human.stands_ahead().inverse() * Vec3::Z;
        assert!(front.dot(Vec3::X) > 0.99, "{front}");
        let figure = skeleton(&crate::figure::glb());
        assert!(figure.stands_ahead().abs_diff_eq(Quat::IDENTITY, 1e-4));
        assert_eq!(faces([("Head", Vec3::Y)].into_iter()), None);
        // Both stand on soles about 5 cm under the ankle.
        for (model, foot) in [(&human, "LeftFoot"), (&figure, "FootL")] {
            let sole = model.sole(model.find(foot).unwrap());
            assert!((0.04..0.08).contains(&sole), "{foot}: {sole}");
        }
    }

    #[test]
    fn a_broken_file_is_refused_not_followed() {
        assert!(Skeleton::read(b"nonsense").is_err());
        let looped = r#"{"nodes":[{"children":[1]},{"children":[0]}]}"#;
        assert!(Skeleton::read(looped.as_bytes()).is_err());
        // Keys that point past the file's end leave the clip still, and say so.
        let glb = br#"{"nodes":[{"name":"A"}],"animations":[{"channels":[{"sampler":0,"target":{"node":0,"path":"translation"}}],"samplers":[{"input":0,"output":0}]}]}"#;
        let model = skeleton(glb);
        assert_eq!(model.clips[0].name, "Animation0");
        assert!(model.clips[0].broken.is_some());
    }
}
