//! Stage game bindings separately from the editor's shortcuts.
use super::{Input, control, field};
use crate::{backend::Command, frame};
use blockloom_core::input::{InputBinding, InputConfig, parse_binding};
use blockstitch_gpui::controls::{ControlEvent, Kit};
use blockstitch_view::controls::{Combo, Control, Switch};
use gpui::{prelude::*, *};
use serde_json::{Value, json};
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq)]
enum Side {
    Left,
    Right,
    Up,
    Down,
}

impl Side {
    fn label(self) -> &'static str {
        match self {
            Self::Left => "Left",
            Self::Right => "Right",
            Self::Up => "Up",
            Self::Down => "Down",
        }
    }
}

struct Draft {
    initial: InputConfig,
    input: InputConfig,
    changes: Vec<Command>,
}

pub(super) fn read(project: &Value) -> Result<InputConfig, String> {
    let value = &project["settings"]["input"];
    if value.is_null() {
        return Ok(InputConfig::default());
    }
    serde_json::from_value(value.clone()).map_err(|e| format!("Cannot read input actions. {e}"))
}

impl Draft {
    fn new(input: InputConfig) -> Self {
        Self {
            initial: input.clone(),
            input,
            changes: vec![],
        }
    }

    fn create(&mut self, name: &str) -> Result<(), String> {
        self.unique(name, None)?;
        let name = self.input.add_action(name)?;
        self.changes
            .push(("create_input_action", json!({"name": name})));
        Ok(())
    }

    fn show_touch_controls(&mut self, on: bool) {
        self.input.touch_controls = on;
        self.changes.push((
            "set_property",
            json!({"target":"settings","path":"input.touch_controls","value":on}),
        ));
    }

    /// The picture or the words an action's on-screen button wears.
    fn dress(&mut self, index: usize, field: &str, text: &str) {
        let Some(action) = self.input.actions.get_mut(index) else {
            return;
        };
        let text = text.trim();
        if field == "touch_image" {
            action.touch_image = text.into();
        } else {
            action.touch_label = text.into();
        }
        let path = format!("input.actions.{index}.{field}");
        // Typing stages one change, not one per key.
        if self.changes.last().is_some_and(|(_, c)| c["path"] == *path) {
            self.changes.pop();
        }
        self.changes.push((
            "set_property",
            json!({"target":"settings","path":path,"value":text}),
        ));
    }

    // Loading a project deduplicates names using Unicode lowercase.
    fn unique(&self, name: &str, skip: Option<usize>) -> Result<(), String> {
        let key = name.trim().to_lowercase();
        if self
            .input
            .actions
            .iter()
            .enumerate()
            .any(|(i, a)| Some(i) != skip && a.name.to_lowercase() == key)
        {
            return Err("An action already has that name. Choose another name.".into());
        }
        Ok(())
    }

    fn rename(&mut self, index: usize, name: &str) -> Result<(), String> {
        self.unique(name, Some(index))?;
        let old = self.input.actions[index].name.clone();
        if old != name.trim() {
            let new = self.input.rename_action(&old, name)?;
            // Only the rename command also updates block references across scenes.
            self.changes
                .push(("rename_input_action", json!({"oldName":old,"newName":new})));
        }
        Ok(())
    }

    fn delete(&mut self, index: usize) {
        let name = self.input.actions.remove(index).name;
        self.changes
            .push(("delete_input_action", json!({"name":name})));
    }

