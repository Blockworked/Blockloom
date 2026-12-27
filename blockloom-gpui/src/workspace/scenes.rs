//! Scene switching and editing share the backend's undoable scene commands.
use super::{Editor, frame, tool};
use crate::backend::Command;
use blockstitch_gpui::list_scroll::ListScroll;
use blockstitch_gpui::{
    controls::{ControlEvent, EditAction, StitchControl},
    label::{Elide, elide},
    popups::{DialogEvent, MenuEvent, StitchDialog, StitchMenu},
};
use blockstitch_view::{
    controls::{Control, Field},
    popups::{Dialog, MenuItem},
};
use gpui::{prelude::*, *};
use serde_json::{Value, json};

const SCENE_MENU_WIDTH: f64 = 296.;

fn active(project: &Value) -> Option<(&[Value], usize)> {
    let scenes = project["scenes"].as_array()?;
    let i = scenes
        .iter()
        .position(|s| s["id"] == project["active_scene"])?;
    Some((scenes, i))
}

fn dimension(scene: &Value) -> &'static str {
    if scene["world"]["mode"] == "ThreeD" {
        "3D"
    } else {
        "2D"
    }
}

fn editable(state: &Value) -> bool {
    state["running"] != true && state["paused"] != true
}

#[derive(Clone, Debug, PartialEq)]
enum Action {
    Open(String),
    Create(&'static str),
    Rename,
    Duplicate,
    Default,
    Delete,
    Page(usize),
}

impl Action {
    fn command(&self, state: &Value, name: &str) -> Option<Command> {
        let project = &state["project"];
        let (scenes, i) = active(project)?;
        let id = scenes[i]["id"].as_str()?;
        if !editable(state) {
            return None;
        }
        let name = name.trim();
        match self {
            Self::Open(target) if target != id && scenes.iter().any(|s| s["id"] == *target) => {
                Some(("set_active_scene", json!({"sceneId":target})))
            }
            Self::Create(mode) if name_error(project, name).is_none() => {
                Some(("add_scene", json!({"name":name, "mode":mode})))
            }
            Self::Rename if name_error(project, name).is_none() => {
                Some(("rename_scene", json!({"sceneId":id, "name":name})))
            }
            Self::Duplicate => Some(("duplicate_scene", json!({"sceneId":id}))),
            Self::Default if project["default_scene"] != id => {
                Some(("set_default_scene", json!({"sceneId":id})))
            }
            Self::Delete if scenes.len() > 1 => Some(("remove_scene", json!({"sceneId":id}))),
            _ => None,
        }
    }
}

fn name_error(project: &Value, name: &str) -> Option<&'static str> {
    let name = name.trim();
    if name.is_empty() {
        Some("Enter a scene name.")
    } else if name.contains(['/', '\\']) {
        Some("Remove the slash from the scene name.")
    } else if project["scenes"]
        .as_array()?
        .iter()
        .any(|s| s["name"] == name)
    {
        Some("Choose a different name. This one is already in use.")
    } else {
        None
    }
}

pub(super) struct Popup {
    project: Value,
    scene: Value,
    name: Value,
    content: Content,
}

enum Content {
    Menu(Entity<StitchMenu>),
    Form(Entity<StitchDialog>, Entity<Form>),
}

impl Popup {
    fn new(project: &Value, scene: &Value, content: Content) -> Self {
        Self {
            project: project["id"].clone(),
            scene: scene["id"].clone(),
            name: scene["name"].clone(),
            content,
        }
    }
    fn current(&self, state: &Value) -> bool {
        let project = &state["project"];
        editable(state)
            && project["id"] == self.project
            && project["active_scene"] == self.scene
            && active(project).is_some_and(|(scenes, i)| scenes[i]["name"] == self.name)
    }
    pub(super) fn view(&self) -> AnyView {
        match &self.content {
            Content::Menu(menu) => menu.clone().into(),
            Content::Form(view, _) => view.clone().into(),
        }
    }
}

