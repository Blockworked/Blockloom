//! What rules measure: where things stand, how far painted ground and water
//! are, and how much shelter the land gives.

use super::{EcologyRule, MAX_REACH, RuleSide};
use crate::project::Actor;
use crate::scene::Visual;
use crate::terrain::scatter::{Avoid, Instance};
use crate::terrain::{Heightfield, ScatterLayer, Shape};
use glam::{Affine3A, EulerRot, Quat, Vec2, Vec3, Vec3A, Vec3Swizzles};
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// A round-ended stretch of ground something stands on, local X, Z.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Part {
    pub a: [f32; 2],
    pub b: [f32; 2],
    pub radius: f32,
}

impl Part {
    fn bounds(&self) -> ([f32; 2], [f32; 2]) {
        let lo = [0, 1].map(|k| self.a[k].min(self.b[k]) - self.radius);
        let hi = [0, 1].map(|k| self.a[k].max(self.b[k]) + self.radius);
        (lo, hi)
    }

    /// Metres from `p` to its edge, negative inside.
    pub fn distance(&self, p: Vec2) -> f32 {
        let (a, b) = (Vec2::from(self.a), Vec2::from(self.b));
        let along = b - a;
        let long = along.length_squared();
        let t = if long > 1e-9 {
            ((p - a).dot(along) / long).clamp(0.0, 1.0)
        } else {
            0.0
        };
        p.distance(a + along * t) - self.radius
    }

    /// Metres downwind of its edge, for a spot in its wake. The wake narrows
    /// to half over `reach`, and a spot beside it counts as farther off.
    pub fn behind(&self, p: Vec2, wind: Vec2, reach: f32) -> Option<f32> {
        let (a, b) = (Vec2::from(self.a), Vec2::from(self.b));
        let (middle, half) = ((a + b) * 0.5, (b - a) * 0.5);
        let from = p - middle;
        let side = wind.perp();
        let along = from.dot(wind);
        if along <= 0.0 || self.distance(p) < 0.0 {
            return None;
        }
        let deep = half.dot(wind).abs() + self.radius;
        let wide = half.dot(side).abs() + self.radius;
        let past = (along - deep).max(0.0);
        let wake = wide * (1.0 - 0.5 * (past / reach.max(0.1)).min(1.0));
        Some(past + (from.dot(side).abs() - wake).max(0.0) * 3.0)
    }
}

/// An actor or a corridor rules may measure to, in the terrain's frame.
#[derive(Debug, Clone, PartialEq)]
pub struct Thing {
    pub actor: String,
    pub name: String,
    pub corridor: bool,
    pub parts: Vec<Part>,
}

/// A water actor and how high it lies above the terrain's actor.
#[derive(Debug, Clone, PartialEq)]
pub struct Water {
    pub name: String,
    pub level: f32,
}

/// Everything round a terrain its rules can ask about, read from the
/// document, so the editor, a server and every player place alike.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Around {
    pub things: Vec<Thing>,
    pub waters: Vec<Water>,
    /// Which way the prevailing wind blows, local X, Z.
    pub wind: [f32; 2],
}

