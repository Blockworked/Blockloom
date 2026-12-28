//! Bind installed plugin schemas to the open project's records.
use super::{Page, Plugins, Request, frame, rows, text};
use blockstitch_gpui::property_form::{PropertyEvent, StitchPropertyForm};
use blockstitch_view::property_form::PropertyForm;
use gpui::{prelude::*, *};
use serde_json::{Value, json};

fn actor<'a>(state: &'a Value, id: &str) -> Option<&'a Value> {
    rows(&state["project"]["actors"])
        .iter()
        .find(|a| a["id"] == id)
}

fn qualified(record: &Value) -> String {
    format!("{}/{}", text(&record["plugin"]), text(&record["type_id"]))
}

pub(super) fn record<'a>(
    state: &'a Value,
    actor_id: Option<&str>,
    name: &str,
) -> Option<&'a Value> {
    if let Some(id) = actor_id {
        rows(&actor(state, id)?["components"])
            .iter()
            .filter(|c| c["component"] == "Plugin")
            .map(|c| &c["record"])
            .find(|r| qualified(r) == name)
    } else {
        rows(&state["project"]["plugin_resources"])
            .iter()
            .find(|r| qualified(r) == name)
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Target {
    actor: Option<String>,
    name: String,
    schema: u64,
    original: Option<Value>,
}

impl Target {
    fn from_type(state: &Value, ty: &Value) -> Result<Self, String> {
        let name = text(&ty["name"]).to_owned();
        let schema = ty["version"]
            .as_u64()
            .ok_or("Missing schema version. Refresh your plugins.")?;
        let actor = match text(&ty["kind"]) {
            "resource" => None,
            "component" => {
                let id = text(&state["selected_actor"]);
                actor(state, id).ok_or("Select an actor in Code first.")?;
                Some(id.to_owned())
            }
            _ => return Err("Unsupported plugin type. Update the plugin.".into()),
        };
        let original = record(state, actor.as_deref(), &name).cloned();
        if let Some(record) = &original
            && (record["schema_version"] != schema || !record["payload"].is_object())
        {
            return Err(format!(
                "Check the schema for {name} before editing. The saved data has been kept."
            ));
        }
        Ok(Self {
            actor,
            name,
            schema,
            original,
        })
    }
}

#[derive(Debug)]
pub(super) struct Change {
    target: Target,
    payload: Option<Value>,
}

impl Change {
    pub(super) fn current(&self, state: &Value) -> bool {
        let t = &self.target;
        let schema = rows(&state["plugins"]["types"]).iter().find(|ty| {
            ty["name"] == t.name
                && ty["kind"]
                    == if t.actor.is_some() {
                        "component"
                    } else {
                        "resource"
                    }
        });
        state["running"] != true
            && state["paused"] != true
            && schema.is_some_and(|s| s["version"] == t.schema)
            && t.actor
                .as_ref()
                .is_none_or(|id| state["selected_actor"] == *id && actor(state, id).is_some())
            && record(state, t.actor.as_deref(), &t.name) == t.original.as_ref()
    }
    pub(super) fn command(&self) -> (&'static str, Value) {
        let t = &self.target;
        match (&t.actor, &self.payload) {
            (None, Some(payload)) => (
                "set_plugin_resource",
                json!({"resource":t.name,"payload":payload}),
            ),
            (None, None) => ("remove_plugin_resource", json!({"resource":t.name})),
            (Some(id), Some(payload)) => (
                if t.original.is_none() {
                    "add_plugin_component"
                } else {
                    "set_plugin_component"
                },
                json!({"actorId":id,"component":t.name,"payload":payload}),
            ),
            (Some(id), None) => (
                "remove_actor_component",
                json!({"actorId":id,"name":t.name}),
            ),
        }
    }

    pub(super) fn message(&self) -> String {
        let action = match (&self.payload, &self.target.actor) {
            (Some(_), _) => "Saved",
            (None, Some(_)) => "Removed",
            (None, None) => "Reset",
        };
        format!(
            "{action} {}. Undo in the editor to restore the previous data.",
            self.target.name
        )
    }
}

pub(crate) fn choices(field: &mut Value, state: &Value, plugin: &str) {
    match text(&field["type"]) {
        "choice" => {
            let options = &state["plugins"]["choices"][plugin][text(&field["source"])];
            if !rows(options).is_empty() {
                let mut values = Vec::new();
                let mut labels = Vec::new();
                for entry in rows(options) {
                    if let Some(value) = entry.as_str().or_else(|| entry["value"].as_str()) {
                        values.push(value.to_owned());
                        labels.push(
                            entry["label"]
                                .as_str()
                                .filter(|s| !s.is_empty())
                                .unwrap_or(value)
                                .to_owned(),
                        );
                    }
                }
                if !values.is_empty() {
                    field["options"] = values.into();
                    field["labels"] = labels.into();
                }
            }
        }
        "actor" => {
            let mut ids = vec![Value::String(String::new())];
            let mut labels = vec!["Nothing".to_owned()];
            for actor in rows(&state["project"]["actors"]) {
                if let Some(id) = actor["id"].as_str().filter(|s| !s.is_empty()) {
                    ids.push(id.into());
                    labels.push(
                        actor["name"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .unwrap_or(id)
                            .to_owned(),
                    );
                }
            }
            field["options"] = ids.into();
            field["labels"] = labels.into();
        }
        _ => {}
    }
    // Nested schemas carry the same choice sources and actor bindings.
    for key in ["item", "inner"] {
        if let Some(inner) = field.get_mut(key) {
            choices(inner, state, plugin);
        }
    }
    for key in ["fields", "variants"] {
        if let Some(fields) = field.get_mut(key).and_then(Value::as_array_mut) {
            for inner in fields {
                choices(inner, state, plugin);
            }
        }
    }
}

fn property_form(state: &Value, ty: &Value, target: &Target) -> PropertyForm {
    let mut fields = rows(&ty["fields"]).to_vec();
    for field in &mut fields {
        let default = &ty["defaults"][text(&field["name"])];
        if field["default"].is_null() && !default.is_null() {
            field["default"] = default.clone();
        }
        choices(field, state, text(&ty["plugin"]));
    }
    let mut payload = ty["defaults"].as_object().cloned().unwrap_or_default();
    if let Some(existing) = target
        .original
        .as_ref()
        .and_then(|r| r["payload"].as_object())
    {
        payload.extend(existing.clone());
    }
    let mut form = PropertyForm::new(fields, payload.into());
    form.groups = rows(&ty["inspector"]["groups"]).to_vec();
    form
}

struct Card {
    name: String,
    target: Target,
    saved: Value,
    latest: Value,
    conflict: bool,
    view: Entity<StitchPropertyForm>,
    _edits: Subscription,
}

pub(super) struct Records {
    pub(super) width: f64,
    pub(super) focus: FocusHandle,
    cards: Vec<Card>,
    notes: Vec<String>,
    actor: String,
    open: Option<String>,
}

impl Records {
    pub(super) fn views(&self) -> impl Iterator<Item = &Entity<StitchPropertyForm>> {
        self.cards.iter().map(|card| &card.view)
    }

    pub(super) fn any_unsaved(&self, cx: &App) -> bool {
        self.cards
            .iter()
            .any(|card| card.view.read(cx).form.value != card.saved)
    }

    pub(super) fn unsaved_record(&self, owner: &str, cx: &App) -> Option<&str> {
        self.cards
            .iter()
            .find(|card| {
                card.target
                    .name
                    .split_once('/')
                    .is_some_and(|(plugin, _)| plugin == owner)
                    && card.view.read(cx).form.value != card.saved
            })
            .map(|card| card.target.name.as_str())
    }

    pub(super) fn resource(&self, name: &str) -> Option<(usize, Entity<StitchPropertyForm>, bool)> {
        self.cards
            .iter()
            .enumerate()
            .find(|(_, card)| card.target.actor.is_none() && card.target.name == name)
            .map(|(index, card)| (index, card.view.clone(), card.conflict))
    }

    pub(super) fn new(width: f64, cx: &App) -> Self {
        Self {
            width,
            focus: cx.focus_handle(),
            cards: vec![],
            notes: vec![],
            actor: String::new(),
            open: None,
        }
    }
}

impl Plugins {
    pub(super) fn load_data(&mut self, state: &Value, cx: &mut Context<Self>) {
        // Unwritten board edits go into their forms before the forms reload.
        self.flush_graphs(cx);
        if !matches!(self.page, Page::Data | Page::Panels) {
            return;
        }
        let solo_key = self.solo_key().cloned();
        let data = &mut self.records;
        // Keep other forms' unsaved edits through a save and across tabs.
        // Rebind only if the original record, actor or schema changed.
        data.notes.clear();
        data.actor = actor(state, text(&state["selected_actor"]))
            .map_or("", |a| text(&a["name"]))
            .into();
        if state["running"] == true || state["paused"] == true {
            data.notes.push("Stop the game to edit plugin data.".into());
            cx.notify();
            return;
        }
        let mut previous = std::mem::take(&mut data.cards);
        for ty in rows(&state["plugins"]["types"]) {
            if let Some(key) = &solo_key
                && (ty["kind"] != "resource" || !key.uses_resource(state, text(&ty["name"])))
            {
                continue;
            }
            if ty["kind"] == "component" && data.actor.is_empty() {
                continue;
            }
            let target = match Target::from_type(state, ty) {
                Ok(t) => t,
                Err(error) => {
                    data.notes.push(error);
                    continue;
                }
            };
            let mut form = property_form(state, ty, &target);
            let latest = form.value.clone();
            let mut saved = latest.clone();
            let mut conflict = false;
            if let Some(index) = previous.iter().position(|card| card.target == target) {
                let existing = previous.swap_remove(index);
                let draft = &existing.view.read(cx).form;
                if draft.fields == form.fields && draft.groups == form.groups {
                    data.cards.push(existing);
                    continue;
                }
                form.value = draft.value.clone();
                saved = existing.saved;
                conflict = existing.conflict;
            } else if let Some(index) = previous.iter().position(|card| {
                card.target.actor == target.actor
                    && card.target.name == target.name
                    && card.target.schema == target.schema
            }) {
                let existing = previous.swap_remove(index);
                let draft = &existing.view.read(cx).form;
                if draft.value != existing.saved && draft.value != latest {
                    form.value = draft.value.clone();
                    saved = existing.saved;
                    conflict = true;
                }
            }
            let view = cx.new(|_| {
                super::picker::form(&self.picker, self.kit.clone(), form, data.width - 28.)
            });
            let edits = cx.subscribe(&view, |this, source, event: &PropertyEvent, cx| {
                if !matches!(this.page, Page::Data | Page::Panels)
                    || !this.records.cards.iter().any(|card| card.view == source)
                {
                    return;
                }
                let PropertyEvent::Changed(after) = event;
                source.update(cx, |view, cx| {
                    view.form.value = after.clone();
                    cx.notify();
                });
            });
            data.cards.push(Card {
                name: format!(
                    "{}  /  {}",
                    text(&ty["displayName"]),
                    text(&ty["pluginName"])
                ),
                target,
                saved,
                latest,
                conflict,
                view,
                _edits: edits,
            });
        }
        if data.cards.is_empty()
            && data.notes.is_empty()
            && rows(&state["plugins"]["types"]).is_empty()
        {
            data.notes
                .push("No installed plugins declare editable components or resources.".into());
        }
        cx.notify();
    }

    pub(super) fn revert_data(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(card) = self.records.cards.get_mut(index) else {
            return;
        };
        let latest = card.latest.clone();
        card.saved = latest.clone();
        card.conflict = false;
        card.view.update(cx, |view, cx| {
            view.form.value = latest;
            cx.notify();
        });
        cx.notify();
    }

    pub(super) fn write_data(
        &mut self,
        index: usize,
        remove: bool,
        overwrite: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.flush_graphs(cx);
        let Some(card) = self.records.cards.get(index) else {
            return;
        };
        if card.conflict && !overwrite && !remove {
            return;
        }
        let page = self.page;
        let form = card.view.clone();
        self.records.focus.focus(window, cx);
        // A focused property commits on blur, before we read the full payload.
        let view = cx.entity().downgrade();
        window.on_next_frame(move |_, cx| {
            let _ = view.update(cx, |this, cx| {
                let Some(card) = this
                    .records
                    .cards
                    .get(index)
                    .filter(|card| this.page == page && card.view == form)
                else {
                    return;
                };
                if card.conflict && !overwrite && !remove {
                    return;
                }
                let payload = (!remove).then(|| form.read(cx).form.value.clone());
                let change = Change {
                    target: card.target.clone(),
                    payload,
                };
                if remove && change.target.original.is_none() {
                    return;
                }
                this.start(Request::Record(change), cx);
            });
        });
        cx.notify();
    }

    pub(super) fn data_view(&self, mut body: Div, cx: &Context<Self>) -> Div {
        let data = &self.records;
        let kit = &self.kit;
        body = body.track_focus(&data.focus);
        for note in &data.notes {
            body = body.child(self.note(note.clone(), true));
        }
        for component in [true, false] {
            let cards = data
                .cards
                .iter()
                .enumerate()
                .filter(|(_, c)| c.target.actor.is_some() == component);
            if cards.clone().next().is_none() {
                if component && data.actor.is_empty() {
                    body = body.child(self.note(
                        "Select an actor in Code to edit its plugin components.",
                        false,
                    ));
                }
                continue;
            }
            let title = if component {
                format!("Components on {}", data.actor)
            } else {
                "Project resources".into()
            };
            body = body.child(
                div()
                    .flex_none()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            );
            for (index, card) in cards {
                let expanded = data.open.as_ref() == Some(&card.target.name);
                let present = card.target.original.is_some();
                let mut line = div()
                    .id(("plugin-data", index))
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .w_full()
                    .p_2()
                    .bg(kit.c("panelRaised"))
                    .rounded(px(6.));
                let name = card.target.name.clone();
                let toggle = frame::button(
                    kit,
                    if expanded {
                        "Hide"
                    } else if !present {
                        "Create"
                    } else {
                        "Edit"
                    },
                    false,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.records.open = (!expanded).then(|| name.clone());
                    this.error.clear();
                    this.message.clear();
                    cx.notify();
                }));
                line = line.child(
                    div()
                        .flex()
                        .gap_2()
                        .items_center()
                        .child(div().flex_1().min_w_0().truncate().child(card.name.clone()))
                        .child(toggle),
                );
                if expanded {
                    line = line
                        .child(self.note(card.target.name.clone(), false))
                        .when(card.conflict, |line| {
                            line.child(self.note(
                                "Changed elsewhere while you had unsaved edits. Overwrite with your version or revert to latest.",
                                true,
                            ))
                        })
                        .child(card.view.clone());
                    let mut controls = div().flex().flex_wrap().items_center().gap_2();
                    if card.conflict {
                        controls = controls
                            .child(frame::button(kit, "Overwrite", true).on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.write_data(index, false, true, window, cx)
                                },
                            )))
                            .child(frame::button(kit, "Revert to latest", false).on_click(
                                cx.listener(move |this, _, _, cx| this.revert_data(index, cx)),
                            ));
                    } else {
                        controls = controls.child(
                            frame::button(
                                kit,
                                if present {
                                    "Save"
                                } else if component {
                                    "Add component"
                                } else {
                                    "Save resource"
                                },
                                true,
                            )
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.write_data(index, false, false, window, cx)
                                },
                            )),
                        );
                    }
                    if present {
                        controls = controls.child(
                            frame::button(
                                kit,
                                if component {
                                    "Remove"
                                } else {
                                    "Reset to defaults"
                                },
                                false,
                            )
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.write_data(index, true, true, window, cx)
                                },
                            )),
                        );
                    }
                    line = line.child(controls);
                }
                body = body.child(line);
            }
        }
        body
    }
}

