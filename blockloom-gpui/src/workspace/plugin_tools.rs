//! Editor preferences for a plugin's scene tools and overlays. The runtime
//! performs the casts and sends hits back through the normal editor commands.
use super::{Editor, Panels, Tool};
use crate::plugins::picker;
use blockloom_protocol::{PluginOverlayView, PluginToolView};
use blockstitch_gpui::list_scroll::ListScroll;
use blockstitch_gpui::property_form::{PropertyEvent, StitchPropertyForm};
use blockstitch_view::property_form::PropertyForm;
use gpui::{prelude::*, *};
use serde_json::{Value, json};
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct PluginTools {
    tools: Vec<Value>,
    layers: Vec<Value>,
    selected: Option<usize>,
    options: HashMap<String, Value>,
    toggles: HashMap<String, bool>,
    editor: Option<Options>,
}

struct Tip(std::rc::Rc<blockstitch_gpui::controls::Kit>, String);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .bg(self.0.c("panelRaised"))
            .text_color(self.0.c("text"))
            .max_w(px(320.))
            .px_2()
            .py_1()
            .text_size(px(12.))
            .border_1()
            .border_color(self.0.c("border"))
            .rounded(px(6.))
            .child(self.1.clone())
    }
}

struct Options {
    key: String,
    form: Entity<StitchPropertyForm>,
    picker: Entity<picker::Picker>,
    focus: FocusHandle,
    dark: bool,
    _sub: Subscription,
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn rows(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn key(entry: &Value) -> String {
    let name = entry["tool"]["name"]
        .as_str()
        .unwrap_or_else(|| text(&entry["name"]));
    format!("{}/{name}", text(&entry["plugin"]))
}

fn declarations(state: &Value) -> (&[Value], &[Value]) {
    if state["project"]["world"]["mode"] != "ThreeD" {
        return (&[], &[]);
    }
    let plugins = &state["plugins"];
    (
        rows(&plugins["tools"]),
        rows(&plugins["surfaces"]["overlays"]),
    )
}

impl PluginTools {
    fn sync(&mut self, state: &Value) -> bool {
        let (tools, layers) = declarations(state);
        if self.tools == tools && self.layers == layers {
            return false;
        }
        let selected = self
            .selected
            .and_then(|i| self.tools.get(i))
            .and_then(|old| tools.iter().position(|t| t == old));
        // Drop values if an update changed the schema or removed its owner.
        self.options.retain(|name, _| {
            tools
                .iter()
                .any(|t| key(t) == *name && self.tools.contains(t))
        });
        self.toggles
            .retain(|name, _| layers.iter().any(|o| key(o) == *name));
        self.selected = selected;
        self.tools = tools.to_vec();
        self.layers = layers.to_vec();
        self.editor = None;
        true
    }

    fn enabled(&self, layer: &Value) -> bool {
        self.toggles
            .get(&key(layer))
            .copied()
            .unwrap_or(layer["defaultOn"] == true)
    }

    pub(super) fn overlays(&self) -> Vec<PluginOverlayView> {
        self.layers
            .iter()
            .filter(|layer| self.enabled(layer))
            .map(|layer| PluginOverlayView {
                plugin: text(&layer["plugin"]).into(),
                overlay: text(&layer["name"]).into(),
                interval_ms: layer["intervalMs"]
                    .as_u64()
                    .unwrap_or(250)
                    .clamp(50, 10_000) as u32,
            })
            .collect()
    }

    pub(super) fn view(&self) -> Option<PluginToolView> {
        let entry = self.tools.get(self.selected?)?;
        let tool = &entry["tool"];
        let values = self.options.get(&key(entry));
        let mut options = json!({});
        for field in rows(&tool["options"]) {
            let name = field["name"].as_str()?;
            if let Some(value) = values
                .and_then(|opts| opts.get(name))
                .filter(|v| !v.is_null())
                .or_else(|| field.get("default"))
            {
                options[name] = value.clone();
            }
        }
        Some(PluginToolView {
            plugin: entry["plugin"].as_str()?.into(),
            tool: tool["name"].as_str()?.into(),
            cast: tool["cast"].as_str()?.into(),
            reach: tool["reach"].as_f64().unwrap_or(64.),
            outline: text(&tool["outline"]).into(),
            drag: tool["drag"] == true,
            options,
        })
    }
}

impl Editor {
    pub(super) fn has_scene_plugins(&self) -> bool {
        let (tools, layers) = declarations(&self.state);
        !tools.is_empty() || !layers.is_empty()
    }

    pub(crate) fn editing_plugin_options(&self, window: &Window, cx: &App) -> bool {
        self.workspace
            .scene
            .plugins
            .editor
            .as_ref()
            .is_some_and(|editor| editor.focus.contains_focused(window, cx))
    }

    pub(super) fn sync_plugin_tools(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.workspace.scene.plugins.sync(&self.state) {
            if self.workspace.scene.tool == Tool::Plugin && !self.has_scene_plugins() {
                self.workspace.scene.tool = Tool::Move;
            }
            self.apply_scene(cx);
        }
        if self.workspace.scene.tool != Tool::Plugin
            || self.workspace.scene.camera
            || !self.workspace.game_shown()
            || self.state["running"] == true
        {
            return;
        }
        let width = Panels::new(
            f64::from(window.viewport_size().width) - 2. * crate::frame::inset(window),
            &self.workspace,
            &self.actor_width,
            &self.palette_width,
        )
        .game;
        let width = (width - 28.).clamp(180., 640.);
        let tools = &mut self.workspace.scene.plugins;
        let Some(i) = tools.selected else { return };
        let entry = &tools.tools[i];
        let id = key(entry);
        let mut fields = rows(&entry["tool"]["options"]).to_vec();
        if fields.is_empty() {
            tools.editor = None;
            return;
        }
        for field in &mut fields {
            crate::plugins::plugin_choices(field, &self.state, text(&entry["plugin"]));
        }
        if let Some(old) = &tools.editor
            && old.key == id
            && old.dark == self.kit.dark
            && old.form.read(cx).form.fields == fields
        {
            if old.form.read(cx).width != width {
                old.form.update(cx, |view, cx| {
                    view.width = width;
                    cx.notify();
                });
            }
            return;
        }
        let Some(view) = tools.view() else { return };
        let form = PropertyForm::new(fields, view.options);
        let picker = cx.new(|_| picker::Picker::new(self.kit.clone(), &self.state));
        let form = cx.new(|_| picker::form(&picker, self.kit.clone(), form, width));
        let sub = cx.subscribe(&form, |this, form, event: &PropertyEvent, cx| {
            let tools = &mut this.workspace.scene.plugins;
            let Some(editor) = tools.editor.as_ref().filter(|e| e.form == form) else {
                return;
            };
            let PropertyEvent::Changed(values) = event;
            tools.options.insert(editor.key.clone(), values.clone());
            form.update(cx, |view, cx| {
                view.form.value = values.clone();
                cx.notify();
            });
            this.apply_scene(cx);
        });
        tools.editor = Some(Options {
            key: id,
            form,
            picker,
            focus: cx.focus_handle(),
            dark: self.kit.dark,
            _sub: sub,
        });
    }

    pub(super) fn plugin_tools_bar(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let tools = &self.workspace.scene.plugins;
        let kit = &self.kit;
        let hover = kit.c("hover");
        let mut bar = div()
            .w_full()
            .flex_none()
            .flex()
            .flex_col()
            .gap_1()
            .px_2()
            .py_1()
            .bg(kit.c("panel"))
            .text_size(px(12.))
            .border_b_1()
            .border_color(kit.c("borderSoft"));
        let mut row = div()
            .id("scene-plugin-tabs")
            .w_full()
            .flex()
            .items_center()
            .gap_1()
            .overflow_x_scroll();
        for (overlay, list) in [(false, &tools.tools), (true, &tools.layers)] {
            if list.is_empty() {
                continue;
            }
            row = row.child(
                div()
                    .flex_none()
                    .text_color(kit.c("textDim"))
                    .px_1()
                    .child(if overlay { "Overlays" } else { "Tools" }),
            );
            for (i, entry) in list.iter().enumerate() {
                let schema = if overlay { entry } else { &entry["tool"] };
                let title = text(&schema["title"]).to_owned();
                let selected = if overlay {
                    tools.enabled(entry)
                } else {
                    tools.selected == Some(i)
                };
                let identity = key(entry);
                let tip = format!(
                    "{} / {}  {}",
                    title,
                    text(&entry["plugin"]),
                    text(&schema["description"])
                );
                let theme = kit.clone();
                row = row.child(
                    div()
                        .id((
                            if overlay {
                                "scene-overlay"
                            } else {
                                "scene-tool"
                            },
                            i,
                        ))
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap_1()
                        .rounded(px(5.))
                        .px_2()
                        .h(px(28.))
                        .role(Role::Button)
                        .aria_label(tip.clone())
                        .tooltip(move |_, cx| cx.new(|_| Tip(theme.clone(), tip.clone())).into())
                        .tab_index(0)
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover))
                        .when(selected, |s| {
                            s.bg(kit.c("hover"))
                                .border_color(kit.c("textDim"))
                                .text_color(kit.c("text"))
                        })
                        .child(title)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let tools = &mut this.workspace.scene.plugins;
                            if overlay {
                                tools.toggles.insert(identity.clone(), !selected);
                            } else {
                                tools.selected = (!selected).then_some(i);
                                tools.editor = None;
                            }
                            this.apply_scene(cx);
                            cx.notify();
                        })),
                );
            }
        }
        bar = bar.child(row);
        if let Some(i) = tools.selected {
            let entry = &tools.tools[i];
            let tool = &entry["tool"];
            let help = format!(
                "{} / {}  {}",
                text(&entry["plugin"]),
                if tool["drag"] == true {
                    "Drag to apply"
                } else {
                    "Click to apply"
                },
                text(&tool["description"])
            );
            bar = bar.child(div().truncate().text_color(kit.c("textDim")).child(help));
            if let Some(editor) = &tools.editor {
                bar = bar
                    .relative()
                    .track_focus(&editor.focus)
                    .child(
                        div()
                            .id("scene-plugin-options")
                            .max_h(px(118.))
                            .list_scroll_y(window, cx)
                            .child(editor.form.clone()),
                    )
                    .child(editor.picker.clone());
            }
        }
        bar
    }
}