    fn bind(&mut self, index: usize, side: Side, text: &str, add: bool) -> Result<(), String> {
        let binding =
            parse_binding(text).ok_or("Use a key name, mouse button, gamepad button or axis.")?;
        let text = binding.text();
        let action = &mut self.input.actions[index];
        if action.player > 0
            && add
            && !matches!(
                binding,
                InputBinding::GamepadAxis { .. } | InputBinding::GamepadButton { .. }
            )
        {
            return Err(format!(
                "Use a gamepad binding for player {}.",
                u16::from(action.player) + 1
            ));
        }
        let duplicate = "That binding is already on this action.";
        if let Some(c) = &mut action.composite {
            let bindings = match side {
                Side::Left => &mut c.left,
                Side::Right => &mut c.right,
                Side::Up => &mut c.up,
                Side::Down => &mut c.down,
            };
            if add {
                if bindings.contains(&binding) {
                    return Err(duplicate.into());
                }
                bindings.push(binding);
            } else {
                bindings.retain(|b| b != &binding);
            }
            // The flat binding commands don't address composite axes.
            let path = format!(
                "input.actions.{index}.composite.{}",
                side.label().to_lowercase()
            );
            self.changes.push((
                "set_property",
                json!({"target":"settings","path":path,"value":bindings}),
            ));
        } else {
            let name = action.name.clone();
            let cmd = if add {
                if !self.input.add_binding(&name, &text)? {
                    return Err(duplicate.into());
                }
                "add_input_binding"
            } else {
                self.input.remove_binding(&name, &text)?;
                "remove_input_binding"
            };
            self.changes
                .push((cmd, json!({"name":name,"binding":text})));
        }
        Ok(())
    }

