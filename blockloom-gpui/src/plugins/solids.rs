//! The block set asset widget. Edits stay in a local draft until Save.

mod model;
mod preview;

use super::{Plugins, Request, frame, records, rows, solid_format::Facing, text, view::heading};
use blockstitch_gpui::property_form::{PropertyEvent, StitchPropertyForm};
use blockstitch_view::property_form::PropertyForm;
use gpui::{prelude::*, *};
pub(super) use model::Save;
use model::{Document, Draft, Edit, Preset};
use preview::{Layer, Preview};
use serde_json::{Value, json};
use std::path::Path;

type Key = (usize, usize);

fn columns(width: f64) -> usize {
    if width >= 844. {
        3
    } else if width >= 552. {
        2
    } else {
        1
    }
}

pub(super) fn field_width(width: f64) -> f64 {
    ((width - 16.) / columns(width) as f64 - 16.)
        .floor()
        .max(180.)
}

pub(super) struct Slot {
    resource: String,
    field: String,
    payload: Value,
    document: Result<Document, String>,
    draft: Option<Draft>,
    form: Option<Entity<StitchPropertyForm>>,
    changes: Option<Subscription>,
    layer: Layer,
    angle: usize,
    state: usize,
    preview: Option<Preview>,
    name_warnings: Vec<String>,
    problem: String,
    conflict: bool,
    saved: bool,
}

impl Slot {
    fn new(root: &Path, resource: String, field: String, payload: Value) -> Self {
        let document = Document::load(root, resource.clone(), &field, payload.clone());
        let draft = document
            .as_ref()
            .ok()
            .filter(|doc| !doc.entries.is_empty())
            .map(|doc| Draft::open(doc, 0));
        Self {
            resource,
            field,
            payload,
            document,
            draft,
            form: None,
            changes: None,
            layer: Layer::Surface,
            angle: 2,
            state: 0,
            preview: None,
            name_warnings: Vec::new(),
            problem: String::new(),
            conflict: false,
            saved: false,
        }
    }

    pub(super) fn dirty(&self) -> bool {
        matches!((&self.document,&self.draft),(Ok(doc),Some(d)) if d.changed(doc))
    }

    pub(super) fn form(&self) -> Option<&Entity<StitchPropertyForm>> {
        self.form.as_ref()
    }

    fn directions(&self) -> Vec<Facing> {
        let Some(draft) = &self.draft else {
            return Vec::new();
        };
        let model = &draft.entry["model"];
        if let Some(property) = model["facing_property"].as_str() {
            return rows(&draft.entry["properties"][property])
                .iter()
                .filter_map(|v| Facing::all().into_iter().find(|f| v == f.name()))
                .collect();
        }
        vec![serde_json::from_value(model["facing"].clone()).unwrap_or_default()]
    }

    fn refresh(&mut self) {
        self.preview = None;
        self.problem.clear();
        if let Ok(doc) = &self.document {
            self.name_warnings = doc.name_warnings(self.draft.as_ref());
        }
        let (Ok(doc), Some(draft)) = (&self.document, &self.draft) else {
            return;
        };
        let entry = &draft.entry;
        if let Err(e) = model::editable(entry) {
            self.problem = e;
            return;
        }
        if entry["model"]["kind"] != "solid_v1" {
            return;
        }
        let dirs = self.directions();
        self.state = self.state.min(dirs.len().saturating_sub(1));
        let facing = dirs.get(self.state).copied().unwrap_or_default();
        let result = doc.validate(draft.index, entry).and_then(|spec| {
            preview::render(
                &spec,
                facing,
                self.angle,
                self.layer,
                text(&entry["color"]),
                draft.selected,
            )
        });
        match result {
            Ok(p) => self.preview = Some(p),
            Err(e) => self.problem = e,
        }
    }

    fn fields(&self) -> Option<PropertyForm> {
        let doc = self.document.as_ref().ok()?;
        let draft = self.draft.as_ref()?;
        let e = &draft.entry;
        if e["model"]["kind"] != "solid_v1" || model::editable(e).is_err() {
            return None;
        }
        let mut fields = Vec::new();
        let mut values = json!({});
        if draft.index == doc.entries.len() {
            fields.push(
                json!({"name":"name","type":"text","max_len":64,"ui":{"label":"Block name"}}),
            );
            fields.push(
                json!({"name":"id","type":"int","min":8,"max":65534,"ui":{"label":"Material ID"}}),
            );
            values["name"] = e["name"].clone();
            values["id"] = e["id"].clone();
        }
        fields.push(json!({"name":"solid","type":"text","max_len":80,"ui":{"label":"Solid ID"}}));
        values["solid"] = e["model"]["id"].clone();
        fields.push(json!({"name":"color","type":"color","ui":{"label":"Color"}}));
        values["color"] = e.get("color").cloned().unwrap_or_else(|| json!("#a1a6aa"));
        Some(PropertyForm::new(fields, values))
    }
}

