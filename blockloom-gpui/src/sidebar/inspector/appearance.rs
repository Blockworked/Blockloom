//! The actor's Look, sprite effects and animation player.
mod body;
mod edit;

use super::{Command, Inspector};
use blockloom_app::Backend;
use serde_json::{Value, json};

pub(super) fn selected(state: &Value) -> Option<(Value, &[Value])> {
    if state["running"] == true {
        return None;
    }
    let id = state["selected_actor"].as_str()?;
    let project = &state["project"];
    let actor = project["actors"]
        .as_array()?
        .iter()
        .find(|a| a["id"] == id)?;
    let mut scope =
        json!({"actorId":id, "folder":state["project_path"],"scene":project["active_scene"]});
    if crate::sidebar::checkpoint_scene(state) {
        scope["checkpointScene"] = true.into();
    }
    Some((scope, actor["components"].as_array()?))
}

fn component<'a>(parts: &'a [Value], name: &str) -> Option<&'a Value> {
    let field = match name {
        "Look" => "visual",
        "Sprite" => "sprite",
        "Animation" => "animation",
        _ => return None,
    };
    parts.iter().find(|c| c["component"] == name)?.get(field)
}

fn command(scope: &Value, name: &str, key: &str, value: &Value) -> Command {
    (
        "_gpui_appearance",
        json!({"scope":scope,"name":name,"key":key,"value":value}),
    )
}

impl Inspector {
    // Work on the latest component, even when the next edit precedes the previous reply.
    pub(crate) fn edit_appearance(backend: &Backend, args: Value) -> Result<(), String> {
        let state = backend.dispatch("get_state", json!({}))?;
        let (scope, parts) = selected(&state)
            .filter(|(s, _)| *s == args["scope"])
            .ok_or("The actor changed: select it and stop playback before editing")?;
        let id = &scope["actorId"];
        let name = args["name"].as_str().unwrap_or_default();
        let key = args["key"].as_str().unwrap_or_default();
        if !matches!(name, "Look" | "Sprite" | "Animation") {
            return Err("Unknown component: choose Look, Sprite or Animation".into());
        }
        match key {
            "add" => backend.dispatch("add_component", json!({"actorId":id,"type":name}))?,
            "remove" => {
                backend.dispatch("remove_actor_component", json!({"actorId":id,"name":name}))?
            }
            "from_model" => backend.dispatch("animate_from_model", json!({"actorId":id}))?,
            "name_parts" => {
                let found = backend.dispatch("name_body_parts", json!({"actorId":id}))?;
                if found["named"] == 0 {
                    return Err(
                        "No more body parts to find: pick the rest from the model's bones".into(),
                    );
                }
                found
            }
            _ => {
                let before =
                    component(parts, name).ok_or("Component removed: add it before editing")?;
                let next = edit::patch(name, before, key, &args["value"])?;
                if *before == next {
                    return Ok(());
                }
                let field = if name == "Look" {
                    "visual".into()
                } else {
                    name.to_lowercase()
                };
                backend.dispatch(
                    "set_actor_component",
                    json!({"actorId":id,"name":name,"separateUndo":true,
                    "component":{"component":name,(field):next}}),
                )?
            }
        };
        Ok(())
    }
}

mod form;
mod gait;
mod preview;
mod transitions;

use blockstitch_gpui::property_form::{PropertyEvent, StitchPropertyForm};
use gpui::{prelude::*, *};
use std::path::Path;

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Look,
    Sprite,
    Clips,
    States,
    Body,
}

impl Tab {
    fn name(self) -> &'static str {
        match self {
            Self::Look => "Look",
            Self::Sprite => "Sprite",
            Self::Clips | Self::States | Self::Body => "Animation",
        }
    }
    fn list(self) -> &'static str {
        if self == Self::States {
            "states"
        } else {
            "clips"
        }
    }
}

pub(super) struct Panel {
    kit: std::rc::Rc<super::Kit>,
    scope: Value,
    parts: Value,
    gait_warnings: Vec<usize>,
    terrain: bool,
    active: Option<Tab>,
    index: usize,
    picture: Option<Entity<preview::Picture>>,
    overlay: preview::collider::Overlay,
    bones: body::Bones,
    problems: Vec<String>,
    form: Entity<StitchPropertyForm>,
    _edited: Subscription,
}

impl Panel {
    pub(super) fn set_width(&self, width: f64, cx: &mut Context<Inspector>) {
        self.form.update(cx, |f, cx| {
            f.width = width;
            cx.notify();
        });
    }

    fn source(&self) -> &Value {
        &self.parts[self.active.unwrap_or(Tab::Look).name()]
    }