    fn commands(&self, project: &Value) -> Result<Vec<Command>, String> {
        if self.input == self.initial {
            return Ok(vec![]);
        }
        if read(project)? != self.initial {
            return Err(
                "Input actions changed outside this dialog. Reopen project settings.".into(),
            );
        }
        Ok(self.changes.clone())
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Edit {
    New,
    Rename,
    Delete,
}

pub(super) struct InputPage {
    kit: Rc<Kit>,
    draft: Draft,
    selected: usize,
    side: Side,
    selector: Input,
    name: Input,
    binding: Input,
    touch: Input,
    touch_image: Input,
    touch_label: Input,
    edit: Option<Edit>,
    error: String,
    narrow: bool,
}

impl InputPage {
    pub fn new(
        kit: Rc<Kit>,
        input: InputConfig,
        width: f64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let narrow = width < 402.;
        let mut make = |spec, name, w| control(kit.clone(), spec, name, w, window, cx);
        let selector = make(
            Control::Combo(Combo {
                enabled: true,
                model: input.names(),
                current_index: 0,
                ..Default::default()
            }),
            "Input action",
            width,
        );
        let name = make(
            field("", "Action name"),
            "Action name",
            if narrow { width } else { width - 185. },
        );
        let binding = make(
            field("", "space, mouse:left, gamepad:south"),
            "New binding",
            if narrow { width } else { width - 116. },
        );
        let touch = make(
            Control::Switch(Switch {
                checked: input.touch_controls,
                enabled: true,
                ..Default::default()
            }),
            "On-screen touch controls",
            46.,
        );
        let first = input.actions.first();
        let wide = if narrow { width } else { width - 116. };
        let touch_image = make(
            field(
                first.map_or("", |a| a.touch_image.as_str()),
                "assets/jump.png",
            ),
            "Touch picture",
            wide,
        );
        let touch_label = make(
            field(
                first.map_or("", |a| a.touch_label.as_str()),
                "The action's name",
            ),
            "Touch label",
            wide,
        );
        for (input, field) in [(&touch_image, "touch_image"), (&touch_label, "touch_label")] {
            cx.subscribe(input, move |this, _, event: &ControlEvent, _| {
                if let ControlEvent::Edited(text) = event {
                    this.draft.dress(this.selected, field, text);
                }
            })
            .detach();
        }
        cx.subscribe(&touch, |this, _, event: &ControlEvent, cx| {
            if let ControlEvent::Toggled(on) = event {
                this.draft.show_touch_controls(*on);
                cx.notify();
            }
        })
        .detach();
        cx.subscribe(&selector, |this, _, event: &ControlEvent, cx| {
            if let ControlEvent::Selected(index) = event
                && *index < this.draft.input.actions.len()
            {
                if this.pending(cx) {
                    this.error = "Finish your current edit before switching actions.".into();
                    this.sync_selector(cx);
                } else {
                    this.choose(*index, cx);
                }
                cx.notify();
            }
        })
        .detach();
        cx.subscribe_in(
            &name,
            window,
            |this, _, event: &ControlEvent, window, cx| match event {
                ControlEvent::Accepted => this.save_name(window, cx),
                ControlEvent::Edited(_) if !this.error.is_empty() => {
                    this.show_error(String::new(), cx)
                }
                _ => {}
            },
        )
        .detach();
        cx.subscribe(&binding, |this, _, event: &ControlEvent, cx| match event {
            ControlEvent::Accepted => this.add_binding(cx),
            ControlEvent::Edited(_) if !this.error.is_empty() => this.show_error(String::new(), cx),
            _ => {}
        })
        .detach();
        let empty = input.actions.is_empty();
        Self {
            kit,
            draft: Draft::new(input),
            selected: 0,
            side: Side::Left,
            selector,
            name,
            binding,
            touch,
            touch_image,
            touch_label,
            edit: empty.then_some(Edit::New),
            error: String::new(),
            narrow,
        }
    }

    pub fn show_error(&mut self, message: String, cx: &mut Context<Self>) {
        self.error = message;
        cx.notify();
    }

    fn pending(&self, cx: &App) -> bool {
        self.edit == Some(Edit::Delete)
            || (self.edit.is_some()
                && self
                    .name
                    .read(cx)
                    .text()
                    .is_some_and(|s| !s.trim().is_empty()))
            || self
                .binding
                .read(cx)
                .text()
                .is_some_and(|s| !s.trim().is_empty())
    }

    pub fn commands(&self, project: &Value, cx: &App) -> Result<Vec<Command>, String> {
        if self.pending(cx) {
            return Err("Finish or discard your input edit before applying.".into());
        }
        self.draft.commands(project)
    }

    fn sync_selector(&self, cx: &mut App) {
        self.selector.update(cx, |input, cx| {
            if let Control::Combo(combo) = &mut input.control {
                combo.model = self.draft.input.names();
                combo.current_index = self.selected;
            }
            cx.notify();
        });
    }

    fn choose(&mut self, index: usize, cx: &mut Context<Self>) {
        self.selected = index;
        self.side = Side::Left;
        self.error.clear();
        self.edit = self.draft.input.actions.is_empty().then_some(Edit::New);
        self.name.update(cx, |field, cx| field.set_text("", cx));
        let action = self.draft.input.actions.get(index);
        let (image, label) = action
            .map(|a| (a.touch_image.clone(), a.touch_label.clone()))
            .unwrap_or_default();
        self.touch_image
            .update(cx, |field, cx| field.set_text(&image, cx));
        self.touch_label
            .update(cx, |field, cx| field.set_text(&label, cx));
        self.sync_selector(cx);
        cx.notify();
    }

    fn begin(&mut self, edit: Edit, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending(cx) {
            self.error = "Finish adding the binding or clear the field first.".into();
        } else {
            self.error.clear();
            self.edit = Some(edit);
            let text = if edit == Edit::Rename {
                self.draft.input.actions[self.selected].name.as_str()
            } else {
                ""
            };
            self.name.update(cx, |field, cx| field.set_text(text, cx));
            if edit != Edit::Delete {
                self.name.focus_handle(cx).focus(window, cx);
            }
        }
        cx.notify();
    }

    fn save_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.name.read(cx).text().unwrap_or_default();
        let result = match self.edit {
            Some(Edit::New) => self
                .draft
                .create(&text)
                .map(|()| self.draft.input.actions.len() - 1),
            Some(Edit::Rename) => self
                .draft
                .rename(self.selected, &text)
                .map(|()| self.selected),
            _ => return,
        };
        match result {
            Ok(index) => {
                self.choose(index, cx);
                self.binding.focus_handle(cx).focus(window, cx);
            }
            Err(e) => self.error = e,
        }
        cx.notify();
    }

    fn add_binding(&mut self, cx: &mut Context<Self>) {
        let text = self.binding.read(cx).text().unwrap_or_default();
        match self.draft.bind(self.selected, self.side, &text, true) {
            Ok(()) => {
                self.binding.update(cx, |input, cx| input.set_text("", cx));
                self.error.clear();
            }
            Err(e) => self.error = e,
        }
        cx.notify();
    }
}

impl Render for InputPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let kit = &self.kit;
        let dim = kit.c("textDim");
        let row = || div().flex().flex_none().gap_2().flex_wrap().items_center();
        let line = || {
            div()
                .flex()
                .flex_none()
                .gap_2()
                .when(self.narrow, |d| d.flex_col())
                .when(!self.narrow, |d| d.items_center())
        };
        let action = self.draft.input.actions.get(self.selected);
        let mut body = div().flex().flex_col().gap_3().flex_none().w_full();
        body = body.child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child("On-screen touch controls")
                        .child(self.touch.clone()),
                )
                .child(div().text_color(dim).text_size(px(12.)).child(
                    "On a phone or tablet the game shows a stick and buttons for the keys and actions it reads. A touch control you place in the interface replaces the one for its action. Turn this off to show none.",
                )),
        );
        if action.is_some() {
            body = body.child(self.selector.clone());
        }
        match self.edit {
            Some(Edit::New | Edit::Rename) => {
                let label = if self.edit == Some(Edit::New) {
                    "Add action"
                } else {
                    "Rename"
                };
                body = body.child(
                    line().child(self.name.clone()).child(
                        row()
                            .child(frame::button(kit, label, false).on_click(
                                cx.listener(|this, _, window, cx| this.save_name(window, cx)),
                            ))
                            .when(action.is_some(), |d| {
                                d.child(frame::button(kit, "Back", false).on_click(
                                    cx.listener(|this, _, _, cx| this.choose(this.selected, cx)),
                                ))
                            }),
                    ),
                );
            }
            Some(Edit::Delete) => {
                body = body
                    .child("Delete this action? Blocks using it will read as unheld.")
                    .child(
                        row()
                            .child(frame::button(kit, "Keep action", false).on_click(
                                cx.listener(|this, _, _, cx| this.choose(this.selected, cx)),
                            ))
                            .child(
                                frame::button(kit, "Delete action", false)
                                    .text_color(kit.c("danger"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.draft.delete(this.selected);
                                        this.choose(
                                            this.selected.min(
                                                this.draft.input.actions.len().saturating_sub(1),
                                            ),
                                            cx,
                                        );
                                    })),
                            ),
                    );
            }
            None => {
                let mut tools = row();
                for (label, edit) in [
                    ("New action", Edit::New),
                    ("Rename", Edit::Rename),
                    ("Delete", Edit::Delete),
                ] {
                    tools = tools.child(frame::button(kit, label, false).on_click(
                        cx.listener(move |this, _, window, cx| this.begin(edit, window, cx)),
                    ));
                }
                body = body.child(tools);
            }
        }
        if self.edit.is_none()
            && let Some(action) = action
        {
            body = body.child(
                div()
                    .border_t_1()
                    .border_color(kit.c("borderSoft"))
                    .pt_3()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Bindings"),
            );
            let list = if let Some(c) = &action.composite {
                let mut directions = row();
                for side in [Side::Left, Side::Right, Side::Up, Side::Down] {
                    directions = directions.child(
                        frame::button(kit, side.label(), false)
                            .when(self.side == side, |b| {
                                b.bg(kit.c("hover"))
                                    .border_color(kit.c("textDim"))
                                    .text_color(kit.c("text"))
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.pending(cx) {
                                    this.error =
                                        "Finish adding the binding or clear the field first."
                                            .into();
                                } else {
                                    this.side = side;
                                    this.error.clear();
                                }
                                cx.notify();
                            })),
                    );
                }
                body = body.child(directions);
                match self.side {
                    Side::Left => &c.left,
                    Side::Right => &c.right,
                    Side::Up => &c.up,
                    Side::Down => &c.down,
                }
            } else {
                &action.bindings
            };
            if list.is_empty() {
                body = body.child(div().text_color(dim).child("No bindings yet."));
            } else {
                let mut chips = row();
                for (i, item) in list.iter().enumerate() {
                    let binding = item.text();
                    let hover = kit.c("hover");
                    let accent = kit.c("accent");
                    chips = chips.child(
                        div()
                            .id(("input-binding", i))
                            .flex()
                            .gap_2()
                            .items_center()
                            .rounded(px(5.))
                            .border_1()
                            .border_color(kit.c("borderSoft"))
                            .bg(kit.c("field"))
                            .h(px(28.))
                            .px_2()
                            .max_w_full()
                            .text_size(px(12.))
                            .child(div().truncate().child(binding.clone()))
                            .child(
                                div()
                                    .id("remove")
                                    .flex_none()
                                    .cursor_pointer()
                                    .rounded(px(4.))
                                    .p_1()
                                    .tab_index(0)
                                    .hover(move |s| s.bg(hover))
                                    .focus_visible(move |s| s.bg(accent))
                                    .child(frame::icon(kit, "x", 12., "textDim"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.error = this
                                            .draft
                                            .bind(this.selected, this.side, &binding, false)
                                            .err()
                                            .unwrap_or_default();
                                        cx.notify();
                                    })),
                            ),
                    );
                }
                body = body.child(chips);
            }
            body = body.child(
                line().child(self.binding.clone()).child(
                    frame::button(kit, "Add binding", false)
                        .on_click(cx.listener(|this, _, _, cx| this.add_binding(cx))),
                ),
            );
            body = body
                .child(
                    div()
                        .border_t_1()
                        .border_color(kit.c("borderSoft"))
                        .pt_3()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Touch button"),
                )
                .child(div().text_color(dim).text_size(px(12.)).child(
                    "A picture says what the action does at a glance. The label is what the button shows without one, and what screen readers say.",
                ))
                .child(
                    line()
                        .child(div().w(px(108.)).child("Picture"))
                        .child(self.touch_image.clone()),
                )
                .child(
                    line()
                        .child(div().w(px(108.)).child("Label"))
                        .child(self.touch_label.clone()),
                );
        }
        if !self.error.is_empty() {
            body = body.child(div().text_color(kit.c("danger")).child(self.error.clone()));
        }
        body
    }
}