fn rows(project: &Value, start: usize, height: f64) -> Vec<(Option<Action>, MenuItem)> {
    let Some((scenes, i)) = active(project) else {
        return vec![];
    };
    // StitchMenu has no scrolling. Keep its action rows in reach in a short window.
    let capacity = ((height - 10. - 13.) / 34.).floor() as usize;
    let count = if scenes.len() + 6 <= capacity {
        scenes.len()
    } else {
        capacity.saturating_sub(8).max(1)
    };
    let mut rows = Vec::new();
    let item = |text: &str, icon: &str, enabled: bool| MenuItem {
        text: text.into(),
        icon_name: icon.into(),
        enabled,
        ..Default::default()
    };
    if start > 0 {
        rows.push((
            Some(Action::Page(start.saturating_sub(count))),
            item("Previous scenes", "chevron-left", true),
        ));
    }
    for (index, scene) in scenes.iter().enumerate().skip(start).take(count) {
        let mut row = item(
            scene["name"].as_str().unwrap_or("Scene"),
            if i == index { "check" } else { "gamepad-2" },
            i != index,
        );
        let default = if project["default_scene"] == scene["id"] {
            "Default  "
        } else {
            ""
        };
        row.shortcut_text = format!("{default}{}", dimension(scene));
        rows.push((
            scene["id"].as_str().map(|id| Action::Open(id.to_owned())),
            row,
        ));
    }
    if start + count < scenes.len() {
        rows.push((
            Some(Action::Page(start + count)),
            item("More scenes", "chevron-right", true),
        ));
    }
    rows.push((None, MenuItem::separator()));
    for (action, label, icon, enabled) in [
        (Action::Create("TwoD"), "New 2D scene", "plus", true),
        (Action::Create("ThreeD"), "New 3D scene", "plus", true),
        (Action::Rename, "Rename scene", "pencil", true),
        (Action::Duplicate, "Duplicate scene", "copy", true),
        (
            Action::Default,
            "Set as default scene",
            "house",
            project["default_scene"] != project["active_scene"],
        ),
        (Action::Delete, "Delete scene", "trash-2", scenes.len() > 1),
    ] {
        let mut row = item(label, icon, enabled);
        row.danger = action == Action::Delete;
        rows.push((Some(action), row));
    }
    rows
}

struct Form {
    action: Action,
    input: Option<Entity<StitchControl>>,
    message: String,
    color: Hsla,
}

impl Render for Form {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .children(self.input.clone())
            .child(
                div()
                    .id("scene-message")
                    .flex_1()
                    .min_h_0()
                    .list_scroll_y(window, cx)
                    .text_size(px(13.))
                    .text_color(self.color)
                    .child(self.message.clone()),
            )
    }
}

