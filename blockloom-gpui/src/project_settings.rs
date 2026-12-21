//! A searchable settings tree. Keep binding drafts across page changes.
mod actions;
mod clouds;
mod director;
mod environment;
mod lighting;
mod model;
#[cfg(test)]
mod tests;

use crate::{Editor, dialogs::Content, frame};
use blockstitch_gpui::list_scroll::ListScroll;
use blockstitch_gpui::{
    controls::{ControlEvent, Kit, StitchControl},
    popups::StitchDialog,
};
use blockstitch_view::{
    controls::{Combo, Control, Field, Switch},
    popups::Dialog,
};
use gpui::{prelude::*, *};
use model::{Kind, Page, Setting};
use serde_json::{Value, json};
use std::{path::PathBuf, rc::Rc};

type Input = Entity<StitchControl>;
enum Action {
    Cancel,
    Apply,
}

struct Settings {
    kit: Rc<Kit>,
    pages: Vec<Page>,
    folder: PathBuf,
    scene: Value,
    page: usize,
    inputs: Vec<Input>,
    actions: Result<Entity<actions::InputPage>, String>,
    environment: environment::Asset,
    lighting: Option<lighting::Picker>,
    clouds: Option<Entity<clouds::Panel>>,
    director: Option<Result<Entity<director::Panel>, String>>,
    director_source: Result<blockloom_core::director::Director, String>,
    search: Input,
    query: String,
    width: f64,
    nav: f64,
    error: String,
}

impl EventEmitter<Action> for Settings {}

fn field(text: &str, placeholder: &str) -> Control {
    Control::Field(Field {
        text: text.into(),
        placeholder_text: placeholder.into(),
        enabled: true,
        ..Default::default()
    })
}

fn spec(setting: &Setting) -> Control {
    match &setting.kind {
        Kind::Toggle => Control::Switch(Switch {
            checked: setting.draft == "true",
            enabled: true,
            ..Default::default()
        }),
        Kind::Lighting => field("", "Find a lighting asset"),
        Kind::Choice(options) => Control::Combo(Combo {
            model: options.iter().map(|(_, label)| label.clone()).collect(),
            current_index: options
                .iter()
                .position(|(id, _)| *id == setting.draft)
                .unwrap_or(usize::MAX),
            placeholder_text: "Select".into(),
            enabled: true,
            ..Default::default()
        }),
        _ => field(
            &setting.draft,
            match setting.key.as_str() {
                "keystore" => "Debug signing",
                "icon" => "Blockloom default",
                "applicationId" => "Generated from project name",
                _ => "",
            },
        ),
    }
}

fn control<T: 'static>(
    kit: Rc<Kit>,
    spec: Control,
    name: &str,
    width: f64,
    window: &mut Window,
    cx: &mut Context<T>,
) -> Input {
    cx.new(|cx| {
        let mut c = StitchControl::new(spec, kit, window, cx);
        c.size = Some((width, 32.));
        c.set_accessible_name(Some(name.into()), cx);
        c
    })
}

impl Settings {
    fn new(editor: &Editor, width: f64, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let nav = (width * 0.27).clamp(136., 198.);
        let search = control(
            editor.kit.clone(),
            field("", "Find a setting"),
            "Find a setting",
            nav - 12.,
            window,
            cx,
        );
        cx.subscribe_in(
            &search,
            window,
            |this, _, event: &ControlEvent, window, cx| {
                if let ControlEvent::Edited(text) = event {
                    this.query = text.to_lowercase();
                    if !this.pages[this.page].matches(&this.query)
                        && let Some(i) = this.pages.iter().position(|p| p.matches(&this.query))
                    {
                        this.select(i, window, cx);
                    }
                    cx.notify();
                }
            },
        )
        .detach();
        let project = &editor.state["project"];
        let mut form = Self {
            kit: editor.kit.clone(),
            pages: model::pages(project),
            folder: PathBuf::from(editor.state["project_path"].as_str().unwrap_or_default()),
            scene: project["active_scene"].clone(),
            page: 0,
            inputs: vec![],
            actions: actions::read(project).map(|input| {
                cx.new(|cx| {
                    actions::InputPage::new(
                        editor.kit.clone(),
                        input,
                        width - nav - 24.,
                        window,
                        cx,
                    )
                })
            }),
            environment: environment::Asset::new(project),
            lighting: None,
            clouds: (project["world"]["mode"] == "ThreeD").then(|| {
                cx.new(|cx| {
                    clouds::Panel::new(
                        editor.kit.clone(),
                        project,
                        PathBuf::from(editor.state["project_path"].as_str().unwrap_or_default()),
                        width - nav - 24.,
                        window,
                        cx,
                    )
                })
            }),
            director: None,
            director_source: director::read(project),
            search,
            query: String::new(),
            width,
            nav,
            error: String::new(),
        };
        form.select(0, window, cx);
        form
    }