#[derive(Clone, Copy, Debug)]
enum Action {
    Select(usize),
    Reload,
    Layer(Layer),
    Angle,
    State,
    Box(usize),
    Change(Edit),
    Undo,
    Redo,
    Save,
}

impl Plugins {
    pub(super) fn load_solids(&mut self, state: &Value, cx: &mut Context<Self>) {
        let mut previous = std::mem::take(&mut self.panels.solids);
        let mut fresh = Vec::new();
        for (i, panel) in self.panels.definitions.iter().enumerate() {
            for (j, item) in rows(&panel["panel"]["items"]).iter().enumerate() {
                if item["kind"] != "asset" {
                    continue;
                }
                let key = (i, j);
                let resource = format!("{}/{}", text(&panel["plugin"]), text(&item["resource"]));
                let field = text(&item["field"]).to_owned();
                let ty = rows(&state["plugins"]["types"])
                    .iter()
                    .find(|t| t["name"] == resource);
                if !ty.is_some_and(|ty| {
                    rows(&ty["fields"]).iter().any(|f| {
                        f["name"] == field && f["type"] == "asset" && f["kind"] == "blockset"
                    })
                }) {
                    continue;
                }
                let payload = records::record(state, None, &resource)
                    .map(|r| r["payload"].clone())
                    .unwrap_or_default();
                let slot = if let Some(mut slot) = previous.remove(&key)
                    && slot.resource == resource
                    && slot.field == field
                    && (slot.payload == payload || slot.dirty())
                {
                    slot.conflict = slot
                        .document
                        .as_ref()
                        .is_ok_and(|doc| doc.payload != payload);
                    slot.payload = payload;
                    slot
                } else {
                    fresh.push(key);
                    Slot::new(&self.folder, resource, field, payload)
                };
                self.panels.solids.insert(key, slot);
            }
        }
        for key in fresh {
            self.solid_form(key, cx);
        }
    }

    fn solid_form(&mut self, key: Key, cx: &mut Context<Self>) {
        let Some(slot) = self.panels.solids.get_mut(&key) else {
            return;
        };
        slot.refresh();
        slot.form = None;
        slot.changes = None;
        if let Some(fields) = slot.fields() {
            let view = cx.new(|_| {
                super::picker::form(
                    &self.picker,
                    self.kit.clone(),
                    fields,
                    field_width(self.records.width),
                )
            });
            slot.changes = Some(cx.subscribe(
                &view,
                move |this, source, event: &PropertyEvent, cx| {
                    let PropertyEvent::Changed(value) = event;
                    let Some(slot) = this.panels.solids.get_mut(&key) else {
                        return;
                    };
                    if slot.form.as_ref() != Some(&source) {
                        return;
                    }
                    let (Ok(doc), Some(draft)) = (&slot.document, &mut slot.draft) else {
                        return;
                    };
                    let mut entry = draft.entry.clone();
                    if draft.index == doc.entries.len() {
                        entry["name"] = value["name"].clone();
                        entry["id"] = value["id"].clone();
                    }
                    if value["color"] != source.read(cx).form.value["color"] {
                        entry["color"] = value["color"].clone();
                    }
                    entry["model"]["id"] = value["solid"].clone();
                    if let Err(problem) = draft.write(doc, entry) {
                        slot.problem = problem;
                    } else {
                        source.update(cx, |view, cx| {
                            view.form.value = value.clone();
                            cx.notify();
                        });
                        slot.refresh();
                    }
                    cx.notify();
                },
            ));
            slot.form = Some(view);
        }
    }