impl Around {
    /// `terrain` is the terrain actor's id. Without a folder, models and
    /// corridors have no size.
    pub fn of(actors: &[Actor], terrain: &str, dir: Option<&Path>) -> Around {
        let Some(own) = actors.iter().find(|a| a.id == terrain) else {
            return Around::default();
        };
        let Some(spec) = own.components.terrain() else {
            return Around::default();
        };
        let places = Places::new(actors);
        let inverse = places.of(own).inverse();
        let toward = spec.ecology.wind.to_radians();
        let wind = Vec3::new(toward.sin(), 0.0, -toward.cos());
        let wind = inverse.transform_vector3(wind).xz().normalize_or_zero();
        let mut around = Around {
            wind: if wind == Vec2::ZERO { Vec2::X } else { wind }.to_array(),
            ..Around::default()
        };
        // Files are only read for what a rule names or a layer keeps clear of.
        let asked: Vec<&EcologyRule> = spec
            .scatter
            .iter()
            .flat_map(|l| &l.rules)
            .chain(spec.grass.iter().flat_map(|l| &l.rules))
            .filter(|rule| rule.enabled)
            .collect();
        let clear = spec.scatter.iter().any(|l| l.avoid_actors);
        for actor in actors.iter().filter(|a| a.id != terrain) {
            let place = inverse * places.of(actor);
            if actor.components.water().is_some() {
                around.waters.push(Water {
                    name: actor.name.clone(),
                    level: place.translation.y,
                });
                continue;
            }
            if let Some(corridor) = actor.components.corridor()
                && asked.iter().any(|rule| {
                    rule.source == super::RuleSource::Corridor && matches(&rule.of, &actor.name)
                })
                && let Some(parts) = swept(dir, corridor, &place)
            {
                around.things.push(Thing {
                    actor: actor.id.clone(),
                    name: actor.name.clone(),
                    corridor: true,
                    parts,
                });
            }
            let named = asked.iter().any(|rule| {
                rule.source == super::RuleSource::Actor && matches(&rule.of, &actor.name)
            });
            if let Some(visual) = actor.visual()
                && (named || clear)
            {
                around.things.push(Thing {
                    actor: actor.id.clone(),
                    name: actor.name.clone(),
                    corridor: false,
                    parts: vec![footprint(dir, visual, &place)],
                });
            }
        }
        around
    }

    /// A number that moves with anything in it.
    pub fn key(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.wind.map(f32::to_bits).hash(&mut hasher);
        for water in &self.waters {
            (&water.name, water.level.to_bits()).hash(&mut hasher);
        }
        for thing in &self.things {
            (&thing.name, thing.corridor, thing.parts.len()).hash(&mut hasher);
            for part in &thing.parts {
                part.a.map(f32::to_bits).hash(&mut hasher);
                part.b.map(f32::to_bits).hash(&mut hasher);
                part.radius.to_bits().hash(&mut hasher);
            }
        }
        hasher.finish()
    }

    /// The footprints layers keep clear of, as discs.
    pub fn avoid(&self) -> Vec<Avoid> {
        let mut out = Vec::new();
        for part in self
            .things
            .iter()
            .filter(|t| !t.corridor)
            .flat_map(|t| &t.parts)
        {
            let (a, b) = (Vec2::from(part.a), Vec2::from(part.b));
            let steps = (a.distance(b) / (part.radius * 0.5).max(0.25)).ceil();
            let steps = steps.clamp(0.0, 64.0) as u32;
            for k in 0..=steps {
                let t = if steps == 0 {
                    0.0
                } else {
                    k as f32 / steps as f32
                };
                out.push(Avoid {
                    center: a.lerp(b, t).to_array(),
                    radius: part.radius,
                });
            }
        }
        out
    }

    /// How high the water a rule names lies. Nothing named is the first
    /// there is, and no water at all is the terrain's foot.
    pub fn level(&self, name: &str) -> Result<f32, String> {
        if name.is_empty() {
            return Ok(self.waters.first().map_or(0.0, |w| w.level));
        }
        self.waters
            .iter()
            .find(|w| matches(name, &w.name))
            .map(|w| w.level)
            .ok_or_else(|| {
                format!("No water actor is called {name}: pick one that is, or leave it empty")
            })
    }
}

/// Whether an actor's name is the one asked for. `Boulder*` is any name that
/// starts with Boulder.
pub fn matches(asked: &str, name: &str) -> bool {
    match asked.strip_suffix('*') {
        Some(start) => name.starts_with(start),
        None => asked == name,
    }
}

/// Where authored actors stand, children by their parents.
struct Places<'a> {
    actors: HashMap<&'a str, &'a Actor>,
}