    fn select(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.lighting = None;
        self.page = index;
        self.error.clear();
        self.inputs.clear();
        let body_width = self.width - self.nav - 24.;
        let group = self.pages[index].group;
        if group == "layers"
            && let Some(panel) = &self.clouds
        {
            panel.update(cx, |p, cx| p.activate(window, cx));
        }
        if matches!(group, "director" | "weather") {
            if self.director.is_none() {
                self.director = Some(self.director_source.clone().map(|data| {
                    cx.new(|cx| {
                        director::Panel::new(self.kit.clone(), data, body_width, window, cx)
                    })
                }));
            }
            if let Some(Ok(panel)) = &self.director {
                panel.update(cx, |panel, cx| {
                    panel.presets = group == "weather";
                    cx.notify();
                });
            }
        }
        let row_width = if body_width > 360. {
            body_width - 158.
        } else {
            body_width
        };
        for (id, setting) in self.pages[index].fields.iter().enumerate() {
            let width = if matches!(setting.kind, Kind::Lighting) {
                body_width - 16.
            } else if matches!(setting.kind, Kind::Toggle) {
                46.
            } else if matches!(setting.key.as_str(), "icon" | "keystore") {
                row_width - 92.
            } else {
                row_width
            };
            let input = control(
                self.kit.clone(),
                spec(setting),
                &setting.label,
                width,
                window,
                cx,
            );
            cx.subscribe(&input, move |this, _, event: &ControlEvent, cx| {
                let item = &mut this.pages[index].fields[id];
                if matches!(item.kind, Kind::Lighting) {
                    if let ControlEvent::Edited(text) = event
                        && let Some(picker) = &mut this.lighting
                    {
                        picker.query = text.trim().to_lowercase();
                        cx.notify();
                    }
                    return;
                }
                match event {
                    ControlEvent::Toggled(on) => item.draft = on.to_string(),
                    ControlEvent::Edited(text) => item.draft = text.clone(),
                    ControlEvent::Selected(i) => {
                        if let Kind::Choice(options) = &item.kind
                            && let Some((value, _)) = options.get(*i)
                        {
                            item.draft = value.clone();
                        }
                    }
                    _ => return,
                }
                this.error.clear();
                cx.notify();
            })
            .detach();
            self.inputs.push(input);
        }
        cx.notify();
    }

    fn browse(&mut self, id: usize, cx: &mut Context<Self>) {
        let index = self.page;
        let icon = self.pages[index].fields[id].key == "icon";
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(
                if icon {
                    "Choose a game icon"
                } else {
                    "Choose a release key"
                }
                .into(),
            ),
        });
        cx.spawn(async move |form, cx| {
            let result = picker
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r.map_err(|e| e.to_string()));
            let _ = form.update(cx, |this, cx| {
                let path = match result {
                    Ok(Some(mut paths)) => match paths.pop() {
                        Some(p) => p,
                        None => return,
                    },
                    Ok(None) => return,
                    Err(e) => {
                        this.error = e;
                        cx.notify();
                        return;
                    }
                };
                let text = if icon && let Ok(relative) = path.strip_prefix(&this.folder) {
                    relative.to_string_lossy().replace('\\', "/")
                } else {
                    path.to_string_lossy().into_owned()
                };
                this.pages[index].fields[id].draft = text.clone();
                if this.page == index {
                    this.inputs[id].update(cx, |input, cx| input.set_text(&text, cx));
                }
                this.error.clear();
                cx.notify();
            });
        })
        .detach();
    }

    fn submit(
        &mut self,
        editor: &Editor,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Vec<crate::backend::Command>> {
        let project = &editor.state["project"];
        if project["active_scene"] != self.scene
            || editor.state["project_path"]
                .as_str()
                .map(std::path::Path::new)
                != Some(self.folder.as_path())
        {
            self.error = "The active scene changed. Reopen project settings.".into();
            cx.notify();
            return None;
        }
        let mut commands = vec![];
        for i in 0..self.pages.len() {
            let group = self.pages[i].group;
            let result = if group == "environment" {
                self.environment
                    .commands(project, &self.folder, !commands.is_empty())
            } else if group == "layers"
                && let Some(panel) = &self.clouds
            {
                panel.read(cx).commands(project)
            } else if matches!(group, "director" | "weather")
                && let Some(Ok(panel)) = &self.director
            {
                panel.update(cx, |panel, cx| {
                    panel.commands(project, group == "weather", cx)
                })
            } else if self.pages[i].group == "input"
                && let Ok(actions) = &self.actions
            {
                actions.read(cx).commands(project, cx)
            } else {
                model::commands(&self.pages[i], project, &self.folder)
            };
            match result {
                Ok(cmds)
                    if editor.state["running"] == true
                        && !cmds.is_empty()
                        && (matches!(group, "director" | "weather" | "environment" | "layers")
                            || cmds
                                .iter()
                                .any(|(name, _)| *name == "set_scene_lighting_asset")) =>
                {
                    self.error = "Stop playback before editing the environment.".into();
                    cx.notify();
                    return None;
                }
                Ok(cmds) => commands.extend(cmds),
                Err(error) => {
                    self.query.clear();
                    self.search.update(cx, |c, cx| c.set_text("", cx));
                    self.select(i, window, cx);
                    if self.pages[i].group == "input"
                        && let Ok(actions) = &self.actions
                    {
                        actions.update(cx, |actions, cx| actions.show_error(error, cx));
                    } else {
                        self.error = error;
                    }
                    return None;
                }
            }
        }
        Some(commands)
    }
}