    fn refresh(&mut self, three: bool, cx: &mut Context<Inspector>) {
        if let Some(tab) = self.active {
            let count = self.source()[tab.list()].as_array().map_or(0, Vec::len);
            self.index = self.index.min(count.saturating_sub(1));
            let next = if self.scope["checkpointScene"] == true {
                form::checkpoint_shape(self.source())
            } else if tab == Tab::Body {
                let folder = self.scope["folder"].as_str().unwrap_or_default();
                let model = self.bones.of(folder, &self.parts["Look"]);
                self.problems = body::problems(model.as_deref(), self.source());
                let bones = model.iter().flat_map(|model| &model.bones);
                let mut names: Vec<_> = bones.map(|bone| bone.name.clone()).collect();
                names.retain(|name| !name.is_empty());
                form::body(self.source(), &names)
            } else {
                form::build(tab, self.source(), self.index, three)
            };
            self.form.update(cx, |form, cx| {
                form.form.fields = next.fields;
                form.form.value = next.value;
                cx.notify();
            });
        }
        self.overlay = self.preview_overlay(cx);
        self.refresh_preview(cx);
        cx.notify();
    }

    fn change(&mut self, next: &Value, three: bool, cx: &mut Context<Inspector>) {
        let Some(tab) = self.active else { return };
        let Some((key, value)) = next.as_object().and_then(|fields| {
            fields
                .iter()
                .find(|(k, v)| self.form.read(cx).form.value[*k] != **v)
        }) else {
            return;
        };
        if key == "select" {
            if let Some(i) = self.source()[tab.list()]
                .as_array()
                .and_then(|a| a.iter().position(|v| v["name"] == *value))
            {
                self.index = i;
                self.refresh(three, cx);
            }
            return;
        }
        // Enter can immediately be followed by blur. Keep the committed value visible.
        match edit::patch(tab.name(), self.source(), key, value) {
            Ok(updated) => {
                if updated != *self.source() {
                    self.parts[tab.name()] = updated;
                    cx.emit(command(&self.scope, tab.name(), key, value));
                }
            }
            Err(message) => cx.emit(("push_log", json!({"kind":"error","text":message}))),
        }
        self.refresh(three, cx);
    }
}

impl Panel {
    /// The actor, if it is a terrain.
    pub(super) fn terrain_actor(&self) -> Option<Value> {
        self.terrain.then(|| self.scope["actorId"].clone())
    }
}

impl Inspector {
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn reload_art(&mut self, cx: &mut Context<Self>) {
        if let Some(panel) = &mut self.appearance {
            panel.picture = None;
            panel.refresh_preview(cx);
            cx.notify();
        }
    }

    pub(super) fn sync_appearance(&mut self, state: &Value, cx: &mut Context<Self>) {
        let Some((scope, components)) = selected(state) else {
            if self.appearance.take().is_some() {
                cx.notify();
            }
            return;
        };
        let overlay = preview::collider::Overlay::read(components, self.three_d);
        let terrain = components.iter().any(|part| part["component"] == "Terrain");
        let names = ["Look", "Sprite", "Animation"];
        let gait_warnings = component(components, "Animation")
            .map(|animation| gait::overlaps(state, animation))
            .unwrap_or_default();
        if let Some(panel) = self.appearance.as_mut().filter(|p| {
            p.scope == scope && p.terrain == terrain && p.gait_warnings == gait_warnings
        }) && names.iter().all(|&name| match component(components, name) {
            Some(raw) if raw["shape"] == "Tilemap" => panel.parts[name]["shape"] == "Tilemap",
            raw => raw == panel.parts.get(name),
        }) {
            if panel.overlay.sync(overlay) && panel.active == Some(Tab::Clips) {
                panel.refresh_preview(cx);
            }
            return;
        }
        let mut parts = json!({});
        for name in names {
            if let Some(raw) = component(components, name) {
                // Tile data can be large. Only the shape selector belongs here.
                parts[name] = if raw["shape"] == "Tilemap" {
                    json!({"shape":"Tilemap"})
                } else {
                    raw.clone()
                };
            }
        }
        if let Some(panel) = self.appearance.as_mut().filter(|p| p.scope == scope) {
            panel.parts = parts;
            panel.gait_warnings = gait_warnings;
            panel.terrain = terrain;
            panel.overlay.sync(overlay);
            panel.refresh(self.three_d, cx);
            return;
        }
        let form_width = (self.width - 24.).max(176.);
        let Some(components) = &self.components else {
            return;
        };
        let form = cx.new(|_| {
            crate::plugins::picker::form(
                &components.picker,
                self.kit.clone(),
                if scope["checkpointScene"] == true {
                    form::checkpoint_shape(&parts["Look"])
                } else {
                    form::build(Tab::Look, &parts["Look"], 0, self.three_d)
                },
                form_width,
            )
        });
        let edited = cx.subscribe(&form, |this, form, event: &PropertyEvent, cx| {
            if let Some(panel) = this.appearance.as_mut().filter(|p| p.form == form) {
                let PropertyEvent::Changed(next) = event;
                panel.change(next, this.three_d, cx);
            }
        });
        self.appearance = Some(Panel {
            kit: self.kit.clone(),
            scope,
            parts,
            gait_warnings,
            terrain,
            active: Some(Tab::Look),
            index: 0,
            picture: None,
            overlay,
            bones: Default::default(),
            problems: vec![],
            form,
            _edited: edited,
        });
        cx.notify();
    }

