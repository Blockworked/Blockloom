//! A searchable settings tree. Keep binding drafts across page changes.
mod actions;
mod clouds;
mod director;
mod environment;
mod model;
mod picker;
mod soundscape;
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
    Apply(Option<soundscape::ScoreCheck>),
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
    picker: Option<picker::Picker>,
    soundscape: soundscape::SoundscapePage,
    clouds: Option<Entity<clouds::Panel>>,
    director: Option<Result<Entity<director::Panel>, String>>,
    director_source: Result<blockloom_core::director::Director, String>,
    search: Input,
    apply: FocusHandle,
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
        Kind::ArenaLayout => Control::Field(Field {
            text: setting.draft.clone(),
            enabled: true,
            multiline: true,
            no_wrap: true,
            mono: true,
            ..Default::default()
        }),
        Kind::Toggle => Control::Switch(Switch {
            checked: setting.draft == "true",
            enabled: true,
            ..Default::default()
        }),
        Kind::Lighting => field("", "Find a lighting asset"),
        Kind::Audio("wav") => field("", "Find a WAV file"),
        Kind::Audio(_) => field("", "Find a sound"),
        Kind::Choice(options) => Control::Combo(Combo {
            model: options.iter().map(|(_, label)| label.clone()).collect(),
            current_index: options
                .iter()
                .position(|(id, _)| *id == setting.draft)
                .unwrap_or(usize::MAX),
            placeholder_text: if setting.key == "room_preset" {
                "Custom"
            } else {
                "Select"
            }
            .into(),
            enabled: true,
            ..Default::default()
        }),
        _ => field(
            &setting.draft,
            match setting.key.as_str() {
                "keystore" => "Debug signing",
                "icon" => "Blockloom default",
                "applicationId" => "Generated from project name",
                "listeners" => "Actor names or IDs, separated by commas",
                "player" => "Actor name or ID",
                "message" => "When I receive",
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
        let height = if matches!(&spec, Control::Field(field) if field.multiline) {
            kit.painter().font_in(true, 13., 400).height.ceil() * 13. + 20.
        } else {
            32.
        };
        let mut c = StitchControl::new(spec, kit, window, cx);
        c.size = Some((width, height));
        c.set_accessible_name(Some(name.into()), cx);
        c
    })
}