    fn solid_action(&mut self, key: Key, action: Action, cx: &mut Context<Self>) {
        if self.action_pending() || self.panels.playing {
            return;
        }
        let Some(slot) = self.panels.solids.get_mut(&key) else {
            return;
        };
        self.error.clear();
        self.message.clear();
        if matches!(action, Action::Reload) {
            *slot = Slot::new(
                &self.folder,
                slot.resource.clone(),
                slot.field.clone(),
                slot.payload.clone(),
            );
        } else if let Ok(doc) = &slot.document {
            if let Action::Select(i) = action {
                if slot.dirty() || i > doc.entries.len() {
                    return;
                }
                slot.draft = Some(Draft::open(doc, i));
                slot.saved = false;
                slot.state = 0;
            } else if let Some(draft) = &mut slot.draft {
                match action {
                    Action::Layer(layer) => slot.layer = layer,
                    Action::Angle => slot.angle = (slot.angle + 1) % 4,
                    Action::State => {
                        slot.state = (slot.state + 1) % slot.directions().len().max(1);
                    }
                    Action::Box(index) => draft.selected = index,
                    Action::Change(op) => {
                        if let Err(e) = draft.edit(doc, op) {
                            self.error = e;
                            cx.notify();
                            return;
                        }
                    }
                    Action::Undo | Action::Redo => draft.history(matches!(action, Action::Redo)),
                    Action::Save => {
                        if slot.conflict || !draft.changed(doc) {
                            return;
                        }
                        match doc.save(key, draft.index, draft.entry.clone()) {
                            Ok(save) => self.start(Request::Solid(Box::new(save)), cx),
                            Err(e) => self.error = e,
                        }
                        cx.notify();
                        return;
                    }
                    _ => return,
                }
            }
        }
        self.solid_form(key, cx);
        cx.notify();
    }

    pub(super) fn solid_saved(&mut self, save: &Save, cx: &mut Context<Self>) {
        let Some(slot) = self
            .panels
            .solids
            .get_mut(&save.key)
            .filter(|s| s.resource == save.resource)
        else {
            return;
        };
        let Ok(doc) = &mut slot.document else {
            return;
        };
        doc.saved(save);
        slot.conflict = false;
        slot.payload = doc.payload.clone();
        slot.saved = true;
        self.solid_form(save.key, cx);
    }