    pub(super) fn show_shape(&mut self, cx: &mut Context<Self>) {
        self.open_appearance(Some(Tab::Look), cx);
        self.reveal_section("appearance");
    }

    pub(super) fn show_animation(&mut self, cx: &mut Context<Self>) {
        self.open_appearance(Some(Tab::Clips), cx);
        self.reveal_section("appearance");
    }

    fn open_appearance(&mut self, tab: Option<Tab>, cx: &mut Context<Self>) {
        if let Some(panel) = self.appearance.as_mut() {
            panel.active = tab;
            panel.index = 0;
            panel.refresh(self.three_d, cx);
        }
    }

    fn choose_art(&self, key: String, cx: &mut Context<Self>) {
        let Some(panel) = &self.appearance else {
            return;
        };
        let Some(tab) = panel.active else { return };
        let scope = panel.scope.clone();
        let index = panel.index;
        let multiple = key.ends_with("/frames");
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple,
            prompt: Some("Choose a project asset".into()),
        });
        cx.spawn(async move |entity, cx| {
            let result = paths
                .await
                .map_err(|e| e.to_string())
                .and_then(|v| v.map_err(|e| e.to_string()));
            let _ = entity.update(cx, |this, cx| {
                let Some(p) = this
                    .appearance
                    .as_ref()
                    .filter(|p| p.scope == scope && p.active == Some(tab) && p.index == index)
                else {
                    return;
                };
                let picked = result.and_then(|paths| {
                    let Some(paths) = paths else { return Ok(None) };
                    let folder = scope["folder"].as_str().unwrap_or_default();
                    let mut files = vec![];
                    for path in paths {
                        let path = path
                            .strip_prefix(folder)
                            .ok()
                            .and_then(Path::to_str)
                            .ok_or("File outside project: import it in Assets first")?
                            .replace('\\', "/");
                        if multiple && path.contains(',') {
                            return Err(
                                "Comma in file name: rename it before choosing frames".into()
                            );
                        }
                        files.push(path);
                    }
                    Ok(Some(files.join(", ")))
                });
                match picked {
                    Ok(Some(paths)) => cx.emit(command(&p.scope, tab.name(), &key, &json!(paths))),
                    Ok(None) => {}
                    Err(message) => cx.emit(("push_log", json!({"kind":"error","text":message}))),
                }
            });
        })
        .detach();
    }

    pub(super) fn showing_shape(&self) -> bool {
        self.appearance
            .as_ref()
            .is_none_or(|panel| panel.active == Some(Tab::Look))
    }

    pub(super) fn appearance_controls(
        &self,
        mut body: Stateful<Div>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let Some(p) = &self.appearance else {
            return body;
        };
        let open = p.active.is_some();
        body = body.child(
            self.section("appearance", "Appearance", "palette", open)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.open_appearance((!open).then_some(Tab::Look), cx)
                })),
        );
        let Some(tab) = p.active else { return body };
        if p.scope["checkpointScene"] == true {
            return body.child(div().flex_none().child(p.form.clone()));
        }
        let kit = &self.kit;
        let button = |label| {
            crate::frame::button(kit, label, false)
                .h(px(27.))
                .px_1()
                .text_size(px(12.))
        };
        let mut tabs = div().flex().flex_none().gap_1();
        for (section, label) in [
            (Tab::Look, "Shape"),
            (Tab::Sprite, "Effects"),
            (Tab::Clips, "Clips"),
            (Tab::States, "States"),
            (Tab::Body, "Body"),
        ] {
            // Effects are for sprites and bodies for models.
            let other = if self.three_d { Tab::Sprite } else { Tab::Body };
            if section == other {
                continue;
            }
            tabs = tabs.child(
                button(label)
                    .flex_1()
                    .min_w_0()
                    .when(section == tab, |s| {
                        s.bg(kit.c("hover"))
                            .border_color(kit.c("textDim"))
                            .text_color(kit.c("text"))
                    })
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.open_appearance(Some(section), cx)),
                    ),
            );
        }
        body = body.child(tabs);
        let action = |label, key: &'static str| {
            let cmd = command(&p.scope, tab.name(), key, &json!(p.index));
            let adding = matches!(key, "add_clip" | "add_state");
            button(label).on_click(cx.listener(move |this, _, _, cx| {
                if adding && let Some(panel) = &mut this.appearance {
                    panel.index = panel.source()[tab.list()].as_array().map_or(0, Vec::len);
                }
                cx.emit(cmd.clone());
            }))
        };
        let choose = |label, key: String| {
            button(label)
                .on_click(cx.listener(move |this, _, _, cx| this.choose_art(key.clone(), cx)))
        };
        let source = p.source();
        if p.parts["Look"]["shape"] == "Model" && tab == Tab::Clips {
            body = body.child(action("Read clips from model", "from_model"));
        }
        if tab == Tab::Body {
            if p.parts["Look"]["shape"] == "Model" {
                body = body.child(action("Find body parts", "name_parts"));
            } else {
                body = body.child(
                    div()
                        .flex_none()
                        .text_color(kit.c("textDim"))
                        .child("Only a model has a body: choose Model under Shape first."),
                );
            }
        }
        if source.is_null() {
            let label = match tab {
                Tab::Look => "Add a shape",
                Tab::Sprite => "Add sprite effects",
                _ => "Add Animation",
            };
            return body.child(action(label, "add"));
        }
        let row = || div().flex().flex_none().gap_1().flex_wrap();
        let hint = |text: &'static str| div().flex_none().text_color(kit.c("textDim")).child(text);
        match tab {
            Tab::Look if source["path"].is_string() => {
                body = body.child(choose(
                    if self.three_d {
                        "Choose model"
                    } else {
                        "Choose image"
                    },
                    "/path".into(),
                ));
            }
            Tab::Sprite => {
                body = body.child(
                    row()
                        .child(choose("Palette", "/palette".into()))
                        .when(source["stack"].is_object(), |s| {
                            s.child(choose("Slices", "/stack/image".into()))
                        }),
                );
            }
            Tab::Clips | Tab::States => {
                let clips = tab == Tab::Clips;
                let item = &source[tab.list()][p.index];
                let mut buttons = row().child(if clips {
                    action("Add clip", "add_clip")
                } else {
                    action("Add state", "add_state")
                });
                if !item.is_null() {
                    buttons = buttons.child(if clips {
                        action("Remove clip", "delete_clip")
                    } else {
                        action("Remove state", "delete_state")
                    });
                }
                body = body.child(buttons);
                if clips && !self.three_d && !item.is_null() {
                    let pickers = row()
                        .child(choose("Sheet", format!("/clips/{}/sheet", p.index)))
                        .when(item["sheet"].is_null(), |s| {
                            s.child(choose("Frames", format!("/clips/{}/frames", p.index)))
                        });
                    body = body.child(pickers).child(hint(
                        "Use commas between paths and times. Enter markers as 2:step, 5:step.",
                    ));
                } else if !clips && !item.is_null() {
                    body = body.child(hint("Separate transitions with semicolons. Try idle on end or run if speed > 2."));
                    if self.three_d && gait::can_add(item) {
                        body = body.child(choose("Add footstep", format!("gait/{}/add", p.index)));
                    }
                    if item["blend"]["gait_sounds"]
                        .as_array()
                        .is_some_and(|v| !v.is_empty())
                    {
                        body = body.child(hint("Phase runs from 0 to just below 1. Check each speed. Clear a file to remove a step."));
                        if p.gait_warnings.contains(&p.index) {
                            body = body.child(hint("A marker also plays this file. Remove one sound to avoid doubled steps."));
                        }
                    }
                }
            }
            Tab::Body => {
                body = body.children(p.problems.iter().cloned().map(|problem| {
                    div()
                        .flex_none()
                        .text_color(kit.c("warning"))
                        .child(problem)
                }));
                body = body.child(hint(
                    "Name each part once. Looking, holding, planted feet, layers and ragdolls all go by these names.",
                ));
            }
            _ => {}
        }
        body = body
            .children(p.picture.clone())
            .child(div().flex_none().child(p.form.clone()));
        if tab == Tab::Look
            && !p.terrain
            && matches!(
                (self.three_d, source["shape"].as_str()),
                (false, Some("Rect" | "Circle"))
                    | (true, Some("Cuboid" | "Sphere" | "Capsule" | "Plane"))
            )
        {
            let label = if self.three_d {
                "Build model for actor"
            } else {
                "Draw for actor"
            };
            let args = json!({"scope":p.scope, "model":self.three_d, "originalVisual":source});
            body = body.child(button(label).on_click(cx.listener(move |_, _, _, cx| {
                cx.emit(("_gpui_edit_art", args.clone()));
            })));
        }
        if tab == Tab::Sprite {
            body = body.child(action("Remove sprite effects", "remove"));
        }
        body.child(
            div()
                .flex_none()
                .border_t_1()
                .border_color(kit.c("borderSoft")),
        )
    }
}

#[cfg(test)]
mod tests;
