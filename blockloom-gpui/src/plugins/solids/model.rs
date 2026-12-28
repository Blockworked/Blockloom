//! Edit the model of one definition, preserving the block set and unrelated fields.

use super::super::{
    block_names,
    solid_format::{Extrusion, Facing, Kind, MAX_SOLIDS, SolidSpec},
};
use blockloom_core::assets;
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path};

const MAX_BYTES: u64 = 4 * 1024 * 1024;
type Files = BTreeMap<String, String>;

fn read(
    root: &Path,
    path: &str,
    ext: &str,
    files: &mut Files,
    bytes: &mut u64,
) -> Result<Value, String> {
    let bad = || format!("Invalid block asset {path}: choose a {ext} file under assets");
    let file = assets::resolve(root, path)
        .filter(|_| {
            path.starts_with("assets/")
                && path.ends_with(ext)
                && assets::normalize(path).as_deref() == Some(path)
        })
        .ok_or_else(bad)?;
    let meta = file
        .symlink_metadata()
        .map_err(|e| format!("{path} ({e}): restore the missing file"))?;
    if !meta.is_file()
        || !file
            .canonicalize()
            .map_err(|_| bad())?
            .starts_with(root.canonicalize().map_err(|_| bad())?.join("assets"))
    {
        return Err(bad());
    }
    if meta.len() > MAX_BYTES || *bytes + meta.len() > 16 * 1024 * 1024 {
        return Err("Large block set: use files up to 4 MiB and at most 16 MiB together".into());
    }
    let text =
        std::fs::read_to_string(file).map_err(|e| format!("{path} ({e}): restore a UTF-8 file"))?;
    let value = serde_json::from_str(&text)
        .map_err(|e| format!("{path} ({e}): fix the JSON and reload"))?;
    *bytes += text.len() as u64;
    if files.insert(path.to_string(), text).is_some() {
        return Err(format!(
            "Repeated {path}: keep a single reference in the block set"
        ));
    }
    Ok(value)
}

/// The submitted request pins both the selecting resource and all original text.
#[derive(Debug, Clone)]
pub(in crate::plugins) struct Save {
    pub key: (usize, usize),
    pub resource: String,
    pub before: Value,
    index: usize,
    entry: Value,
    pub target: Option<(String, Files)>,
    pub after: Value,
}

impl Save {
    pub(in crate::plugins) fn current(&self, state: &Value) -> bool {
        state["running"] != true
            && state["paused"] != true
            && super::super::records::record(state, None, &self.resource)
                .map_or_else(|| self.before.is_null(), |r| r["payload"] == self.before)
    }

    pub(in crate::plugins) fn command(&self) -> (&'static str, Value) {
        if let Some((file, files)) = &self.target {
            (
                "write_text_asset",
                json!({"path":file,"text":self.after,"expected":files}),
            )
        } else {
            (
                "set_plugin_resource",
                json!({"resource":self.resource,"payload":self.after}),
            )
        }
    }
}

pub(super) struct Document {
    pub resource: String,
    pub payload: Value,
    set_path: String,
    set: Value,
    pub entries: Vec<Value>,
    extra: Vec<Value>,
    families: Vec<Option<Family>>,
    files: Files,
    original: Files,
}

struct Family {
    name: String,
    first: u16,
    last: u16,
    default: u16,
    typed: bool,
}

impl Family {
    fn parse(entry: &Value) -> Result<Self, String> {
        let (name, first) = block_names::identity(entry)?;
        let ty = block_names::properties(entry, &name, first)?;
        Ok(Self {
            name,
            first,
            last: first + ty.as_ref().map_or(0, |t| (t.states() - 1) as u16),
            default: ty.as_ref().map_or(first, |t| t.default),
            typed: ty.is_some(),
        })
    }
}