impl<'a> Places<'a> {
    fn new(actors: &'a [Actor]) -> Self {
        Self {
            actors: actors.iter().map(|a| (a.id.as_str(), a)).collect(),
        }
    }

    fn of(&self, actor: &Actor) -> Affine3A {
        self.stood(actor, 0)
    }

    /// An offset is read against the parent as the running world does it: it
    /// moves the child and leaves its own turn and size.
    fn stood(&self, actor: &Actor, depth: u32) -> Affine3A {
        let at = actor.placement();
        let [x, y, z] = at.rotation.map(f32::to_radians);
        let mut place = Affine3A::from_scale_rotation_translation(
            Vec3::from(at.scale3()),
            Quat::from_euler(EulerRot::XYZ, x, y, z),
            Vec3::from(at.position),
        );
        if let Some(offset) = actor.parent_offset()
            && let Some(parent) = actor.parent().and_then(|id| self.actors.get(id))
            && depth < 64
        {
            let parent = self.stood(parent, depth + 1);
            place.translation = parent.transform_point3a(Vec3A::from(offset));
        }
        place
    }
}

/// The ground a look covers, seen from above.
fn footprint(dir: Option<&Path>, visual: &Visual, place: &Affine3A) -> Part {
    let (centre, half) = match visual {
        Visual::Cuboid { size, .. } => (Vec3::ZERO, Vec3::from(*size) * 0.5),
        Visual::Sphere { radius, .. } => (Vec3::ZERO, Vec3::splat(*radius)),
        Visual::Capsule { radius, height, .. } => (
            Vec3::ZERO,
            Vec3::new(*radius, height * 0.5 + radius, *radius),
        ),
        Visual::Plane { size, .. } => (Vec3::ZERO, Vec3::new(size[0], 0.2, size[1]) * 0.5),
        Visual::Model { path, scale, .. } => {
            let scale = Vec3::from(*scale);
            match dir.and_then(|dir| model_bounds(&crate::assets::resolve(dir, path)?)) {
                // A model is drawn turned half round: it faces +Z, an actor -Z.
                Some((lo, hi)) => (
                    (lo + hi) * 0.5 * Vec3::new(-1.0, 1.0, -1.0) * scale,
                    (hi - lo) * 0.5 * scale.abs(),
                ),
                None => (Vec3::ZERO, scale.abs() * 0.5),
            }
        }
        _ => (Vec3::ZERO, Vec3::ZERO),
    };
    let middle = place.transform_point3(centre).xz();
    // The longest way across, and how wide it is square to that.
    let axes = [
        place.transform_vector3(Vec3::X * half.x).xz(),
        place.transform_vector3(Vec3::Y * half.y).xz(),
        place.transform_vector3(Vec3::Z * half.z).xz(),
    ];
    let long = axes
        .into_iter()
        .max_by(|a, b| a.length_squared().total_cmp(&b.length_squared()))
        .unwrap_or_default();
    let ahead = long.normalize_or(Vec2::X);
    let spread = |way: Vec2| {
        axes.iter()
            .map(|axis| axis.dot(way).powi(2))
            .sum::<f32>()
            .sqrt()
    };
    let (deep, wide) = (spread(ahead), spread(ahead.perp()));
    let reach = ahead * (deep - wide).max(0.0);
    Part {
        a: (middle - reach).to_array(),
        b: (middle + reach).to_array(),
        radius: wide,
    }
}