impl Settings {
    fn new(
        editor: &Editor,
        width: f64,
        section: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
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
                    } else if this.pages[this.page].group == "soundscape"
                        && !this.query.is_empty()
                        && this.soundscape.find(&this.query)
                    {
                        this.select(this.page, window, cx);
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
            picker: None,
            soundscape: soundscape::SoundscapePage::new(project),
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
            apply: cx.focus_handle().tab_stop(true),
            query: String::new(),
            width,
            nav,
            error: String::new(),
        };
        let index = form
            .pages
            .iter()
            .position(|page| page.group == section)
            .unwrap_or(0);
        form.select(index, window, cx);
        form
    }

    fn select(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.picker = None;
        let new_page = self.page != index;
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
        if group == "soundscape" {
            self.prepare_soundscape(body_width, new_page, window, cx);
        }
        let fields = self.settings_fields(index);
        let mut inputs = Vec::with_capacity(fields.len());
        for (id, setting) in fields.iter().enumerate() {
            let width = if matches!(setting.kind, Kind::ArenaLayout) {
                if body_width >= 460. { 215. } else { body_width }
            } else if matches!(setting.kind, Kind::Lighting | Kind::Audio(_)) {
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
            cx.subscribe(&input, move |this, source, event: &ControlEvent, cx| {
                if this.page != index || this.inputs.get(id) != Some(&source) {
                    return;
                }
                if matches!(
                    this.settings_fields(index)[id].kind,
                    Kind::Lighting | Kind::Audio(_)
                ) {
                    if let ControlEvent::Edited(text) = event
                        && let Some(picker) = &mut this.picker
                        && picker.index == id
                    {
                        picker.query = text.trim().to_lowercase();
                        cx.notify();
                    }
                    return;
                }
                if !matches!(
                    event,
                    ControlEvent::Toggled(_) | ControlEvent::Edited(_) | ControlEvent::Selected(_)
                ) {
                    return;
                }
                let item = this.setting_mut(id);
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
                if group == "soundscape" {
                    this.soundscape.sync_room(id, &this.inputs, cx);
                    if matches!(event, ControlEvent::Selected(_)) {
                        this.picker = None;
                        this.soundscape.refresh_row(cx);
                    }
                }
                this.error.clear();
                cx.notify();
            })
            .detach();
            inputs.push(input);
        }
        self.inputs = inputs;
        cx.notify();
    }

    fn settings_fields(&self, index: usize) -> &[Setting] {
        if self.pages[index].group == "soundscape" {
            self.soundscape.fields()
        } else {
            &self.pages[index].fields
        }
    }

    fn arena_layout(&self, input: &Input, map: &str, cx: &mut Context<Self>) -> Div {
        use model::multiplayer::Layout;
        let mut buttons = div().flex().flex_wrap().gap_2();
        for (label, preset) in [
            ("Star ferry", Layout::StarFerry),
            ("Cooperative relay", Layout::Relay),
            ("Restore layout", Layout::Restore),
        ] {
            buttons = buttons.child(frame::button(&self.kit, label, false).on_click(cx.listener(
                move |this, _, window, cx| {
                    this.pages[this.page].draft_layout(preset);
                    this.select(this.page, window, cx);
                },
            )));
        }
        let hint = |text: &'static str| {
            div()
                .text_size(px(12.))
                .text_color(self.kit.c("textDim"))
                .child(text)
        };
        let width = self.width - self.nav - 24.;
        let mut layout = div().flex().items_center().gap_3().child(input.clone());
        if width >= 460. {
            let rows: Vec<_> = map.lines().take(13).collect();
            layout = layout.child(crate::arena::board(
                &self.kit,
                &rows,
                width as f32 - 232.,
                244.,
            ));
        }
        div()
            .flex_none()
            .flex()
            .flex_col()
            .gap_2()
            .child(div().font_weight(FontWeight::SEMIBOLD).child("Arena layout"))
            .child(buttons)
            .child(hint("Presets change the layout and cooperative play. Star ferry resets fill ticks to zero. Restore brings back all three saved values."))
            .child(hint("Enter 5 to 13 rows of equal width, 5 to 21 cells each. Use # for walls and . for floor. Place 1 and 2 once each and * at two or more star locations."))
            .child(hint("Give = and ~ one horizontal track each, at least two cells long. Hold a + pad for the chosen fill time to open every | barrier."))
            .child(layout)
    }

    fn setting_mut(&mut self, id: usize) -> &mut Setting {
        if self.pages[self.page].group == "soundscape" {
            &mut self.soundscape.fields_mut()[id]
        } else {
            &mut self.pages[self.page].fields[id]
        }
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
        checked: Option<&soundscape::ScoreCheck>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Vec<crate::backend::Command>> {
        if self.soundscape.applying {
            return None;
        }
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
            let result = if group == "soundscape" {
                match self.soundscape.prepare(project, &self.folder, checked) {
                    Ok(soundscape::Submission::Ready(cmds)) => Ok(cmds),
                    Ok(soundscape::Submission::Check(score)) => {
                        self.run_score_check(score, true, cx);
                        return None;
                    }
                    Err(error) => Err(error),
                }
            } else if group == "environment" {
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
                    if matches!(
                        group,
                        "checkpoint_enable" | "checkpoint" | "checkpoint_script"
                    ) && !cmds.is_empty()
                        && editor.state["running"] == true =>
                {
                    self.error =
                        "Checkpoint room is running: stop Play before changing its settings."
                            .into();
                    cx.notify();
                    return None;
                }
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
        if commands.len() > 1
            && commands
                .iter()
                .any(|(name, _)| *name == "enable_checkpoint_scene")
        {
            self.error =
                "Other settings changed: apply and save them before enabling checkpoints.".into();
            cx.notify();
            return None;
        }
        if let Err(error) = model::multiplayer::check_batch(
            project,
            editor.state["running"] == true || editor.arena.is_some(),
            &commands,
        ) {
            self.error = error;
            cx.notify();
            return None;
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
                        .flex_none()
                        .text_size(px(15.))
                        .font_weight(FontWeight::BOLD)
                        .child(page.title.clone()),
                )
                .child(
                    div()
                        .flex_none()
                        .text_size(px(12.))
                        .text_color(dim)
                        .mb_2()
                        .child(page.display_note()),
                );
            if page.group == "soundscape" {
                body = self.soundscape_header(body, cx);
            }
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
            for (i, (item, input)) in self
                .settings_fields(self.page)
                .iter()
                .zip(&self.inputs)
                .enumerate()
            {
                if !page.visible(&item.key)
                    || (page.group == "soundscape" && !self.soundscape.visible(&item.key))
                {
                    continue;
                }
                if matches!(item.kind, Kind::ArenaLayout) {
                    body = body.child(self.arena_layout(input, &item.draft, cx));
                    continue;
                }
                if matches!(item.kind, Kind::Lighting | Kind::Audio(_)) {
                    body = body.child(self.asset_picker(i, item, input, window, cx));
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
                    .text_color(if self.soundscape.applying {
                        dim
                    } else {
                        kit.c("danger")
                    })
                    .child(if self.soundscape.applying {
                        "Checking score stems".into()
                    } else {
                        self.error.clone()
                    }),
            )
            .child(
                frame::button(kit, "Cancel", false)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Action::Cancel))),
            )
            .child(
                frame::button(kit, "Apply", true)
                    .track_focus(&self.apply)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Action::Apply(None)))),
            );
        div()
            .tab_group()
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape"
                    && let Some(picker) = this.picker.take()
                {
                    this.inputs[picker.index].focus_handle(cx).focus(window, cx);
                    cx.notify();
                    cx.stop_propagation();
                    return;
                }
                if event.keystroke.key != "tab" {
                    return;
                }
                let search = this.search.focus_handle(cx);
                match event.keystroke.modifiers.shift {
                    true if search.is_focused(window) => this.apply.focus(window, cx),
                    false if this.apply.is_focused(window) => search.focus(window, cx),
                    true => window.focus_prev(cx),
                    false => window.focus_next(cx),
                }
                cx.stop_propagation();
            }))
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
        self.project_settings_section("", window, cx);
    }

    pub(super) fn project_settings_section(
        &mut self,
        section: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.modal.is_some() || self.state["project"].is_null() {
            return;
        }
        let width = (f64::from(window.viewport_size().width) - 2. * frame::inset(window) - 32.)
            .clamp(420., 800.);
        let height = (f64::from(window.viewport_size().height) - 2. * frame::inset(window) - 132.)
            .clamp(200., 540.);
        let body = cx.new(|cx| Settings::new(self, width - 44., section, window, cx));
        let dialog = Dialog {
            title: "Project settings".into(),
            width,
            show_close: true,
            content_height: height,
            buttons: vec![],
        };
        let view = cx.new(|cx| {
            let mut dialog =
                StitchDialog::new(self.kit.clone(), dialog, body.clone().into(), window, cx);
            dialog.focus_on_open(body.read(cx).search.focus_handle(cx));
            dialog
        });
        let dialog_id = view.entity_id();
        cx.subscribe_in(
            &body,
            window,
            move |this, source, event: &Action, window, cx| {
                if this
                    .modal
                    .as_ref()
                    .is_none_or(|modal| modal.view.entity_id() != dialog_id)
                {
                    return;
                }
                if let Action::Apply(checked) = event {
                    let Some(commands) = source.update(cx, |form, cx| {
                        form.submit(this, checked.as_ref(), window, cx)
                    }) else {
                        return;
                    };
                    for (name, args) in commands {
                        this.request(name, args, cx);
                    }
                }
                this.dismiss_dialog(window, cx);
            },
        )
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