impl Document {
    pub fn load(
        root: &Path,
        resource: String,
        field: &str,
        payload: Value,
    ) -> Result<Self, String> {
        let set_path = payload[field].as_str().unwrap_or_default().to_owned();
        let mut files = Files::new();
        let mut bytes = 0;
        let mut entries = Vec::new();
        let mut inline = Vec::new();
        for (n, line) in payload["blocks"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            inline.push(
                serde_json::from_str(line.as_str().unwrap_or_default())
                    .map_err(|e| format!("Block {} ({e}): fix its JSON in Project data", n + 1))?,
            );
        }
        let set = if set_path.is_empty() {
            entries = std::mem::take(&mut inline);
            Value::Null
        } else {
            let set = read(root, &set_path, ".blockset", &mut files, &mut bytes)?;
            let blocks = set["blocks"]
                .as_array()
                .ok_or("Invalid block set: supply a blocks list")?;
            if blocks.len() > 4096 {
                return Err("Large block set: use at most 4096 blocks".into());
            }
            for entry in blocks {
                entries.push(if let Some(path) = entry.as_str() {
                    read(root, path, ".blockdef", &mut files, &mut bytes)?
                } else {
                    entry.clone()
                });
            }
            set
        };
        if entries.len() + inline.len() > 4096 {
            return Err("Large world: use at most 4096 blocks".into());
        }
        if entries
            .iter()
            .chain(&inline)
            .any(|d| !d.is_object() || !d["name"].is_string())
        {
            return Err("Invalid block set: give every block a name and definition".into());
        }
        Ok(Self {
            resource,
            payload,
            set_path,
            set,
            families: entries
                .iter()
                .chain(&inline)
                .map(|e| Family::parse(e).ok())
                .collect(),
            entries,
            extra: inline,
            original: files.clone(),
            files,
        })
    }

    pub fn name(&self) -> &str {
        if self.set_path.is_empty() {
            "World blocks"
        } else {
            &self.set_path
        }
    }

    pub(super) fn name_warnings(&self, draft: Option<&Draft>) -> Vec<String> {
        let mut builtins = block_names::BUILT_INS.map(Some);
        let new = draft
            .filter(|d| d.index == self.entries.len())
            .and_then(|d| Family::parse(&d.entry).ok());
        let names = self
            .families
            .iter()
            .flatten()
            .chain(new.as_ref())
            .map(|f| {
                for id in f.first..=f.last.min(builtins.len() as u16) {
                    builtins[id as usize - 1] = None;
                }
                (f.name.as_str(), f.default, f.typed)
            })
            .collect::<Vec<_>>();
        let remaining = builtins
            .into_iter()
            .enumerate()
            .filter_map(|(i, name)| name.map(|n| (n, i as u16 + 1, false)));
        block_names::warnings(names.into_iter().chain(remaining))
    }

    pub fn new_entry(&self) -> Value {
        let mut ranges: Vec<_> = self
            .families
            .iter()
            .flatten()
            .map(|f| (f.first, f.last))
            .collect();
        let end = ranges
            .iter()
            .map(|(_, last)| *last)
            .max()
            .unwrap_or(0)
            .max(7);
        let id = if end == u16::MAX - 1 {
            // A sparse palette can reach the last ID and still have room.
            ranges.sort_unstable();
            let mut next = 8;
            for (first, last) in ranges {
                if first > next {
                    break;
                }
                next = next.max(last + 1);
            }
            next
        } else {
            end + 1
        };
        let name = (1..)
            .map(|n| format!("block_{n}"))
            .find(|name| {
                !self.entries.iter().chain(&self.extra).any(|e| {
                    e["name"]
                        .as_str()
                        .is_some_and(|n| n.eq_ignore_ascii_case(name))
                        || e["model"]["id"] == format!("local:{name}")
                })
            })
            .unwrap();
        json!({"name":name,"id":id,"color":"#ad754d","model":preset(Preset::Corner, &name)})
    }