/// A corridor as the strip of ground under its profile.
fn swept(
    dir: Option<&Path>,
    corridor: &crate::corridor::Corridor,
    place: &Affine3A,
) -> Option<Vec<Part>> {
    use crate::corridor::kernel::Ends;
    use crate::corridor::shelf;
    let dir = dir?;
    let track = shelf::track(dir, corridor, shelf::From::Shipped)
        .or_else(|_| shelf::track(dir, corridor, shelf::From::Cook))
        .map_err(|e| tracing::warn!("terrain ecology: {e}"))
        .ok()?;
    let (lo, hi) = track.section();
    let half = (hi[0] - lo[0]) * 0.5;
    let middle = (hi[0] + lo[0]) * 0.5;
    let size = place.x_axis.length();
    let at = |along: f64| {
        let pose = track.at(along, Ends::Clamp)?;
        let p = pose.beside(middle * pose.width, 0.0);
        let p = place.transform_point3(Vec3::new(p.x as f32, p.y as f32, p.z as f32));
        Some((p.xz(), (half * pose.width) as f32 * size))
    };
    let steps = (track.length() / 1.5).ceil().clamp(1.0, 20_000.0) as u32;
    let mut parts = Vec::with_capacity(steps as usize);
    let mut last = at(0.0)?;
    for k in 1..=steps {
        let next = at(track.length() * f64::from(k) / f64::from(steps))?;
        parts.push(Part {
            a: last.0.to_array(),
            b: next.0.to_array(),
            radius: last.1.max(next.1),
        });
        last = next;
    }
    Some(parts)
}

/// The box a glTF model's first scene fills, from the sizes its file states.
fn model_bounds(path: &Path) -> Option<(Vec3, Vec3)> {
    type Held = HashMap<std::path::PathBuf, (usize, Option<(Vec3, Vec3)>)>;
    static HELD: std::sync::Mutex<Option<Held>> = std::sync::Mutex::new(None);
    let bytes = crate::vfs::read(path).ok()?;
    let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
    let held = held.get_or_insert_default();
    if let Some((size, bounds)) = held.get(path)
        && *size == bytes.len()
    {
        return *bounds;
    }
    let bounds = gltf_bounds(&bytes);
    held.insert(path.to_path_buf(), (bytes.len(), bounds));
    bounds
}

fn gltf_bounds(bytes: &[u8]) -> Option<(Vec3, Vec3)> {
    use serde_json::Value;
    let text = if bytes.starts_with(b"glTF") {
        let long = u32::from_le_bytes(bytes.get(12..16)?.try_into().ok()?) as usize;
        bytes.get(20..20usize.checked_add(long)?)?
    } else {
        bytes
    };
    let json: Value = serde_json::from_slice(text).ok()?;
    let list = |value: &Value, key: &str| -> Vec<Value> {
        value[key].as_array().cloned().unwrap_or_default()
    };
    let nodes = list(&json, "nodes");
    let index = |v: &Value| v.as_u64().map(|v| v as usize);
    let scene = &json["scenes"][index(&json["scene"]).unwrap_or(0)];
    let mut stack: Vec<(usize, Affine3A, u32)> = list(scene, "nodes")
        .iter()
        .filter_map(index)
        .map(|n| (n, Affine3A::IDENTITY, 0))
        .collect();
    let (mut lo, mut hi) = (Vec3::MAX, Vec3::MIN);
    while let Some((n, parent, depth)) = stack.pop() {
        let node = nodes.get(n)?;
        if depth > 64 {
            return None;
        }
        let read = |key: &str, other: &[f32]| -> Vec<f32> {
            node[key].as_array().map_or(other.to_vec(), |list| {
                list.iter()
                    .map(|v| v.as_f64().unwrap_or(0.0) as f32)
                    .collect()
            })
        };
        let own = match node["matrix"].as_array() {
            Some(_) => {
                let m: [f32; 16] = read("matrix", &[]).try_into().ok()?;
                Affine3A::from_mat4(glam::Mat4::from_cols_array(&m))
            }
            None => Affine3A::from_scale_rotation_translation(
                Vec3::from_slice(read("scale", &[1.0; 3]).get(..3)?),
                Quat::from_slice(read("rotation", &[0.0, 0.0, 0.0, 1.0]).get(..4)?),
                Vec3::from_slice(read("translation", &[0.0; 3]).get(..3)?),
            ),
        };
        let place = parent * own;
        if let Some(mesh) = index(&node["mesh"]) {
            for primitive in list(&json["meshes"][mesh], "primitives") {
                let accessor = &json["accessors"][index(&primitive["attributes"]["POSITION"])?];
                let corner = |key: &str| -> Option<Vec3> {
                    let v = accessor[key].as_array()?;
                    let read = |k: usize| Some(v.get(k)?.as_f64()? as f32);
                    Some(Vec3::new(read(0)?, read(1)?, read(2)?))
                };
                let ends = [corner("min")?, corner("max")?];
                for k in 0..8usize {
                    let p = Vec3::new(ends[k & 1].x, ends[(k >> 1) & 1].y, ends[(k >> 2) & 1].z);
                    let p = place.transform_point3(p);
                    (lo, hi) = (lo.min(p), hi.max(p));
                }
            }
        }
        for child in list(node, "children").iter().filter_map(index) {
            stack.push((child, place, depth + 1));
        }
    }
    (lo.x <= hi.x).then_some((lo, hi))
}