impl Editor {
    pub(super) fn scene_selector(&self, row: Div, width: f64, cx: &Context<Self>) -> Div {
        let Some((scenes, i)) = active(&self.state["project"]) else {
            return row.child(div().flex_1());
        };
        let scene = &scenes[i];
        let name = scene["name"].as_str().unwrap_or("Scene");
        let label = format!("{name}  {}", dimension(scene));
        let enabled = editable(&self.state);
        let hover = self.kit.c("hover");
        let mut row = row.child(
            div().flex_1().min_w_0().flex().justify_end().child(
                div()
                    .id("scene-selector")
                    .role(Role::Button)
                    .aria_label(format!("Scenes, {label}"))
                    .h(px(29.))
                    .flex()
                    .min_w_0()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .rounded(px(5.))
                    .text_size(px(12.))
                    .text_color(self.kit.c("textDim"))
                    .child(div().truncate().min_w_0().child(label))
                    .when(enabled, |button| {
                        button
                            .cursor_pointer()
                            .tab_index(0)
                            .child(frame::icon(&self.kit, "chevron-down", 14., "textDim"))
                            .hover(move |s| s.bg(hover))
                            .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                                let y = frame::inset(window) + super::HEADER + super::TABS;
                                this.scene_menu(
                                    0,
                                    point(event.position().x, px(y as f32)),
                                    window,
                                    cx,
                                )
                            }))
                    }),
            ),
        );
        if width >= 780. && scenes.len() > 1 && enabled {
            for (text, glyph, offset) in [
                ("Previous scene", "chevron-left", scenes.len() - 1),
                ("Next scene", "chevron-right", 1),
            ] {
                if let Some(id) = scenes[(i + offset) % scenes.len()]["id"].as_str() {
                    let action = Action::Open(id.to_owned());
                    row = row.child(tool(&self.kit, text, glyph, false, false).on_click(
                        cx.listener(move |this, _, _, cx| this.scene_command(&action, "", cx)),
                    ));
                }
            }
        }
        row
    }

    fn scene_command(&mut self, action: &Action, name: &str, cx: &mut Context<Self>) {
        if let Some((command, args)) = action.command(&self.state, name) {
            self.request(command, args, cx);
        }
    }

    pub(super) fn sync_scene_popup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(popup) = &self.workspace.scene_popup else {
            return;
        };
        if self.modal.is_some() || !popup.current(&self.state) {
            self.workspace.scene_popup = None;
            if self.modal.is_none() {
                self.focus.focus(window, cx);
            }
        } else if let Content::Form(dialog, _) = &popup.content {
            let margin = frame::inset(window);
            if dialog.read(cx).dim_margin != margin {
                dialog.update(cx, |view, cx| {
                    view.dim_margin = margin;
                    view.dim_radius = f64::from(frame::corner(window));
                    cx.notify();
                });
            }
        }
    }

    fn scene_menu(
        &mut self,
        start: usize,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !editable(&self.state) || self.modal.is_some() {
            return;
        }
        let project = &self.state["project"];
        let Some((scenes, i)) = active(project) else {
            return;
        };
        let height = f64::from(window.viewport_size().height) - 2. * frame::inset(window);
        let (actions, mut items): (Vec<_>, Vec<_>) =
            rows(project, start, height).into_iter().unzip();
        let measure = self.kit.painter().measure;
        for item in &mut items {
            // Reserve the menu padding, glyph and a gap before the dimension.
            let available = SCENE_MENU_WIDTH - 72. - measure.advance(&item.shortcut_text, 11., 400);
            item.text = elide(&item.text, available, Elide::Middle, |text| {
                measure.advance(text, 12., 400)
            });
        }
        let previous = window.focused(cx);
        let menu = cx.new(|cx| {
            let mut menu = StitchMenu::new(self.kit.clone(), items, at, window, cx);
            menu.width = SCENE_MENU_WIDTH;
            menu.accessible_name = Some("Scenes".into());
            menu
        });
        cx.subscribe_in(
            &menu,
            window,
            move |this, source, event: &MenuEvent, window, cx| {
                let Some(popup) = &this.workspace.scene_popup else {
                    return;
                };
                if !matches!(&popup.content, Content::Menu(menu) if menu == source) {
                    return;
                }
                let current = popup.current(&this.state);
                this.workspace.scene_popup = None;
                if source.focus_handle(cx).is_focused(window) {
                    previous.as_ref().unwrap_or(&this.focus).focus(window, cx);
                }
                if current
                    && let MenuEvent::Triggered(index) = event
                    && let Some(Some(action)) = actions.get(*index)
                {
                    match action {
                        Action::Page(start) => this.scene_menu(*start, at, window, cx),
                        Action::Rename | Action::Delete | Action::Create(_) => {
                            this.scene_dialog(action.clone(), window, cx)
                        }
                        _ => this.scene_command(action, "", cx),
                    }
                }
                cx.notify();
            },
        )
        .detach();
        self.workspace.scene_popup = Some(Popup::new(project, &scenes[i], Content::Menu(menu)));
        cx.notify();
    }

    pub(crate) fn new_scene(&mut self, three_d: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.scene_dialog(
            Action::Create(if three_d { "ThreeD" } else { "TwoD" }),
            window,
            cx,
        );
    }

    fn scene_dialog(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        let project = &self.state["project"];
        let Some((scenes, i)) = active(project) else {
            return;
        };
        let name = scenes[i]["name"].as_str().unwrap_or("Scene");
        let (title, ok, initial) = match action {
            Action::Create("ThreeD") => ("New 3D scene", "Create", Some("")),
            Action::Create(_) => ("New 2D scene", "Create", Some("")),
            Action::Rename => ("Rename scene", "Rename", Some(name)),
            Action::Delete if scenes.len() > 1 => ("Delete scene?", "Delete", None),
            _ => return,
        };
        let input = initial.map(|text| {
            let field = cx.new(|cx| {
                let mut control = StitchControl::new(
                    Control::Field(Field {
                        enabled: true,
                        text: text.to_owned(),
                        placeholder_text: "Scene name".into(),
                        ..Default::default()
                    }),
                    self.kit.clone(),
                    window,
                    cx,
                );
                control.set_accessible_name(Some("Scene name".into()), cx);
                control.size = Some((356., 32.));
                control
            });
            field.update(cx, |view, cx| view.edit(EditAction::SelectAll, cx));
            field
        });
        let body = cx.new(|_| Form {
            action,
            input: input.clone(),
            message: if input.is_some() {
                String::new()
            } else {
                format!("Delete “{name}” and all its actors and scripts?")
            },
            color: self.kit.c(if input.is_some() { "danger" } else { "text" }),
        });
        let spec = Dialog {
            title: title.into(),
            width: 400.,
            show_close: true,
            content_height: if input.is_some() { 66. } else { 48. },
            buttons: vec![("Cancel".into(), false), (ok.into(), input.is_some())],
        };
        let view = cx.new(|cx| {
            let mut dialog =
                StitchDialog::new(self.kit.clone(), spec, body.clone().into(), window, cx);
            if let Some(input) = &input {
                dialog.focus_on_open(input.focus_handle(cx));
                dialog.set_button_enabled(1, false, cx);
            } else {
                dialog.set_button_danger(1, true, cx);
            }
            dialog
        });
        if let Some(input) = input {
            cx.subscribe_in(
                &input,
                window,
                |this, source, event: &ControlEvent, window, cx| {
                    let Some(Popup {
                        content: Content::Form(view, body),
                        ..
                    }) = &this.workspace.scene_popup
                    else {
                        return;
                    };
                    if body.read(cx).input.as_ref() != Some(source) {
                        return;
                    }
                    match event {
                        ControlEvent::Edited(name) => {
                            let error = name_error(&this.state["project"], name);
                            view.update(cx, |view, cx| {
                                view.set_button_enabled(1, error.is_none(), cx)
                            });
                            body.update(cx, |body, cx| {
                                body.message = error.unwrap_or_default().to_owned();
                                cx.notify();
                            });
                        }
                        ControlEvent::Accepted => this.close_scene_dialog(true, window, cx),
                        _ => {}
                    }
                },
            )
            .detach();
        }
        cx.subscribe_in(
            &view,
            window,
            |this, source, event: &DialogEvent, window, cx| {
                let Some(Popup {
                    content: Content::Form(view, _),
                    ..
                }) = &this.workspace.scene_popup
                else {
                    return;
                };
                if source == view {
                    this.close_scene_dialog(*event == DialogEvent::Button(1), window, cx);
                }
            },
        )
        .detach();
        self.workspace.scene_popup =
            Some(Popup::new(project, &scenes[i], Content::Form(view, body)));
        cx.notify();
    }

    fn close_scene_dialog(&mut self, submit: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(popup) = &self.workspace.scene_popup else {
            return;
        };
        if submit
            && popup.current(&self.state)
            && let Content::Form(_, body) = &popup.content
        {
            let form = body.read(cx);
            let name = form
                .input
                .as_ref()
                .and_then(|v| v.read(cx).text())
                .unwrap_or_default();
            let Some((command, args)) = form.action.command(&self.state, &name) else {
                return;
            };
            self.request(command, args, cx);
        }
        self.workspace.scene_popup = None;
        self.focus.focus(window, cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{Action, active, rows};
    use serde_json::{Value, json};

    #[test]
    fn protects_running_projects_the_last_scene_and_invalid_names() {
        let mut state = json!({"project":{"active_scene":"a","default_scene":"a","scenes":[{"id":"a","name":"Start"}]}});
        for action in [
            Action::Open("a".into()),
            Action::Open("gone".into()),
            Action::Delete,
            Action::Default,
        ] {
            assert!(action.command(&state, "").is_none());
        }
        for name in ["", "  ", " Start ", "foo/bar", "foo\\bar"] {
            assert!(Action::Rename.command(&state, name).is_none());
            assert!(Action::Create("TwoD").command(&state, name).is_none());
        }
        state["project"]["scenes"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":"b","name":"Next"}));
        for key in ["running", "paused"] {
            state[key] = true.into();
            for action in [
                Action::Open("b".into()),
                Action::Delete,
                Action::Duplicate,
                Action::Rename,
                Action::Create("ThreeD"),
            ] {
                assert!(action.command(&state, "New").is_none());
            }
            state[key] = false.into();
        }
    }

    #[test]
    fn every_scene_is_reachable_in_a_short_window() {
        let scenes = (0..45)
            .map(|i| json!({"id":i.to_string(),"name":format!("Room {i}")}))
            .collect::<Vec<_>>();
        let project = json!({"active_scene":"1","default_scene":"0","scenes":scenes});
        let mut next = 0;
        let mut seen = vec![];
        loop {
            let items = rows(&project, next, 420.);
            assert!(items.len() <= 12);
            let mut page = None;
            for (action, item) in items {
                match action {
                    Some(Action::Open(id)) => {
                        assert_eq!(item.enabled, id != "1");
                        assert_eq!(item.shortcut_text.contains("Default"), id == "0");
                        seen.push(id);
                    }
                    Some(Action::Page(to)) if to > next => page = Some(to),
                    _ => {}
                }
            }
            let Some(start) = page else {
                break;
            };
            next = start;
        }
        assert_eq!(seen, (0..45).map(|i| i.to_string()).collect::<Vec<_>>());
    }

    #[test]
    fn scene_actions_use_history_and_reopen_the_default() {
        use blockloom_app::{AppHandle, Backend};
        use std::{env, process::Command};
        const CHILD: &str = "BLOCKLOOM_GPUI_SCENE_TEST";
        if env::var_os(CHILD).is_none() {
            let root = tempfile::tempdir().unwrap();
            let mut child = Command::new(env::current_exe().unwrap());
            child.env_clear();
            for key in ["PATH", "LD_LIBRARY_PATH", "DYLD_LIBRARY_PATH", "SystemRoot"] {
                if let Some(value) = env::var_os(key) {
                    child.env(key, value);
                }
            }
            let result = child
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
            assert!(result.success());
            assert!(
                root.path()
                    .join("projects/Story/project.blockloom")
                    .is_file()
            );
            return;
        }
        let root = env::current_dir().unwrap();
        assert_eq!(
            blockloom_core::project::data_dir(),
            root.join("data/blockloom")
        );
        let backend = Backend::start(AppHandle::new(|_| {}));
        let state = || {
            serde_json::from_str::<Value>(&backend.frontend_state().unwrap()).unwrap()["full"]
                .clone()
        };
        let send = |action: Action, name: &str| {
            let (cmd, args) = action.command(&state(), name).unwrap();
            backend.dispatch(cmd, args).unwrap()
        };
        backend
            .dispatch(
                "create_project",
                json!({"name":"Story","mode":"TwoD","location":root.join("projects")}),
            )
            .unwrap();
        let original = state()["project"]["active_scene"]
            .as_str()
            .unwrap()
            .to_owned();
        let added = send(Action::Create("ThreeD"), "  Cave  ");
        assert_eq!(state()["project"]["active_scene"], added);
        assert_eq!(state()["project"]["world"]["mode"], "ThreeD");
        assert_eq!(state()["project"]["scenes"][1]["name"], "Cave");
        send(Action::Rename, "Tunnel");
        send(Action::Default, "");
        let copy = send(Action::Duplicate, "");
        assert_ne!(copy, added);
        assert_eq!(state()["project"]["active_scene"], copy);
        send(Action::Delete, "");
        assert_eq!(state()["project"]["scenes"].as_array().unwrap().len(), 2);
        backend.dispatch("undo", json!({})).unwrap();
        assert_eq!(state()["project"]["active_scene"], copy);
        backend.dispatch("redo", json!({})).unwrap();
        send(Action::Open(added.as_str().unwrap().to_owned()), "");
        send(Action::Open(original), "");
        assert_eq!(state()["project"]["world"]["mode"], "TwoD");
        backend.dispatch("close_project", json!({})).unwrap();
        backend
            .dispatch("open_project", json!({"path": root.join("projects/Story")}))
            .unwrap();
        let current = state();
        let project = &current["project"];
        assert_eq!(project["active_scene"], added);
        assert_eq!(project["default_scene"], added);
        let (scenes, i) = active(project).unwrap();
        assert_eq!(scenes[i]["name"], "Tunnel");
        backend.dispatch("close_project", json!({})).unwrap();
    }
}