#[cfg(test)]
mod tests {
    use super::{Draft, Side, read};
    use blockloom_app::{AppHandle, Backend};
    use blockloom_core::{input::InputConfig, registry, settings::GameSettings};
    use serde_json::{Value, json};

    #[test]
    fn validates_names_and_bindings_and_rejects_stale_edits() {
        let project = json!({"settings":{}});
        let mut draft = Draft::new(read(&project).unwrap());
        assert!(draft.create(" ").is_err());
        draft.create("  Däsh ").unwrap();
        assert!(draft.create("DÄSH").is_err());
        assert!(draft.rename(0, "").is_err());
        for invalid in [" ", "pad:unknown", "mouse:forward"] {
            assert!(draft.bind(0, Side::Left, invalid, true).is_err());
        }
        draft.bind(0, Side::Left, "pad:leftx+", true).unwrap();
        assert!(
            draft
                .bind(0, Side::Left, "gamepad:leftstickx+", true)
                .is_err()
        );
        let changes = draft.commands(&project).unwrap();
        assert_eq!(changes.len(), 2);
        assert_eq!(changes[0].1["name"], "Däsh");
        assert_eq!(changes[1].1["binding"], "gamepad:leftstickx+");
        let external = json!({"settings":{"input":InputConfig::starter()}});
        assert!(draft.commands(&external).is_err());
        draft.delete(0);
        assert!(draft.commands(&project).unwrap().is_empty());
    }