#[cfg(test)]
mod tests {
    use super::{Change, Target, property_form, record};
    use crate::updates::Dirty;
    use blockloom_app::{AppHandle, Backend, Event};
    use serde_json::{Value, json};
    use std::{env, fs, path::Path, process::Command, time::Duration};

    #[test]
    fn forms_overlay_defaults_keep_unknown_fields_and_reject_changed_targets() {
        let ty = json!({
            "plugin":"test","name":"test/Icon","kind":"component","version":1,
            "defaults":{"tint":"#eeeeee","sprite":"star"},
            "fields":[
                {"name":"tint","type":"color"},
                {"name":"sprite","type":"choice","source":"sprites"},
                {"name":"owner","type":"actor"}
            ]
        });
        let mut state = json!({
            "project":{"actors":[{"id":"hero","components":[{"component":"Plugin","record":{
                "plugin":"test","type_id":"Icon","schema_version":1,
                "payload":{"tint":"#212121","future":true}
            }}]}]},
            "selected_actor":"hero",
            "plugins":{"types":[ty],"choices":{"test":{"sprites":["star","sun"]}}}
        });
        let target = Target::from_type(&state, &ty).unwrap();
        let form = property_form(&state, &ty, &target);
        assert_eq!(
            form.value,
            json!({"tint":"#212121","sprite":"star","future":true})
        );
        assert_eq!(form.fields[1]["options"], json!(["star", "sun"]));
        assert_eq!(form.fields[2]["options"], json!(["", "hero"]));
        let edit = Change {
            target,
            payload: Some(form.value),
        };
        assert!(edit.current(&state));
        state["selected_actor"] = json!("other");
        assert!(!edit.current(&state));
        assert!(Target::from_type(&state, &ty).is_err());
        state["selected_actor"] = json!("hero");
        state["plugins"]["types"][0]["version"] = json!(2);
        assert!(!edit.current(&state));
        assert!(Target::from_type(&state, &state["plugins"]["types"][0]).is_err());
    }