impl Render for Settings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let kit = &self.kit;
        let dim = kit.c("textDim");
        let hover = kit.c("hover");
        let heading = |text: &'static str| {
            div()
                .mt_2()
                .px_2()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(dim)
                .child(text)
        };
        let mut tree = div()
            .id(("settings-pages", self.query.len()))
            .min_h_0()
            .flex_1()
            .list_scroll_y(window, cx)
            .flex()
            .flex_col()
            .gap_1();
        let mut found = false;
        let mut world = false;
        for (i, page) in self
            .pages
            .iter()
            .enumerate()
            .filter(|(_, p)| p.matches(&self.query))
        {
            found = true;
            if !world && page.group == "world" {
                tree = tree.child(heading("World"));
                world = true;
            }
            let active = self.page == i;
            tree = tree.child(
                div()
                    .id(("settings-page", i))
                    .flex_none()
                    .flex()
                    .items_center()
                    .h(px(30.))
                    .px_2()
                    .rounded(px(5.))
                    .cursor_pointer()
                    .when(active, |b| {
                        b.bg(kit.c("hover")).font_weight(FontWeight::SEMIBOLD)
                    })
                    .when(!active, |b| b.hover(move |s| s.bg(hover)))
                    .child(div().truncate().child(page.title.clone()))
                    .on_click(cx.listener(move |this, _, window, cx| this.select(i, window, cx))),
            );
        }
        let nav = div()
            .w(px(self.nav as f32))
            .h_full()
            .pr_2()
            .flex_none()
            .flex()
            .flex_col()
            .gap_2()
            .border_r_1()
            .border_color(kit.c("borderSoft"))
            .child(self.search.clone())
            .child(tree);
        let page = &self.pages[self.page];
        let mut body = div()
            .id(("settings-fields", self.page))
            .flex_1()
            .h_full()
            .min_w_0()
            .pl_4()
            .pr_1()
            .list_scroll_y(window, cx)
            .flex()
            .flex_col()
            .gap_2();
        if found {
            body = body
                .child(
                    div()
                        .text_size(px(15.))
                        .font_weight(FontWeight::BOLD)
                        .child(page.title.clone()),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(dim)
                        .mb_2()
                        .child(page.note),
                );
            if page.group == "layers"
                && let Some(panel) = &self.clouds
            {
                body = body.child(panel.clone());
            }
            if page.group == "environment" {
                body = self.environment_view(body, cx);
            }
            if page.group == "world" && page.fields.iter().any(|f| f.key == "clouds.blockiness") {
                use blockloom_core::clouds::Clouds;
                let mut row = div().flex_none().flex().items_center().gap_2();
                for (label, look) in [
                    (
                        "Soft stepped bank",
                        Clouds::soft_stepped_bank as fn() -> Clouds,
                    ),
                    ("Blocky bank", Clouds::blocky_bank),
                ] {
                    row = row.child(frame::button(kit, label, false).on_click(cx.listener(
                        move |this, _, window, cx| {
                            if model::cloud_preset(&mut this.pages[this.page], look()) {
                                this.select(this.page, window, cx);
                            }
                        },
                    )));
                }
                body = body.child(
                    row.child(
                        div()
                            .text_size(px(12.))
                            .text_color(dim)
                            .child("Fills in a stepped look. Apply to keep it."),
                    ),
                );
            }
            if matches!(page.group, "director" | "weather")
                && let Some(panel) = &self.director
            {
                body = match panel {
                    Ok(panel) => body.child(panel.clone()),
                    Err(e) => body.child(div().text_color(kit.c("danger")).child(e.clone())),
                };
            }
            if page.group == "input" {
                body = match &self.actions {
                    Ok(actions) => body.child(actions.clone()),
                    Err(error) => {
                        body.child(div().text_color(kit.c("danger")).child(error.clone()))
                    }
                };
            }
            let stacked = self.width - self.nav - 24. <= 360.;
            for (i, (item, input)) in page.fields.iter().zip(&self.inputs).enumerate() {
                if matches!(item.kind, Kind::Lighting) {
                    body = body.child(self.lighting_picker(i, item, input, window, cx));
                    continue;
                }
                let label = div()
                    .flex_none()
                    .when(!stacked, |b| b.w(px(150.)))
                    .child(item.label.clone());
                let value = div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(input.clone())
                    .when(matches!(item.key.as_str(), "icon" | "keystore"), |b| {
                        b.child(
                            frame::button(kit, "Browse", false)
                                .on_click(cx.listener(move |this, _, _, cx| this.browse(i, cx))),
                        )
                    });
                body = body.child(
                    div()
                        .flex_none()
                        .flex()
                        .gap_2()
                        .when(stacked, |b| b.flex_col())
                        .when(!stacked, |b| b.items_center())
                        .child(label)
                        .child(value),
                );
            }
        } else {
            body = body.child(div().text_color(dim).child("No matching settings."));
        }
        let footer = div()
            .flex_none()
            .flex()
            .items_center()
            .justify_end()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .text_color(kit.c("danger"))
                    .child(self.error.clone()),
            )
            .child(
                frame::button(kit, "Cancel", false)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Action::Cancel))),
            )
            .child(
                frame::button(kit, "Apply", true)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Action::Apply))),
            );
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap_3()
            .text_size(px(13.))
            .child(div().flex_1().min_h_0().flex().child(nav).child(body))
            .child(footer)
    }
}