    #[test]
    fn a_touch_picture_and_label_stage_one_change_each() {
        let mut settings = GameSettings {
            input: InputConfig::starter(),
            ..Default::default()
        };
        let original = json!({"settings": &settings});
        let mut draft = Draft::new(settings.input.clone());
        draft.dress(0, "touch_image", "assets/j");
        draft.dress(0, "touch_image", " assets/jump.png ");
        draft.dress(0, "touch_label", "Hop");
        draft.dress(99, "touch_label", "Nobody");
        let commands = draft.commands(&original).unwrap();
        assert_eq!(commands.len(), 2);
        for (_, args) in commands {
            let path = args["path"].as_str().unwrap();
            settings =
                registry::set_settings_property(&settings, path, args["value"].clone()).unwrap();
        }
        assert_eq!(settings.input, draft.input);
        assert_eq!(settings.input.actions[0].touch_image, "assets/jump.png");
    }

    #[test]
    fn editing_a_direction_preserves_maps_processors_and_other_players() {
        let mut settings = GameSettings::default();
        settings.input = InputConfig::default();
        settings.input.add_player_actions();
        let other = settings.input.player_copy("Move", 1).unwrap();
        let player = settings.input.actions.len();
        settings.input.actions.push(other);
        let original = json!({"settings": &settings});
        let mut draft = Draft::new(settings.input.clone());
        assert!(draft.bind(player, Side::Right, "d", true).is_err());
        assert!(draft.bind(1, Side::Left, "mouse:deltax-", true).is_err());
        draft.bind(1, Side::Left, "mouse:deltax-", false).unwrap();
        draft.bind(1, Side::Left, "pad:leftx-", true).unwrap();
        for (name, args) in draft.commands(&original).unwrap() {
            assert_eq!(name, "set_property");
            settings = registry::set_settings_property(
                &settings,
                args["path"].as_str().unwrap(),
                args["value"].clone(),
            )
            .unwrap();
        }
        assert_eq!(settings.input, draft.input);
    }