    #[test]
    fn declarative_component_and_resource_round_trip_with_undo() {
        const CHILD: &str = "BLOCKLOOM_GPUI_PLUGIN_DATA_TEST";
        if env::var_os(CHILD).is_none() {
            let root = tempfile::tempdir().unwrap();
            let status = Command::new(env::current_exe().unwrap())
                .args([
                    "--exact",
                    std::thread::current().name().unwrap(),
                    "--nocapture",
                ])
                .current_dir(root.path())
                .env(CHILD, "1")
                .env("HOME", root.path())
                .env("BLOCKLOOM_DATA_DIR", root.path().join("data"))
                .status()
                .unwrap();
            assert!(status.success());
            assert!(
                root.path()
                    .join("projects/Stats/project.blockloom")
                    .is_file()
            );
            return;
        }
        let root = env::current_dir().unwrap();
        assert_eq!(
            blockloom_core::project::data_dir(),
            root.join("data/blockloom")
        );
        // Request a full snapshot only at startup. Subsequent reads apply the
        // same incremental changes as the editor, including default resets.
        let (tx, rx) = std::sync::mpsc::channel();
        let backend = Backend::start(AppHandle::new(move |event| {
            if let Event::State(message) = event {
                let _ = tx.send(message);
            }
        }));
        backend.save_when_idle(Duration::from_secs(30));
        let initial = serde_json::from_str::<Value>(&backend.frontend_state().unwrap()).unwrap();
        let window = std::cell::RefCell::new(initial["full"].clone());
        let state = || {
            let mut snapshot = window.borrow_mut();
            for message in rx.try_iter() {
                Dirty::default().apply(&mut snapshot, serde_json::from_str(&message).unwrap());
            }
            snapshot.clone()
        };
        let run = |name: &str, args: Value| backend.dispatch(name, args).unwrap();
        run(
            "create_project",
            json!({"name":"Stats","mode":"TwoD","location":root.join("projects")}),
        );
        run("add_actor", json!({"name":"Hero","shape":"Circle"}));
        let project = root.join("projects/Stats");
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../plugins/examples/com.example.health");
        let dir = project.join("health");
        fs::create_dir_all(dir.join("schemas")).unwrap();
        for file in ["plugin.json", "schemas/health.json"] {
            fs::copy(fixture.join(file), dir.join(file)).unwrap();
        }
        let schema_file = dir.join("schemas/health.json");
        let mut schema: Value = serde_json::from_slice(&fs::read(&schema_file).unwrap()).unwrap();
        schema["resources"][0]["fields"]
            .as_array_mut()
            .unwrap()
            .push(json!({
                "name":"icon","type":"asset","kind":"image","default":""
            }));
        schema["panels"] = json!([{
            "name":"settings", "title":"Difficulty", "items":[
                {"kind":"text", "text":"Choose the damage scale."},
                {"kind":"resource", "resource":"Difficulty"},
                {"kind":"command", "command":"set_difficulty","label":"Adjust difficulty"}
            ]
        }]);
        fs::write(schema_file, serde_json::to_vec(&schema).unwrap()).unwrap();
        run("plugin_seal", json!({"path":dir}));
        run(
            "plugin_install",
            json!({"id":"com.example.health","source":"path:health","dryRun":false}),
        );
        let listing = run("plugin_list", json!({}));
        let schema = |kind: &str| {
            listing["types"]
                .as_array()
                .unwrap()
                .iter()
                .find(|t| t["kind"] == kind)
                .unwrap()
        };
        let component = schema("component");
        let resource = schema("resource");
        let target = |ty: &Value| Target::from_type(&state(), ty).unwrap();
        let apply = |t: Target, payload: Option<Value>| {
            let change = Change { target: t, payload };
            assert!(change.current(&state()));
            let (name, args) = change.command();
            run(name, args);
            assert!(!change.current(&state()));
        };
        let t = target(component);
        let id = t.actor.clone().unwrap();
        let mut content = property_form(&state(), component, &t).value;
        assert_eq!(content["hp"], 100);
        content["hp"] = json!(70);
        apply(t, Some(content.clone()));
        let hp = || {
            record(&state(), Some(&id), "com.example.health/Health").unwrap()["payload"]["hp"]
                .clone()
        };
        assert_eq!(hp(), 70);
        content["hp"] = json!(85);
        apply(target(component), Some(content));
        assert_eq!(hp(), 85);
        run("undo", json!({}));
        assert_eq!(hp(), 70);
        run("redo", json!({}));
        assert_eq!(hp(), 85);
        let definition = &listing["panels"][0];
        assert_eq!(definition["panel"]["title"], "Difficulty");
        let command = crate::plugins::Request::Panel(crate::plugins::panels::Call::new(
            definition,
            2,
            json!({"damage_scale":2.5}),
        ));
        assert!(command.current(&state()));
        let (name, args) = command.command();
        assert_eq!(name, "plugin_call");
        assert_eq!(args["command"], "com.example.health/set_difficulty");
        run(name, args);
        assert_eq!(
            target(resource).original.unwrap()["payload"]["damage_scale"],
            2.5
        );
        run("undo", json!({}));
        assert!(target(resource).original.is_none());
        // Dropping an asset into a resource edits the draft. Save sends its relative path.
        use blockstitch_view::property_form::{Input, Step, Target as FieldTarget, What};
        let path = "assets/hero.png";
        fs::create_dir_all(project.join("assets")).unwrap();
        fs::write(
            project.join(path),
            include_bytes!("../../../res/icons/blockloom.png"),
        )
        .unwrap();
        let entry = crate::assets::references::files(&project, "image")
            .unwrap()
            .into_iter()
            .find(|entry| entry.path == path)
            .unwrap();
        let initial = target(resource);
        let mut form = property_form(&state(), resource, &initial);
        let icon = form
            .fields
            .iter()
            .find(|f| f["name"] == "icon")
            .unwrap()
            .clone();
        let field = FieldTarget {
            steps: vec![Step::Field(icon.clone())],
            field: icon,
            value: json!(""),
            what: What::Host,
        };
        form.value["damage_scale"] = json!(1.5);
        let dropped = form
            .input(&field, Input::Edited(entry.path.into()))
            .unwrap();
        assert!(target(resource).original.is_none());
        apply(initial, Some(dropped));
        let saved_icon = || target(resource).original.unwrap()["payload"]["icon"].clone();
        assert_eq!(saved_icon(), path);
        run("undo", json!({}));
        assert!(target(resource).original.is_none());
        run("redo", json!({}));
        assert_eq!(saved_icon(), path);
        run("save_project", json!({}));
        run("close_project", json!({}));
        run("open_project", json!({"path":project}));
        assert_eq!(saved_icon(), path);
        assert_eq!(hp(), 85);
        assert_eq!(
            target(resource).original.unwrap()["payload"]["damage_scale"],
            1.5
        );
        apply(target(resource), None);
        assert!(target(resource).original.is_none());
        assert_eq!(
            property_form(&state(), resource, &target(resource)).value["damage_scale"].as_f64(),
            Some(1.)
        );
        apply(target(resource), Some(json!({"damage_scale":1.5})));
        assert_eq!(
            target(resource).original.unwrap()["payload"]["damage_scale"],
            1.5
        );
        run("select_actor", json!({"actorId":id}));
        apply(target(component), None);
        assert!(target(component).original.is_none());
        run("undo", json!({}));
        assert_eq!(hp(), 85);
    }
}