/// What a scatter instance stands on.
pub fn instance_part(layer: &ScatterLayer, instance: &Instance) -> Part {
    let [x, _, z] = instance.position;
    let radius = layer.radius * instance.scale;
    let half = (layer.length * instance.scale * 0.5 - radius).max(0.0);
    let way = Quat::from_array(instance.rotation) * Vec3::X * half;
    Part {
        a: [x - way.x, z - way.z],
        b: [x + way.x, z + way.z],
        radius,
    }
}

/// Parts filed by where they are, for finding the nearest one fast.
#[derive(Debug, Clone, Default)]
pub struct Near {
    parts: Vec<Part>,
    /// Which thing each part is of.
    pub of: Vec<u32>,
    min: [f32; 2],
    count: [i32; 2],
    buckets: Vec<Vec<u32>>,
}

const BUCKET: f32 = 4.0;

impl Near {
    pub fn new(shape: &Shape, parts: impl IntoIterator<Item = (u32, Part)>) -> Self {
        // A margin all round, so a thing just off the edge still counts.
        let min = shape.size.map(|s| -s * 0.5 - MAX_REACH);
        let count = shape
            .size
            .map(|s| (((s + MAX_REACH * 2.0) / BUCKET).ceil() as i32).clamp(1, 4096));
        let mut near = Near {
            min,
            count,
            buckets: vec![Vec::new(); (count[0] * count[1]) as usize],
            ..Near::default()
        };
        for (of, part) in parts {
            let (lo, hi) = part.bounds();
            let (lo, hi) = (near.bucket(lo), near.bucket(hi));
            let index = near.parts.len() as u32;
            near.parts.push(part);
            near.of.push(of);
            for z in lo[1]..=hi[1] {
                for x in lo[0]..=hi[0] {
                    near.buckets[(z * count[0] + x) as usize].push(index);
                }
            }
        }
        near
    }

    pub fn part(&self, index: u32) -> Option<&Part> {
        self.parts.get(index as usize)
    }

    fn size(&self, k: usize) -> f32 {
        // Huge terrains take bigger buckets rather than more of them.
        (-self.min[k] * 2.0 / self.count[k] as f32).max(BUCKET)
    }

    fn bucket(&self, p: [f32; 2]) -> [i32; 2] {
        [0, 1].map(|k| {
            (((p[k] - self.min[k]) / self.size(k)).floor() as i32).clamp(0, self.count[k] - 1)
        })
    }

    /// The nearest part within `reach`, and metres to its edge.
    pub fn nearest(&self, p: Vec2, reach: f32) -> Option<(u32, f32)> {
        let middle = self.bucket(p.to_array());
        let size = self.size(0).min(self.size(1));
        let rings = (reach / size).ceil() as i32 + 1;
        let mut best: Option<(u32, f32)> = None;
        for ring in 0..=rings {
            // Everything in this ring is at least this far off.
            if best.is_some_and(|(_, d)| d <= (ring - 1) as f32 * size) {
                break;
            }
            self.ring(middle, ring, |index| {
                let d = self.parts[index as usize].distance(p);
                if d <= reach && best.is_none_or(|(i, b)| (d, index) < (b, i)) {
                    best = Some((index, d));
                }
            });
        }
        best
    }