#[cfg(test)]
mod tests {
    use super::{PluginTools, Tool};
    use crate::workspace::Scene;
    use blockloom_protocol::{SceneTool, SceneView};
    use serde_json::{Value, json};

    fn fixture() -> Value {
        let tool = json!({
            "title":"Paint","name":"paint","cast":"pick","reach":48.0,
            "outline":"cell.box","drag":true,
            "options":[{"name":"ink","type":"text","default":"sand"},{"name":"copy","type":"bool","default":false}]
        });
        json!({"project":{"world":{"mode":"ThreeD"}},"plugins":{
            "tools":[{"plugin":"org.one","tool":tool},{"plugin":"org.two","tool":tool}],
            "surfaces":{"overlays":[
                {"plugin":"org.one","name":"bounds","defaultOn":true,"intervalMs":420},
                {"plugin":"org.two","name":"bounds","defaultOn":false,"intervalMs":100}
            ]}
        }})
    }

    #[test]
    fn scene_filters_tools_by_dimension_and_keeps_overlay_preferences_independent() {
        let mut scene = Scene {
            tool: Tool::Plugin,
            ..Default::default()
        };
        assert!(scene.plugins.sync(&fixture()));
        assert!(!scene.plugins.sync(&fixture()));
        let view = |scene: &Scene, mode| {
            serde_json::from_value::<SceneView>(scene.settings(mode)["view"].clone()).unwrap()
        };
        let initial = view(&scene, true);
        assert!(initial.plugin_tool.is_none());
        assert_eq!(initial.tool, SceneTool::Move);
        assert_eq!(initial.plugin_overlays.len(), 1);
        assert_eq!(initial.plugin_overlays[0].plugin, "org.one");
        assert_eq!(initial.plugin_overlays[0].interval_ms, 420);
        scene.plugins.toggles.insert("org.one/bounds".into(), false);
        scene.plugins.toggles.insert("org.two/bounds".into(), true);
        scene.plugins.selected = Some(0);
        let active = view(&scene, true);
        assert_eq!(active.tool, SceneTool::Plugin);
        let selected = active.plugin_tool.unwrap();
        assert_eq!(selected.plugin, "org.one");
        assert_eq!(selected.tool, "paint");
        assert!(selected.drag);
        assert_eq!(selected.cast, "pick");
        assert_eq!(selected.reach, 48.);
        assert_eq!(selected.outline, "cell.box");
        assert_eq!(selected.options, json!({"ink":"sand","copy":false}));
        assert_eq!(active.plugin_overlays[0].plugin, "org.two");
        let flat = view(&scene, false);
        assert!(flat.plugin_tool.is_none() && flat.plugin_overlays.is_empty());
        scene.tool = Tool::Rotate;
        let rotated = view(&scene, true);
        assert!(rotated.plugin_tool.is_none());
        assert_eq!(rotated.plugin_overlays, active.plugin_overlays);
    }

    #[test]
    fn options_follow_the_declaring_plugin_and_reset_after_schema_changes() {
        let mut tools = PluginTools::default();
        let mut state = fixture();
        tools.sync(&state);
        tools.selected = Some(0);
        tools.options.insert(
            "org.one/paint".into(),
            json!({"ink":"clay","copy":null,"stale":1}),
        );
        assert_eq!(
            tools.view().unwrap().options,
            json!({"ink":"clay","copy":false})
        );
        tools.selected = Some(1);
        assert_eq!(tools.view().unwrap().options["ink"], "sand");
        tools.selected = Some(0);
        state["plugins"]["tools"].as_array_mut().unwrap().reverse();
        tools.sync(&state);
        assert_eq!(tools.view().unwrap().options["ink"], "clay");
        state["plugins"]["tools"][1]["tool"]["options"] = json!([]);
        tools.sync(&state);
        assert!(tools.view().is_none());
        assert!(tools.options.is_empty());
        state["plugins"] = Value::Null;
        assert!(tools.sync(&state));
        assert!(tools.overlays().is_empty() && tools.view().is_none());
        state = fixture();
        state["project"]["world"]["mode"] = json!("TwoD");
        assert!(!tools.sync(&state));
    }
}