    #[test]
    fn action_edits_persist_and_rename_blocks_with_undo() {
        const CHILD: &str = "BLOCKLOOM_GPUI_INPUT_ACTIONS_TEST";
        let Some(dir) = std::env::var_os(CHILD) else {
            let dir = tempfile::tempdir().unwrap();
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", std::thread::current().name().unwrap()])
                .env(CHILD, dir.path())
                .env("HOME", dir.path())
                .env("BLOCKLOOM_DATA_DIR", dir.path())
                .status()
                .unwrap();
            assert!(status.success());
            assert!(blockloom_core::project::is_project_dir(
                &dir.path().join("Actions")
            ));
            return;
        };
        let root = std::path::Path::new(&dir);
        let backend = Backend::start(AppHandle::new(|_| {}));
        let run = |cmd: &str, args: Value| {
            backend
                .dispatch(cmd, args)
                .unwrap_or_else(|e| panic!("{cmd}: {e}"))
        };
        run(
            "create_project",
            json!({"name":"Actions","location":root,"mode":"TwoD"}),
        );
        let current = || run("get_state", json!({}))["project"].take();
        let apply = |edit: Draft| {
            for (cmd, args) in edit.commands(&current()).unwrap() {
                run(cmd, args);
            }
            assert_eq!(edit.input, read(&current()).unwrap());
        };
        let mut draft = Draft::new(read(&current()).unwrap());
        let index = draft.input.actions.len();
        draft.create("Dash").unwrap();
        draft.bind(index, Side::Left, "mouse:middle", true).unwrap();
        draft.bind(index, Side::Left, "space", true).unwrap();
        draft.bind(index, Side::Left, "space", false).unwrap();
        apply(draft);

        let actor = run("add_actor", json!({"name":"Ball","shape":"Circle"}));
        run("select_actor", json!({"actorId":actor}));
        run(
            "add_strand",
            json!({"x":40,"y":60,"instruction":{"type":"WhenActionPressed","action":"Dash"}}),
        );
        let trigger = || {
            current()["actors"]
                .as_array()
                .unwrap()
                .iter()
                .find(|a| a["id"] == actor)
                .unwrap()["strands"][0]["instructions"][0]["action"]
                .clone()
        };
        let mut draft = Draft::new(read(&current()).unwrap());
        draft.rename(index, "Quick dash").unwrap();
        apply(draft);
        assert_eq!(trigger(), "Quick dash");
        run("undo", json!({}));
        assert_eq!(trigger(), "Dash");
        run("redo", json!({}));
        run("close_project", json!({}));
        run("open_project", json!({"path":root.join("Actions")}));
        assert_eq!(trigger(), "Quick dash");
        let input = read(&current()).unwrap();
        let bindings = &input.find("Quick dash").unwrap().bindings;
        assert_eq!(bindings.len(), 1);
        assert_eq!(bindings[0].text(), "mouse:middle");
        let mut draft = Draft::new(input);
        draft.delete(index);
        draft.show_touch_controls(false);
        apply(draft);
        assert!(!read(&current()).unwrap().touch_controls);
        backend.shutdown();
    }
}