    pub(super) fn solid_view(&self, key: Key, cx: &Context<Self>) -> Div {
        let cols = columns(self.records.width);
        let group = || {
            div()
                .flex()
                .flex_col()
                .gap_1()
                .w_full()
                .min_w_0()
                .text_size(px(13.))
        };
        let mut body = group();
        let Some(slot) = self.panels.solids.get(&key) else {
            return body
                .child(self.note("Unsupported asset editor: open the file in Assets.", true));
        };
        let row = || div().flex().flex_wrap().items_center().gap_1().w_full();
        let button = |label: &'static str, action: Action, enabled: bool, selected: bool| {
            let enabled = enabled && !self.action_pending();
            frame::action_button(
                &self.kit,
                format!("shape-{key:?}-{label}-{action:?}"),
                label,
                matches!(action, Action::Save),
                enabled,
            )
            .px_2()
            .h(px(28.))
            .text_size(px(12.))
            .when(selected, |b| b.border_color(self.kit.c("accent")))
            .when(enabled, |b| {
                b.on_click(cx.listener(move |this, _, window, cx| {
                    this.records.focus.focus(window, cx);
                    let view = cx.entity().downgrade();
                    window.on_next_frame(move |_, cx| {
                        let _ = view.update(cx, |this, cx| this.solid_action(key, action, cx));
                    });
                }))
            })
        };
        let dirty = slot.dirty();
        let reload = button(
            if dirty { "Discard" } else { "Reload" },
            Action::Reload,
            true,
            false,
        );
        let doc = match &slot.document {
            Ok(doc) => doc,
            Err(e) => return body.child(self.note(e.clone(), true)).child(reload),
        };
        let count = doc.entries.len();
        let index = slot.draft.as_ref().map_or(0, |d| d.index);
        body = body.child(self.note(doc.name().to_owned(), false)).child(
            row()
                .child(button(
                    "Prev",
                    Action::Select(index.saturating_sub(1)),
                    !dirty && index > 0,
                    false,
                ))
                .child(button(
                    "Next",
                    Action::Select(index + 1),
                    !dirty && index + 1 < count,
                    false,
                ))
                .child(button("New block", Action::Select(count), !dirty, false))
                .child(reload),
        );
        for warning in slot.name_warnings.iter().take(3) {
            body = body.child(self.note(warning.clone(), true));
        }
        if slot.name_warnings.len() > 3 {
            body = body.child(self.note(
                format!(
                    "{} more conflicting names. Fix these and reload.",
                    slot.name_warnings.len() - 3
                ),
                true,
            ));
        }
        let Some(draft) = &slot.draft else {
            return body.child(self.note("Choose New block to add a solid to this world.", false));
        };
        let name = text(&draft.entry["name"]);
        let tag = if slot.saved && !dirty {
            format!("{} of {count}, saved", index + 1)
        } else if index == count {
            "New".to_string()
        } else {
            format!("{} of {count}", index + 1)
        };
        body = body.child(
            row()
                .gap_2()
                .child(heading(if dirty {
                    format!("{name} (draft)")
                } else {
                    name.to_owned()
                }))
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(self.kit.c("textDim"))
                        .child(tag),
                ),
        );
        if slot.conflict {
            body = body.child(self.note(
                "The world changed: discard this draft and reload the latest blocks.",
                true,
            ));
        }
        if !slot.problem.is_empty() {
            body = body.child(self.note(slot.problem.clone(), true));
        }
        if model::editable(&draft.entry).is_err() {
            return body;
        }
        let save = slot.preview.is_some() && dirty && !slot.conflict;
        body = body.child(
            row()
                .child(button("Save", Action::Save, save, false))
                .child(button("Undo", Action::Undo, !draft.undo.is_empty(), false))
                .child(button("Redo", Action::Redo, !draft.redo.is_empty(), false)),
        );
        let mut viewer = group();
        if let Some(preview) = &slot.preview {
            let layers = [
                ("Surface", Layer::Surface),
                ("Collision", Layer::Collision),
                ("Pick", Layer::Pick),
            ];
            viewer = viewer
                .child(row().children(
                    layers.map(|(l, v)| button(l, Action::Layer(v), true, slot.layer == v)),
                ))
                .child(
                    div()
                        .w_full()
                        .flex_none()
                        .h(px(if cols == 3 { 104. } else { 162. }))
                        .rounded(px(6.))
                        .bg(self.kit.c("canvas"))
                        .flex()
                        .justify_center()
                        .child(
                            img(preview.image.clone())
                                .object_fit(ObjectFit::Contain)
                                .size_full(),
                        ),
                )
                .child(self.note(preview.info.clone(), false));
            let dirs = slot.directions();
            let property = draft.entry["model"]["facing_property"].is_string();
            let (label, turn) = if property {
                ("Next state", Action::State)
            } else {
                ("Turn block", Action::Change(Edit::Turn))
            };
            viewer = viewer.child(
                row()
                    .child(button("Turn view", Action::Angle, true, false))
                    .child(button(label, turn, !property || dirs.len() > 1, false))
                    .child(dirs.get(slot.state).map(|f| f.name()).unwrap_or_default()),
            );
        }
        let mut fields = group();
        if let Some(form) = &slot.form {
            fields = fields.child(form.clone());
        }
        if let Some(revision) = draft.entry["model"]["revision"].as_u64() {
            fields = fields.child(self.note(format!("Revision {revision}"), false));
        }
        let warn = doc.entries.get(index).is_some_and(|base| {
            base["model"]["kind"] == "solid_v1" && base["model"] != draft.entry["model"]
        });
        let mut tools = group().child(
            row().children(
                [
                    ("Box", Preset::Box),
                    ("Corner", Preset::Corner),
                    ("Wedge", Preset::Wedge),
                    ("Hex post", Preset::Hex),
                ]
                .map(|(l, p)| button(l, Action::Change(Edit::Preset(p)), true, false)),
            ),
        );
        let points = draft.vertices();
        if let Some(point) = points.get(draft.selected) {
            let i = draft.selected;
            tools = tools
                .child(
                    row()
                        .child(heading(format!("Point {} of {}", i + 1, points.len())))
                        .child(button(
                            "Back",
                            Action::Box(i.saturating_sub(1)),
                            i > 0,
                            false,
                        ))
                        .child(button(
                            "Forward",
                            Action::Box(i + 1),
                            i + 1 < points.len(),
                            false,
                        )),
                )
                .child(
                    row()
                        .child(button(
                            "Bevel point",
                            Action::Change(Edit::Bevel),
                            points.len() < 8,
                            false,
                        ))
                        .child(button(
                            "Remove point",
                            Action::Change(Edit::RemoveVertex),
                            points.len() > 3,
                            false,
                        )),
                );
            let ys = &draft.entry["model"]["extrusion"]["y"];
            for (name, coord, axis, height) in [
                ("X", &point[0], 0, false),
                ("Z", &point[1], 1, false),
                ("Base", &ys[0], 0, true),
                ("Top", &ys[1], 1, true),
            ] {
                let v = coord.as_f64().unwrap_or_default();
                let adjust = |by| {
                    let edit = if height {
                        Edit::Height(axis, by)
                    } else {
                        Edit::Vertex(axis, by)
                    };
                    let n = v + f64::from(by) / if height { 8. } else { 16. };
                    button(
                        if by < 0 { "-" } else { "+" },
                        Action::Change(edit),
                        (0.0..=1.).contains(&n),
                        false,
                    )
                    .w(px(25.))
                    .px_0()
                };
                tools =
                    tools.child(
                        row()
                            .child(div().w(px(40.)).child(name))
                            .child(adjust(-1))
                            .child(div().w(px(76.)).text_center().child(
                                if (v * 16.).fract() == 0. {
                                    v.to_string()
                                } else {
                                    format!("{:.0}/4096", v * 4096.)
                                },
                            ))
                            .child(adjust(1)),
                    );
            }
            tools = tools.child(self.note(
                "Surface marks the selected point. Move it by 1/16 or adjust height by 1/8.",
                false,
            ));
        }
        let boxes = draft.boxes();
        if let Some(piece) = boxes.get(draft.selected) {
            let sub = draft.selected;
            tools = tools
                .child(
                    row()
                        .child(heading(format!("Box {} of {}", sub + 1, boxes.len())))
                        .child(button(
                            "Back",
                            Action::Box(sub.saturating_sub(1)),
                            sub > 0,
                            false,
                        ))
                        .child(button(
                            "Forward",
                            Action::Box(sub + 1),
                            sub + 1 < boxes.len(),
                            false,
                        )),
                )
                .child(
                    row()
                        .child(button(
                            "Add box",
                            Action::Change(Edit::Add),
                            boxes.len() < 8,
                            false,
                        ))
                        .child(button(
                            "Remove box",
                            Action::Change(Edit::Remove),
                            boxes.len() > 1,
                            false,
                        )),
                )
                .child(self.note("Lower and upper bounds in eighths", false));
            for (axis, letter) in ["X", "Y", "Z"].into_iter().enumerate() {
                let lo = (piece[0][axis].as_f64().unwrap_or(0.) * 8.) as i32;
                let hi = (piece[1][axis].as_f64().unwrap_or(1.) * 8.) as i32;
                let mut bounds = row().child(div().w(px(14.)).child(letter));
                for (end, n) in [lo, hi].into_iter().enumerate() {
                    let adjust = |by| {
                        button(
                            if by < 0 { "-" } else { "+" },
                            Action::Change(Edit::Resize(end, axis, by)),
                            (if end == 0 { 0..hi } else { lo + 1..9 }).contains(&(n + by)),
                            false,
                        )
                        .w(px(25.))
                        .px_0()
                    };
                    bounds = bounds.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(adjust(-1))
                            .child(div().w(px(14.)).text_center().child(n.to_string()))
                            .child(adjust(1)),
                    );
                }
                tools = tools.child(bounds);
            }
        }
        if !draft.entry["textures"].is_null() && draft.entry["model"]["kind"] == "solid_v1" {
            let surface = draft.entry["texture_projection"] == "surface";
            tools = tools.child(
                row()
                    .child(heading("Texture scale"))
                    .child(button(
                        "Grid",
                        Action::Change(Edit::SurfaceUv(false)),
                        true,
                        !surface,
                    ))
                    .child(button(
                        "Surface",
                        Action::Change(Edit::SurfaceUv(true)),
                        true,
                        surface,
                    )),
            );
        }
        if warn {
            let note = self.note(
                "Older saves need the original shape. Keep a copy or create a new block.",
                true,
            );
            if cols == 3 {
                fields = fields.child(note);
            } else {
                tools = tools.child(note);
            }
        }
        let row = div().flex().gap_2().items_start().w_full();
        let column = |col: Div| col.flex_1().min_w_0();
        match cols {
            3 => row
                .child(column(body.child(fields)))
                .child(column(viewer))
                .child(column(tools)),
            2 => row
                .child(column(body.child(viewer)))
                .child(column(fields.child(tools))),
            _ => body.child(viewer).child(fields).child(tools),
        }
    }
}