    fn ring(&self, middle: [i32; 2], ring: i32, mut visit: impl FnMut(u32)) {
        for z in middle[1] - ring..=middle[1] + ring {
            if z < 0 || z >= self.count[1] {
                continue;
            }
            let edge = (z - middle[1]).abs() == ring;
            let step = if edge { 1 } else { (ring * 2).max(1) };
            let mut x = middle[0] - ring;
            while x <= middle[0] + ring {
                if x >= 0 && x < self.count[0] {
                    for &index in &self.buckets[(z * self.count[0] + x) as usize] {
                        visit(index);
                    }
                }
                x += step;
            }
        }
    }

    /// Parts whose box comes within `reach` of a rectangle, in order.
    pub fn touching(&self, lo: [f32; 2], hi: [f32; 2], reach: f32) -> Vec<u32> {
        let (lo, hi) = (lo.map(|v| v - reach), hi.map(|v| v + reach));
        let (from, to) = (self.bucket(lo), self.bucket(hi));
        let mut seen = HashSet::new();
        for z in from[1]..=to[1] {
            for x in from[0]..=to[0] {
                for &index in &self.buckets[(z * self.count[0] + x) as usize] {
                    let (a, b) = self.parts[index as usize].bounds();
                    if a[0] <= hi[0] && b[0] >= lo[0] && a[1] <= hi[1] && b[1] >= lo[1] {
                        seen.insert(index);
                    }
                }
            }
        }
        let mut out: Vec<u32> = seen.into_iter().collect();
        out.sort_unstable();
        out
    }

    /// What a rule reads at a spot: metres, and to which part.
    pub fn read(&self, rule: &EcologyRule, wind: Vec2, p: Vec2) -> Option<(u32, f32)> {
        let reach = rule.reach();
        let wind = match rule.side {
            RuleSide::Around => return self.nearest(p, reach),
            RuleSide::Lee => wind,
            RuleSide::Windward => -wind,
        };
        let mut best: Option<(u32, f32)> = None;
        // A part that hides the spot may be as much wider as it is long.
        for index in self.touching(p.to_array(), p.to_array(), reach) {
            if let Some(d) = self.parts[index as usize].behind(p, wind, reach)
                && d <= reach
                && best.is_none_or(|(i, b)| (d, index) < (b, i))
            {
                best = Some((index, d));
            }
        }
        best
    }
}

/// Metres from every sample to the nearest one `is` marks, up to
/// [`MAX_REACH`]. Exact between samples (Felzenszwalb and Huttenlocher).
pub fn distances(shape: &Shape, is: impl Fn(usize) -> bool) -> Vec<f32> {
    let side = shape.side as usize;
    let spacing = shape.spacing();
    let far = f32::MAX;
    let mut out: Vec<f32> = (0..side * side)
        .map(|k| if is(k) { 0.0 } else { far })
        .collect();
    let mut line = vec![0.0f32; side];
    let mut done = vec![0.0f32; side];
    for j in 0..side {
        line.copy_from_slice(&out[j * side..(j + 1) * side]);
        sweep(&line, spacing[0], &mut done);
        out[j * side..(j + 1) * side].copy_from_slice(&done);
    }
    for i in 0..side {
        for j in 0..side {
            line[j] = out[j * side + i];
        }
        sweep(&line, spacing[1], &mut done);
        for j in 0..side {
            out[j * side + i] = done[j];
        }
    }
    for v in &mut out {
        *v = if *v == far {
            MAX_REACH
        } else {
            v.sqrt().min(MAX_REACH)
        };
    }
    out
}