    pub fn validate(&self, index: usize, entry: &Value) -> Result<SolidSpec, String> {
        let name = entry["name"].as_str().unwrap_or_default();
        let id = entry["id"].as_u64().unwrap_or_default();
        if index >= self.entries.len()
            && (name.is_empty()
                || name.len() > 64
                || !name
                    .bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
                || !(8..=65534).contains(&id))
        {
            return Err(
                "Invalid new block: use lowercase letters, digits or _, and an ID from 8 to 65534"
                    .into(),
            );
        }
        let current = Family::parse(entry)?;
        let spec: SolidSpec = serde_json::from_value(entry["model"].clone()).map_err(|e| {
            format!("Unsupported model ({e}): choose boxes, a wedge or an extrusion")
        })?;
        let recipe = spec.recipe()?;
        if let Some(p) = &spec.facing_property {
            let values = entry["properties"][p]
                .as_array()
                .filter(|v| !v.is_empty())
                .ok_or_else(|| format!("Missing {p}: choose a fixed facing"))?;
            for v in values {
                spec.resolve_facing(&[(p.clone(), v.as_str().unwrap_or_default().into())])?;
            }
        }
        let mut ids = std::collections::BTreeSet::from([spec.id.clone()]);
        if index >= self.entries.len() && block_names::BUILT_INS.contains(&name) {
            return Err("Built-in name: choose a new block name".into());
        }
        for (i, (other, layout)) in self
            .entries
            .iter()
            .chain(&self.extra)
            .zip(&self.families)
            .enumerate()
        {
            if i == index && i < self.entries.len() {
                continue;
            }
            if other["name"] == name
                || layout
                    .as_ref()
                    .is_some_and(|f| f.first <= current.last && current.first <= f.last)
            {
                return Err("Duplicate block: choose a different name or material ID".into());
            }
            if let Ok(found) = serde_json::from_value::<SolidSpec>(other["model"].clone()) {
                if found.id == spec.id && found.recipe()? != recipe {
                    return Err(
                        "Shared solid ID: choose another ID before changing the shape".into(),
                    );
                }
                ids.insert(found.id);
            }
        }
        if ids.len() > MAX_SOLIDS {
            return Err(format!(
                "Too many shapes: keep at most {MAX_SOLIDS} solid IDs"
            ));
        }
        if index >= self.entries.len() && index + self.extra.len() >= 4096 {
            return Err("Block set full: keep at most 4096 entries".into());
        }
        Ok(spec)
    }

    pub fn save(&self, key: (usize, usize), index: usize, entry: Value) -> Result<Save, String> {
        self.validate(index, &entry)?;
        let mut request = Save {
            key,
            resource: self.resource.clone(),
            before: self.payload.clone(),
            index,
            entry: entry.clone(),
            target: None,
            after: Value::Null,
        };
        if self.set_path.is_empty() {
            let mut payload = self.payload.clone();
            let line = entry.to_string();
            if line.len() > 2000 {
                return Err("Inline block too large: move this block to a .blockdef file".into());
            }
            if payload["blocks"].is_null() {
                payload["blocks"] = json!([]);
            }
            let lines = payload["blocks"]
                .as_array_mut()
                .ok_or("Invalid world blocks: supply a list")?;
            if index == lines.len() {
                lines.push(json!(line));
            } else {
                lines[index] = json!(line);
            }
            request.after = payload;
        } else {
            let (file, data) = if let Some(file) = self.set["blocks"][index].as_str() {
                (file, entry)
            } else {
                let mut set = self.set.clone();
                let list = set["blocks"].as_array_mut().unwrap();
                if index == list.len() {
                    list.push(entry);
                } else {
                    list[index] = entry;
                }
                (self.set_path.as_str(), set)
            };
            let original = &self.original[file];
            let text = if serde_json::from_str::<Value>(original).ok().as_ref() == Some(&data) {
                original.clone()
            } else {
                serde_json::to_string_pretty(&data).map_err(|e| e.to_string())? + "\n"
            };
            request.target = Some((file.to_owned(), self.files.clone()));
            request.after = json!(text);
        }
        Ok(request)
    }