impl Editor {
    pub(super) fn open_project_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal.is_some() || self.state["project"].is_null() {
            return;
        }
        let width = (f64::from(window.viewport_size().width) - 2. * frame::inset(window) - 32.)
            .clamp(420., 800.);
        let height = (f64::from(window.viewport_size().height) - 2. * frame::inset(window) - 132.)
            .clamp(200., 540.);
        let body = cx.new(|cx| Settings::new(self, width - 44., window, cx));
        let dialog = Dialog {
            title: "Project settings".into(),
            width,
            show_close: true,
            content_height: height,
            buttons: vec![],
        };
        let view = cx
            .new(|cx| StitchDialog::new(self.kit.clone(), dialog, body.clone().into(), window, cx));
        cx.subscribe_in(&body, window, |this, source, event: &Action, window, cx| {
            if matches!(event, Action::Apply) {
                let Some(commands) = source.update(cx, |form, cx| form.submit(this, window, cx))
                else {
                    return;
                };
                for (name, args) in commands {
                    this.request(name, args, cx);
                }
            }
            this.dismiss_dialog(window, cx);
        })
        .detach();
        self.show_dialog(view, Content::ProjectSettings, window, cx);
    }
}

// Import on Apply, using the exact project-relative name assigned by the asset pipeline.
pub(super) fn import_icon(backend: &blockloom_app::Backend, args: Value) -> Result<(), String> {
    let source = args["path"].as_str().unwrap_or_default();
    if !model::external_image(source) {
        return Err("Choose an image file that exists.".into());
    }
    let paths = backend.dispatch("import_assets", json!({"parent":"assets","paths":[source]}))?;
    let path = paths[0]
        .as_str()
        .ok_or("The image could not be imported. Choose another image.")?;
    backend.dispatch("set_project_icon", json!({"path":path}))?;
    Ok(())
}