/// The lower envelope of a parabola on every finite sample of `f`.
fn sweep(f: &[f32], step: f32, out: &mut [f32]) {
    let n = f.len();
    let mut at = Vec::with_capacity(n);
    let mut ends: Vec<f32> = Vec::with_capacity(n + 1);
    let x = |k: usize| k as f32 * step;
    for k in 0..n {
        if f[k] == f32::MAX {
            continue;
        }
        let mut start = f32::NEG_INFINITY;
        while let Some(&last) = at.last() {
            let last: usize = last;
            let cross =
                ((f[k] + x(k) * x(k)) - (f[last] + x(last) * x(last))) / (2.0 * (x(k) - x(last)));
            if cross > ends[at.len() - 1] {
                start = cross;
                break;
            }
            at.pop();
            ends.pop();
        }
        at.push(k);
        ends.push(start);
    }
    if at.is_empty() {
        out.fill(f32::MAX);
        return;
    }
    let mut piece = 0;
    for (k, slot) in out.iter_mut().enumerate() {
        while piece + 1 < at.len() && ends[piece + 1] < x(k) {
            piece += 1;
        }
        let d = x(k) - x(at[piece]);
        *slot = d * d + f[at[piece]];
    }
}

/// Metres inland from the waterline at every sample, negative out at sea.
pub fn shore(field: &Heightfield, shape: &Shape, level: f32) -> Vec<f32> {
    let wet = |k: usize| field.samples[k] * shape.height < level;
    let inland = distances(shape, wet);
    let out = distances(shape, |k| !wet(k));
    inland.iter().zip(&out).map(|(a, b)| a - b).collect()
}

/// How much the land upwind shelters every sample, 0 to 1: how far it rises
/// over the spot within [`MAX_REACH`], seen along three headings.
pub fn shelter(field: &Heightfield, shape: &Shape, wind: [f32; 2]) -> Vec<f32> {
    const STEPS: [f32; 8] = [3.0, 6.0, 10.0, 16.0, 24.0, 34.0, 46.0, 62.0];
    /// Rise over run that hides a spot entirely.
    const FULL: f32 = 0.32;
    let spacing = shape.spacing();
    let upwind = -Vec2::from(wind);
    let ways = [-25f32, 0.0, 25.0].map(|d| Vec2::from_angle(d.to_radians()).rotate(upwind));
    let last = (shape.side - 1) as f32;
    let mut out = Vec::with_capacity(field.samples.len());
    for j in 0..shape.side {
        for i in 0..shape.side {
            // As tall as a shrub: what the ground does at its foot is no wind break.
            let own = field.at(i, j) * shape.height + 1.0;
            let mut sum = 0.0;
            for way in ways {
                let mut steep = 0.0f32;
                for far in STEPS {
                    let x = i as f32 + way.x * far / spacing[0];
                    let z = j as f32 + way.y * far / spacing[1];
                    if x < 0.0 || z < 0.0 || x > last || z > last {
                        break;
                    }
                    steep = steep.max((field.bilinear(x, z) * shape.height - own) / far);
                }
                let t = (steep / FULL).clamp(0.0, 1.0);
                sum += t * t * (3.0 - 2.0 * t);
            }
            out.push(sum / 3.0);
        }
    }
    out
}

/// A field read between its samples.
pub fn sample(values: &[f32], shape: &Shape, x: f32, z: f32) -> f32 {
    let last = (shape.side - 1) as f32;
    let [i, j] = shape.sample(x, z).map(|v| v.clamp(0.0, last));
    let (i0, j0) = (i.floor() as usize, j.floor() as usize);
    let side = shape.side as usize;
    let (i1, j1) = ((i0 + 1).min(side - 1), (j0 + 1).min(side - 1));
    let (fi, fj) = (i - i0 as f32, j - j0 as f32);
    let at = |i: usize, j: usize| values[j * side + i];
    let top = at(i0, j0) + (at(i1, j0) - at(i0, j0)) * fi;
    let bottom = at(i0, j1) + (at(i1, j1) - at(i0, j1)) * fi;
    top + (bottom - top) * fj
}