    pub fn saved(&mut self, save: &Save) {
        let (index, entry) = (save.index, &save.entry);
        if let Some((file, _)) = &save.target {
            let text = save.after.as_str().unwrap();
            self.files.insert(file.clone(), text.to_owned());
            if file == &self.set_path {
                self.set = serde_json::from_str(text).unwrap();
            }
        } else {
            self.payload = save.after.clone();
        }
        let family = Family::parse(entry).ok();
        if self.entries.len() == index {
            self.entries.push(entry.clone());
            self.families.insert(index, family);
        } else {
            self.entries[index] = entry.clone();
            self.families[index] = family;
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Preset {
    Box,
    Corner,
    Wedge,
    Hex,
}

fn preset(p: Preset, name: &str) -> SolidSpec {
    let name: String = name
        .to_ascii_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .take(64)
        .collect();
    let name = name.trim_start_matches('_');
    let name = if name.is_empty() { "shape" } else { name };
    let boxes = match p {
        Preset::Box => Some(vec![[[0.; 3], [1.; 3]]]),
        Preset::Corner => Some(vec![
            [[0.; 3], [1., 0.25, 1.]],
            [[0., 0.25, 0.75], [1.; 3]],
            [[0., 0.25, 0.], [0.25, 1., 0.75]],
        ]),
        Preset::Wedge | Preset::Hex => None,
    };
    SolidSpec {
        kind: Kind::Solid,
        id: format!("local:{name}"),
        revision: 1,
        wedge: matches!(p, Preset::Wedge).then_some(true),
        extrusion: matches!(p, Preset::Hex).then(|| {
            let inset = 274. / 4096.;
            Extrusion {
                polygon: vec![
                    [0.5, 0.],
                    [1. - inset, 0.25],
                    [1. - inset, 0.75],
                    [0.5, 1.],
                    [inset, 0.75],
                    [inset, 0.25],
                ],
                y: [0., 1.],
            }
        }),
        boxes,
        facing: None,
        facing_property: None,
    }
}

pub(super) fn editable(entry: &Value) -> Result<(), String> {
    let reason = |why: &str| format!("{why}: choose another block or edit the definition as text");
    if entry["collide"] == false || !entry["fluid"].is_null() || !entry["embed"].is_null() {
        return Err(reason("This block cannot hold a colliding solid"));
    }
    if entry["variants"]
        .as_array()
        .is_some_and(|v| v.iter().any(|v| !v["model"].is_null()))
    {
        return Err(reason("This block has model variants"));
    }
    let m = &entry["model"];
    if m.is_null()
        || m.as_str().is_some_and(|name| {
            matches!(
                name.split_whitespace().next(),
                Some(
                    "cube"
                        | "full"
                        | "slab"
                        | "top"
                        | "top_slab"
                        | "top-slab"
                        | "post"
                        | "stair"
                        | "stairs"
                        | "ramp"
                )
            )
        })
        || matches!(m["kind"].as_str(), Some("shape" | "cube"))
    {
        return Ok(());
    }
    if m["kind"] != "solid_v1" {
        return Err(reason("This panel cannot edit this model"));
    }
    serde_json::from_value::<SolidSpec>(m.clone()).map_err(|_| reason("Unknown solid fields"))?;
    Ok(())
}

#[derive(Debug, Clone, Copy)]
pub(super) enum Edit {
    Preset(Preset),
    Vertex(usize, i32),
    Height(usize, i32),
    Bevel,
    RemoveVertex,
    SurfaceUv(bool),
    Add,
    Remove,
    Resize(usize, usize, i32),
    Turn,
}

pub(super) struct Draft {
    pub index: usize,
    pub selected: usize,
    pub entry: Value,
    pub undo: Vec<Value>,
    pub redo: Vec<Value>,
}

impl Draft {
    pub fn open(doc: &Document, index: usize) -> Self {
        Self {
            index,
            selected: 0,
            entry: doc
                .entries
                .get(index)
                .cloned()
                .unwrap_or_else(|| doc.new_entry()),
            undo: vec![],
            redo: vec![],
        }
    }

    pub fn changed(&self, doc: &Document) -> bool {
        doc.entries.get(self.index) != Some(&self.entry)
    }

    pub fn boxes(&self) -> &[Value] {
        self.entry["model"]["boxes"]
            .as_array()
            .map_or(&[], Vec::as_slice)
    }

    pub fn vertices(&self) -> &[Value] {
        self.entry["model"]["extrusion"]["polygon"]
            .as_array()
            .map_or(&[], Vec::as_slice)
    }

    pub fn write(&mut self, doc: &Document, mut entry: Value) -> Result<(), String> {
        if let Some(base) = doc.entries.get(self.index)
            && base["model"]["kind"] == "solid_v1"
            && entry["model"]["kind"] == "solid_v1"
        {
            entry["model"]["revision"] = base["model"]["revision"].clone();
            if serde_json::from_value::<SolidSpec>(entry["model"].clone()).ok()
                == serde_json::from_value::<SolidSpec>(base["model"].clone()).ok()
            {
                entry["model"] = base["model"].clone();
            } else {
                let rev = base["model"]["revision"]
                    .as_u64()
                    .filter(|r| *r < u32::MAX as u64)
                    .ok_or("Last solid revision: choose a new block")?;
                entry["model"]["revision"] = json!(rev + 1);
            }
        }
        if entry != self.entry {
            self.redo.clear();
            if self.undo.len() >= 64 {
                self.undo.remove(0);
            }
            self.undo.push(std::mem::replace(&mut self.entry, entry));
            self.clamp_selection();
        }
        Ok(())
    }

    pub fn history(&mut self, redo: bool) {
        let (from, to) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        if let Some(entry) = from.pop() {
            to.push(std::mem::replace(&mut self.entry, entry));
            self.clamp_selection();
        }
    }
    fn clamp_selection(&mut self) {
        self.selected = self.selected.min(
            self.boxes()
                .len()
                .max(self.vertices().len())
                .saturating_sub(1),
        );
    }

    pub fn edit(&mut self, doc: &Document, op: Edit) -> Result<(), String> {
        editable(&self.entry)?;
        let mut entry = self.entry.clone();
        if let Edit::SurfaceUv(enabled) = op {
            if (entry["texture_projection"] == "surface") == enabled {
                return Ok(());
            }
            if enabled {
                entry["texture_projection"] = json!("surface");
            } else {
                entry.as_object_mut().unwrap().remove("texture_projection");
            }
            return self.write(doc, entry);
        }
        let mut current = serde_json::from_value::<SolidSpec>(entry["model"].clone()).ok();
        let spec = match op {
            Edit::Preset(p) => {
                let mut next = preset(p, entry["name"].as_str().unwrap_or_default());
                if let Some(old) = current {
                    next.id = old.id;
                    next.facing = old.facing;
                    next.facing_property = old.facing_property;
                }
                self.selected = 0;
                next
            }
            Edit::Turn => {
                let mut s = current.take().ok_or("No model: choose a shape")?;
                if s.facing_property.is_some() {
                    return Err("A property sets the facing: select a state to preview it".into());
                }
                let turn = (s.facing.unwrap_or_default().turns() + 1) % 4;
                s.facing = Some(Facing::ALL[turn]);
                s
            }
            Edit::Vertex(..) | Edit::Height(..) | Edit::Bevel | Edit::RemoveVertex => {
                let mut s = current.take().ok_or("No model: choose a shape")?;
                let extrusion = s
                    .extrusion
                    .as_mut()
                    .ok_or("No extrusion: choose Hex post")?;
                let p = extrusion
                    .polygon
                    .get_mut(self.selected)
                    .ok_or("Missing corner: choose a point")?;
                match op {
                    Edit::Vertex(axis, by) => p[axis] += f64::from(by) / 16.,
                    Edit::Height(end, by) => extrusion.y[end] += f64::from(by) / 8.,
                    Edit::Bevel => {
                        let corner = *p;
                        let n = extrusion.polygon.len();
                        let inset = |i: usize| {
                            std::array::from_fn(|a| {
                                let value = (3. * corner[a] + extrusion.polygon[i][a]) * 0.25;
                                let scale = f64::from(super::super::solid_format::SCALE);
                                (value * scale).round() / scale
                            })
                        };
                        let before = inset((self.selected + n - 1) % n);
                        let after = inset((self.selected + 1) % n);
                        extrusion.polygon[self.selected] = before;
                        extrusion.polygon.insert(self.selected + 1, after);
                    }
                    Edit::RemoveVertex => {
                        extrusion.polygon.remove(self.selected);
                    }
                    _ => unreachable!(),
                }
                s
            }
            other => {
                let mut s = current.take().ok_or("No model: choose a shape")?;
                let mask = if matches!(other, Edit::Add) {
                    super::super::solid_geometry::compile_solid(&s.recipe()?.primitive)?[0].mask
                } else {
                    None
                };
                let boxes = s.boxes.as_mut().ok_or("No boxes: choose Box or Corner")?;
                match other {
                    Edit::Add => {
                        if boxes.len() >= 8 {
                            return Err("Eight boxes already: remove one to add another".into());
                        }
                        let mask = mask.ok_or("No boxes: choose Box or Corner")?;
                        let point = (0..512)
                            .map(|i| [i % 8, i / 64, i / 8 % 8])
                            .find(|&[x, y, z]| !mask.get(x, y, z))
                            .ok_or("No free space: shrink a box before adding another")?
                            .map(|n| n as f64 / 8.);
                        self.selected = boxes.len();
                        boxes.push([point, point.map(|v| v + 0.125)]);
                    }
                    Edit::Remove if boxes.len() > 1 => {
                        boxes.remove(self.selected);
                    }
                    Edit::Resize(end, axis, by) => {
                        let b = boxes
                            .get_mut(self.selected)
                            .ok_or("No box: add one first")?;
                        let v = b[end][axis] + by as f64 * 0.125;
                        if !(0.0..=1.0).contains(&v)
                            || (end == 0 && v >= b[1][axis])
                            || (end == 1 && v <= b[0][axis])
                        {
                            return Err(
                                "Invalid size: keep at least one eighth inside the cell".into()
                            );
                        }
                        b[end][axis] = v;
                    }
                    _ => return Err("One box left: resize it or change the shape".into()),
                }
                s
            }
        };
        spec.recipe()?;
        entry["model"] = json!(spec);
        self.write(doc, entry)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn root() -> &'static Path {
        Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../plugins/voxel/samples/signed-dock"
        ))
    }
    fn load() -> Document {
        Document::load(
            root(),
            "map/world".into(),
            "block_set",
            json!({"block_set":"assets/blocks/dock.blockset"}),
        )
        .unwrap()
    }

    #[test]
    fn a_box_edit_changes_only_its_model_and_undo_recovers_the_original_bytes() {
        let mut doc = load();
        let mut draft = Draft::open(&doc, 0);
        assert!(draft.edit(&doc, Edit::Resize(1, 1, 1)).is_err());
        assert!(!draft.changed(&doc));
        draft.selected = 2;
        draft.edit(&doc, Edit::Resize(1, 0, 1)).unwrap();
        draft.edit(&doc, Edit::Resize(1, 0, 1)).unwrap();
        assert_eq!(draft.entry["model"]["revision"], 2);
        assert_eq!(draft.entry["properties"], doc.entries[0]["properties"]);
        assert_eq!(draft.entry["model"]["boxes"][2][1][0], 0.5);
        let saved = doc.save((0, 0), 0, draft.entry.clone()).unwrap();
        assert_eq!(
            saved.target.as_ref().unwrap().0,
            "assets/blocks/corner.blockdef"
        );
        doc.saved(&saved);
        assert!(!draft.changed(&doc));
        draft.history(false);
        draft.history(false);
        let undo = doc.save((0, 0), 0, draft.entry.clone()).unwrap();
        let (file, old) = undo.target.as_ref().unwrap();
        assert_eq!(undo.after, doc.original[file]);
        assert_eq!(old[file], saved.after);
        draft.history(true);
        draft.history(true);
        assert!(!draft.changed(&doc));
    }

    #[test]
    fn texture_scale_undo_keeps_the_geometry_revision() {
        let mut doc = load();
        doc.entries[1]["textures"] = json!({"all":"assets/rock.png"});
        let mut draft = Draft::open(&doc, 1);
        let original = draft.entry.clone();
        draft.edit(&doc, Edit::SurfaceUv(true)).unwrap();
        assert_eq!(draft.entry["model"], original["model"]);
        assert_eq!(draft.entry["texture_projection"], "surface");
        draft.edit(&doc, Edit::SurfaceUv(true)).unwrap();
        assert_eq!(draft.undo.len(), 1);
        draft.history(false);
        assert_eq!(draft.entry, original);
        draft.history(true);
        draft.edit(&doc, Edit::SurfaceUv(false)).unwrap();
        assert_eq!(draft.entry, original);
    }

    #[test]
    fn a_prism_can_be_beveled_shortened_and_recovered_without_a_partial_edit() {
        let doc = load();
        let mut draft = Draft::open(&doc, 2);
        let original = draft.entry.clone();
        draft.edit(&doc, Edit::Preset(Preset::Hex)).unwrap();
        let post = draft.entry.clone();
        assert_eq!(draft.vertices().len(), 6);
        assert!(draft.edit(&doc, Edit::Vertex(1, -1)).is_err());
        assert_eq!(draft.entry, post);
        assert_eq!(draft.undo.len(), 1);
        draft.edit(&doc, Edit::Vertex(0, 1)).unwrap();
        draft.edit(&doc, Edit::Height(1, -1)).unwrap();
        assert_eq!(draft.entry["model"]["extrusion"]["y"], json!([0., 0.875]));
        draft.edit(&doc, Edit::Bevel).unwrap();
        draft.selected = 4;
        draft.edit(&doc, Edit::Bevel).unwrap();
        assert_eq!(draft.vertices().len(), 8);
        assert!(draft.edit(&doc, Edit::Bevel).is_err());
        let eight = draft.entry.clone();
        for _ in 0..5 {
            draft.edit(&doc, Edit::RemoveVertex).unwrap();
        }
        assert_eq!(draft.vertices().len(), 3);
        assert!(draft.edit(&doc, Edit::RemoveVertex).is_err());
        draft.edit(&doc, Edit::Turn).unwrap();
        let after = doc.save((0, 0), 2, draft.entry.clone()).unwrap();
        let set: Value = serde_json::from_str(after.after.as_str().unwrap()).unwrap();
        assert_eq!(set["blocks"][2], draft.entry);
        for _ in 0..6 {
            draft.history(false);
        }
        assert_eq!(draft.entry, eight);
        for _ in 0..4 {
            draft.history(false);
        }
        assert_eq!(draft.entry, post);
        draft.history(false);
        assert_eq!(draft.entry, original);
        draft.history(true);
        assert_eq!(draft.entry, post);
    }

    #[test]
    fn new_solid_is_a_single_set_edit_with_an_unused_id() {
        let doc = load();
        let mut draft = Draft::open(&doc, 2);
        assert_eq!(draft.entry["id"], 48);
        draft.edit(&doc, Edit::Preset(Preset::Wedge)).unwrap();
        draft.edit(&doc, Edit::Turn).unwrap();
        assert_eq!(draft.entry["model"]["facing"], "west");
        let request = doc.save((0, 0), 2, draft.entry.clone()).unwrap();
        assert_eq!(request.target.as_ref().unwrap().0, doc.set_path);
        let set: Value = serde_json::from_str(request.after.as_str().unwrap()).unwrap();
        assert_eq!(set["blocks"][2], draft.entry);
        assert_eq!(set["blocks"][0], doc.set["blocks"][0]);
        draft.entry["id"] = json!(41);
        assert!(doc.save((0, 0), 2, draft.entry).is_err());
    }

    #[test]
    fn renaming_a_new_block_does_not_reuse_its_solid_id() {
        let mut doc = load();
        let mut first = Draft::open(&doc, 2);
        first.entry["name"] = json!("baluster");
        let req = doc.save((0, 0), 2, first.entry.clone()).unwrap();
        doc.saved(&req);
        let next = doc.new_entry();
        assert_eq!(next["model"]["id"], "local:block_2");
        doc.validate(3, &next).unwrap();
    }

    #[test]
    fn show_the_effective_name_mapping_for_inline_blocks_and_assets() {
        let load_with = |defs: Vec<Value>| {
            Document::load(root(),"map/world".into(),"block_set",
                json!({"block_set":"assets/blocks/dock.blockset","blocks":defs.iter().map(Value::to_string).collect::<Vec<_>>() })).unwrap()
        };
        let doc = load_with(vec![
            json!({"id":9,"name":"STONE"}),
            json!({"id":52,"name":"CORNER"}),
        ]);
        let warnings = doc.name_warnings(None);
        assert_eq!(warnings.len(), 2);
        assert!(
            warnings
                .iter()
                .any(|m| m.contains("\"STONE\" (ID 9) selects \"stone\" (ID 1)"))
        );
        assert!(
            warnings
                .iter()
                .any(|m| m.contains("\"CORNER\" (ID 52) selects \"corner\" (ID 40)"))
        );
        let replacement = load_with(vec![json!({"id":1,"name":"STONE"})]);
        assert!(replacement.name_warnings(None).is_empty());
    }

    #[test]
    fn a_sparse_set_ending_at_the_last_id_still_accepts_a_new_block() {
        let lines = [
            json!({"name":"tail","id":65534}),
            json!({"name":"tide","id":8,"fluid":true}),
        ]
        .map(|l| l.to_string());
        let doc = Document::load(
            root(),
            "map/world".into(),
            "block_set",
            json!({"blocks":lines}),
        )
        .unwrap();
        let entry = doc.new_entry();
        assert_eq!(entry["id"], 16);
        doc.validate(2, &entry).unwrap();
    }

    #[test]
    fn new_blocks_skip_implicit_levels_and_warn_before_a_case_alias_is_saved() {
        let lines = [
            json!({"name":"tide","id":80,"fluid":{"spread":5}}),
            json!({"name":"BLOCK_1","id":23}),
        ]
        .map(|l| l.to_string());
        let mut doc = Document::load(
            root(),
            "map/world".into(),
            "block_set",
            json!({"blocks":lines}),
        )
        .unwrap();
        let mut draft = Draft::open(&doc, 2);
        assert_eq!(draft.entry["id"], 86);
        assert_eq!(draft.entry["name"], "block_2");
        draft.entry["id"] = json!(85);
        assert!(doc.validate(2, &draft.entry).is_err());
        draft.entry["id"] = json!(86);
        draft.entry["name"] = json!("block_1");
        let warnings = doc.name_warnings(Some(&draft));
        assert_eq!(warnings.len(), 1);
        let save = doc.save((0, 0), 2, draft.entry).unwrap();
        doc.saved(&save);
        assert_eq!(doc.name_warnings(None), warnings);
    }

    #[test]
    fn inline_and_asset_ids_share_one_namespace() {
        let doc = Document::load(root(),"map/world".into(),"block_set",
             json!({"block_set":"assets/blocks/dock.blockset","blocks":[json!({"name":"extra","id":48}).to_string()]})).unwrap();
        let mut draft = Draft::open(&doc, 2);
        assert_eq!(draft.entry["id"], 49);
        draft.entry["id"] = json!(48);
        assert!(doc.save((0, 0), 2, draft.entry).is_err());
        let mut draft = Draft::open(&doc, 0);
        draft.edit(&doc, Edit::Preset(Preset::Corner)).unwrap();
        assert!(!draft.changed(&doc));
        draft.selected = 2;
        draft.edit(&doc, Edit::Resize(1, 0, 1)).unwrap();
        draft.edit(&doc, Edit::Resize(1, 0, -1)).unwrap();
        assert!(!draft.changed(&doc));
    }

    #[test]
    fn inline_blocks_keep_other_fields_and_refuse_unknown_assets() {
        let doc = Document::load(
            root(),
            "map/world".into(),
            "block_set",
            json!({"seed":212,"blocks":[]}),
        )
        .unwrap();
        let mut draft = Draft::open(&doc, 0);
        draft.edit(&doc, Edit::Preset(Preset::Box)).unwrap();
        assert!(draft.edit(&doc, Edit::Add).is_err());
        draft.edit(&doc, Edit::Resize(1, 1, -1)).unwrap();
        draft.edit(&doc, Edit::Add).unwrap();
        assert_eq!(draft.boxes().len(), 2);
        draft.edit(&doc, Edit::Remove).unwrap();
        let request = doc.save((0, 0), 0, draft.entry.clone()).unwrap();
        assert!(request.target.is_none());
        assert_eq!(request.after["seed"], 212);
        assert_eq!(request.after["blocks"][0], draft.entry.to_string());
        assert!(editable(&json!({"model":{"kind":"solid_v2"}})).is_err());
        assert!(editable(&json!({"model":{"kind":"mesh"}})).is_err());
        assert!(
            read(
                root(),
                "assets/../dock.blockset",
                ".blockset",
                &mut Files::new(),
                &mut 0
            )
            .is_err()
        );
    }
}
