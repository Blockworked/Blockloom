//! Actor and data actions, custom block definitions and canvas details.
use crate::{Editor, backend::Command, edits::blocks};
use blockstitch_gpui::list_scroll::ListScroll;
use blockstitch_gpui::{
    canvas::CanvasEvent,
    controls::{ControlEvent, StitchControl},
    definition::{DefinitionEvent, StitchDefinition},
    palette::PaletteEvent,
    popups::{DialogEvent, StitchDialog},
};
use blockstitch_view::{
    controls::{Check, Control, Field},
    popups::Dialog,
};
use gpui::{prelude::*, *};
use serde_json::{Value, json};

#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub enum Action {
    Create(&'static str),
    RenameVariable(String),
    DeleteVariable(String),
    DeleteActor(String, String),
    RenameActor(String, String),
    /// Paste a teammate's invite to edit their project together.
    JoinEdit,
    /// The invite to send, once shared.
    Invite(String),
}

impl Action {
    fn submit(&self, name: &str, shared: bool) -> Command {
        match self {
            Self::Create(noun) => (
                match *noun {
                    "list" => "create_list",
                    "dict" => "create_dict",
                    _ => "create_variable",
                },
                json!({"name":name,"scope":if shared{"global"}else{"actor"}}),
            ),
            Self::RenameVariable(old) => ("rename_variable", json!({"oldName":old,"newName":name})),
            Self::DeleteVariable(old) => ("delete_variable", json!({"name":old})),
            Self::DeleteActor(id, _) => ("remove_actor", json!({"actorId":id})),
            Self::RenameActor(id, _) => ("rename_actor", json!({"actorId":id,"name":name})),
            Self::JoinEdit => ("join_edit", json!({"invite":name})),
            Self::Invite(_) => ("coedit_status", json!({})),
        }
    }
}

pub(super) struct Body {
    text: Option<String>,
    field: Option<Entity<StitchControl>>,
    share: Option<Entity<StitchControl>>,
}

impl Render for Body {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap_2()
            .text_size(px(14.))
            .size_full()
            .children(
                self.text
                    .as_ref()
                    .map(|text| div().w_full().truncate().child(text.clone())),
            )
            .children(self.field.clone())
            .children(self.share.clone())
    }
}

pub struct Modal {
    pub view: Entity<StitchDialog>,
    content: Content,
}

pub(super) enum Content {
    #[cfg(not(target_arch = "wasm32"))]
    Art(Entity<crate::assets::Art>),
    #[cfg(not(target_arch = "wasm32"))]
    Plugins(Entity<crate::plugins::Plugins>),
    #[cfg(not(target_arch = "wasm32"))]
    Scripts(Entity<crate::scripts::Scripts>),
    #[cfg(not(target_arch = "wasm32"))]
    Scene(Entity<crate::scene_tools::Form>),
    #[cfg(not(target_arch = "wasm32"))]
    Simulation(Entity<crate::simulation::Panel>),
    #[cfg(not(target_arch = "wasm32"))]
    AppSettings(Entity<crate::app_settings::Settings>),
    #[cfg(not(target_arch = "wasm32"))]
    ProjectSettings,
    #[cfg(not(target_arch = "wasm32"))]
    Commands,
    #[cfg(not(target_arch = "wasm32"))]
    CreatureKit(Entity<crate::creature_kit::Panel>),
    #[cfg(not(target_arch = "wasm32"))]
    Layout(Entity<crate::layout::Panel>),
    #[cfg(not(target_arch = "wasm32"))]
    Skill(Entity<crate::skill_lab::Panel>),
    #[cfg(not(target_arch = "wasm32"))]
    Mcp(Entity<crate::mcp_ui::Panel>),
    #[cfg(not(target_arch = "wasm32"))]
    Multiplayer(Entity<crate::multiplayer::Panel>),
    #[cfg(not(target_arch = "wasm32"))]
    Build(Entity<crate::build_game::BuildForm>),
    #[cfg(not(target_arch = "wasm32"))]
    Publish(Entity<crate::publish::Form>),
    Form {
        body: Entity<Body>,
        action: Action,
    },
    Definition(Entity<StitchDefinition>),
    Details(Option<Value>),
}

#[cfg(not(target_arch = "wasm32"))]
impl Modal {
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn sync_multiplayer(&self, state: &Value, cx: &mut App) {
        if let Content::Multiplayer(panel) = &self.content {
            panel.update(cx, |panel, cx| panel.sync(state, cx));
        }
    }
    pub(super) fn fit_content(&self, window: &Window, cx: &mut App) {
        let size = match &self.content {
            Content::Art(_) => crate::assets::Art::size(window),
            Content::Simulation(_) => crate::simulation::Panel::size(window),
            Content::CreatureKit(_) => crate::creature_kit::size(window),
            Content::Layout(_) => crate::layout::size(window),
            _ => return,
        };
        let spec = &self.view.read(cx).spec;
        if size != (spec.width, spec.content_height) {
            self.view.update(cx, |view, cx| {
                (view.spec.width, view.spec.content_height) = size;
                cx.notify();
            });
        }
    }

    pub(super) fn is_art(&self, source: &Entity<crate::assets::Art>) -> bool {
        matches!(&self.content, Content::Art(body) if body == source)
    }

    pub(super) fn creature_kit(&self) -> Option<&Entity<crate::creature_kit::Panel>> {
        match &self.content {
            Content::CreatureKit(form) => Some(form),
            _ => None,
        }
    }

    pub(super) fn skill_reply(&self, id: u64, result: Result<Value, String>, cx: &mut App) {
        if let Content::Skill(panel) = &self.content {
            panel.update(cx, |p, cx| p.reply(id, result, cx));
        }
    }
    pub(super) fn layout(&self) -> Option<&Entity<crate::layout::Panel>> {
        match &self.content {
            Content::Layout(panel) => Some(panel),
            _ => None,
        }
    }

    pub(super) fn sync_layout(&self, state: &Value, cx: &mut App) {
        if let Some(panel) = self.layout() {
            panel.update(cx, |form, cx| form.sync(state, cx));
        }
    }

    pub(super) fn mcp_reply(
        &self,
        token: u64,
        result: Result<Value, String>,
        cx: &mut Context<Editor>,
    ) {
        if let Content::Mcp(body) = &self.content {
            body.update(cx, |body, cx| body.receive(token, result, cx));
        }
    }
}

impl Render for blocks::Details {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("block-details")
            .size_full()
            .list_scroll_y(window, cx)
            .text_size(px(13.))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.name.clone()),
            )
            .child(
                div()
                    .my_2()
                    .font_family(blockstitch_gpui::label::mono_family())
                    .text_size(px(12.))
                    .child(self.identifier.clone()),
            )
            .child(self.description.clone())
    }
}

impl Editor {
    pub fn open_dialog(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal.is_some() {
            return;
        }
        let (title, ok, initial, help) = match &action {
            Action::Create(noun) => (format!("Make a {noun}"), "Create", Some(""), None),
            Action::RenameVariable(old) => {
                ("Rename variable".into(), "Rename", Some(old.as_str()), None)
            }
            Action::RenameActor(_, old) => {
                ("Rename actor".into(), "Rename", Some(old.as_str()), None)
            }
            Action::DeleteActor(_, name) => (
                "Delete actor?".into(),
                "Delete",
                None,
                Some(format!("Delete “{name}” and its scripts?")),
            ),
            Action::DeleteVariable(name) => (
                "Delete variable?".into(),
                "Delete",
                None,
                Some(format!("Delete “{name}” from the project?")),
            ),
            Action::JoinEdit => (
                "Join a shared project".into(),
                "Join",
                Some(""),
                Some("Your open project becomes the shared one.".into()),
            ),
            Action::Invite(invite) => (
                "Share for editing".into(),
                "Copy invite",
                Some(invite.as_str()),
                Some("Anyone with this invite can edit this project.".into()),
            ),
        };
        let placeholder = match &action {
            Action::JoinEdit => "Invite",
            _ => "Name",
        };
        let shared = matches!(action, Action::Create(_));
        let field = initial.map(|text| {
            cx.new(|cx| {
                let mut field = StitchControl::new(
                    Control::Field(Field {
                        text: text.to_owned(),
                        placeholder_text: placeholder.into(),
                        enabled: true,
                        ..Default::default()
                    }),
                    self.kit.clone(),
                    window,
                    cx,
                );
                field.size = Some((336., 32.));
                field.set_accessible_name(Some(placeholder.into()), cx);
                field
            })
        });
        let share = shared.then(|| {
            cx.new(|cx| {
                StitchControl::new(
                    Control::Check(Check {
                        enabled: true,
                        text: "Share with every actor".into(),
                        ..Default::default()
                    }),
                    self.kit.clone(),
                    window,
                    cx,
                )
            })
        });
        let spec = Dialog {
            title,
            show_close: true,
            width: 380.,
            content_height: if shared || matches!(action, Action::JoinEdit | Action::Invite(_)) {
                70.
            } else {
                34.
            },
            buttons: vec![("Cancel".into(), false), (ok.into(), initial.is_some())],
        };
        let body = cx.new(|_| Body {
            text: help,
            field: field.clone(),
            share,
        });
        let view = cx.new(|cx| {
            let mut d = StitchDialog::new(self.kit.clone(), spec, body.clone().into(), window, cx);
            if let Some(field) = &field {
                d.focus_on_open(field.focus_handle(cx));
                d.set_button_enabled(1, initial.is_some_and(|s| !s.trim().is_empty()), cx);
            } else {
                d.set_button_danger(1, true, cx);
            }
            d
        });
        if let Some(field) = field {
            cx.subscribe_in(
                &field,
                window,
                |this, source, event: &ControlEvent, window, cx| {
                    let Some(Modal {
                        view,
                        content: Content::Form { body, .. },
                    }) = &this.modal
                    else {
                        return;
                    };
                    if body.read(cx).field.as_ref() != Some(source) {
                        return;
                    }
                    match event {
                        ControlEvent::Edited(name) => view.update(cx, |d, cx| {
                            d.set_button_enabled(1, !name.trim().is_empty(), cx)
                        }),
                        ControlEvent::Accepted => this.submit_dialog(window, cx),
                        _ => {}
                    }
                },
            )
            .detach();
        }
        self.show_dialog(view, Content::Form { body, action }, window, cx);
    }

    pub(super) fn show_dialog(
        &mut self,
        view: Entity<StitchDialog>,
        content: Content,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.subscribe_in(
            &view,
            window,
            |this, source, event: &DialogEvent, window, cx| {
                let Some(modal) = this.modal.as_ref().filter(|m| m.view == *source) else {
                    return;
                };
                match (event, &modal.content) {
                    #[cfg(not(target_arch = "wasm32"))]
                    (_, Content::Art(body)) => body.update(cx, |body, cx| body.cancel(cx)),
                    #[cfg(not(target_arch = "wasm32"))]
                    (_, Content::Simulation(panel)) => {
                        panel.update(cx, |panel, cx| panel.cancel(cx))
                    }
                    #[cfg(not(target_arch = "wasm32"))]
                    (_, Content::CreatureKit(form)) if form.read(cx).applying() => {}
                    #[cfg(not(target_arch = "wasm32"))]
                    (_, Content::Layout(form)) if form.read(cx).applying() => {}
                    #[cfg(not(target_arch = "wasm32"))]
                    (_, Content::Publish(form)) if form.read(cx).committing() => {}
                    #[cfg(not(target_arch = "wasm32"))]
                    (_, Content::Build(form)) if form.read(cx).busy() => {}
                    #[cfg(not(target_arch = "wasm32"))]
                    (_, Content::AppSettings(form)) if form.read(cx).writing() => {}
                    #[cfg(not(target_arch = "wasm32"))]
                    (_, Content::Plugins(form)) if form.read(cx).applying() => {}
                    #[cfg(not(target_arch = "wasm32"))]
                    (_, Content::Scripts(form)) => form.update(cx, |s, cx| s.close(cx)),
                    #[cfg(not(target_arch = "wasm32"))]
                    (_, Content::Scene(form)) if form.read(cx).busy() => {}
                    (DialogEvent::Button(1), Content::Form { .. }) => {
                        this.submit_dialog(window, cx)
                    }
                    (DialogEvent::Button(1), Content::Details(Some(def))) => {
                        let def = def.clone();
                        this.modal = None;
                        this.open_definition(Some(&def), window, cx);
                    }
                    _ => this.dismiss_dialog(window, cx),
                }
            },
        )
        .detach();
        self.modal = Some(Modal { view, content });
        cx.notify();
    }

    pub(super) fn dismiss_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.modal = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn submit_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Modal {
            content: Content::Form { body, action },
            ..
        }) = &self.modal
        else {
            return;
        };
        let body = body.read(cx);
        let name = body
            .field
            .as_ref()
            .and_then(|f| f.read(cx).text())
            .unwrap_or_default();
        if body.field.is_some() && name.trim().is_empty() {
            return;
        }
        let shared = body
            .share
            .as_ref()
            .is_some_and(|f| matches!(&f.read(cx).control,Control::Check(c) if c.checked));
        if let Action::Invite(invite) = action {
            cx.write_to_clipboard(ClipboardItem::new_string(invite.clone()));
            self.dismiss_dialog(window, cx);
            return;
        }
        let (cmd, args) = action.submit(name.trim(), shared);
        self.dismiss_dialog(window, cx);
        self.request(cmd, args, cx);
    }

    fn open_definition(
        &mut self,
        def: Option<&Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.modal.is_some() {
            return;
        }
        let viewport = window.viewport_size();
        let spec = Dialog {
            title: if def.is_some() {
                "Edit block"
            } else {
                "Make a block"
            }
            .into(),
            show_close: true,
            width: (f64::from(viewport.width) - 32.).clamp(360., 720.),
            content_height: (f64::from(viewport.height) - 116.).clamp(480., 676.),
            buttons: vec![],
        };
        let size = (spec.width - 44., spec.content_height);
        let editor = cx.new(|cx| {
            StitchDefinition::new(self.kit.clone(), blocks::definition(def), size, size, cx)
        });
        let view = cx
            .new(|cx| StitchDialog::new(self.kit.clone(), spec, editor.clone().into(), window, cx));
        cx.subscribe_in(
            &editor,
            window,
            |this, source, event: &DefinitionEvent, window, cx| {
                let Some(Modal {
                    content: Content::Definition(active),
                    ..
                }) = &this.modal
                else {
                    return;
                };
                if active != source {
                    return;
                }
                let DefinitionEvent::Sent(sent) = event;
                match blocks::command(sent) {
                    Ok(command) => {
                        this.dismiss_dialog(window, cx);
                        if let Some((cmd, args)) = command {
                            this.request(cmd, args, cx);
                        }
                    }
                    Err(error) => source.update(cx, |editor, cx| {
                        editor.d.fail(&error);
                        cx.notify();
                    }),
                }
            },
        )
        .detach();
        self.show_dialog(view, Content::Definition(editor), window, cx);
    }

    fn dialog_editor(&self) -> Option<&Entity<blockstitch_gpui::editor::StitchEditor>> {
        #[cfg(target_arch = "wasm32")]
        {
            Some(&self.editor)
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.editor.as_ref().map(|(_, editor)| editor)
        }
    }

    fn set_mix(&self, id: &str, expanded: bool, cx: &mut Context<Self>) {
        let Some(editor) = self.dialog_editor() else {
            return;
        };
        #[cfg(target_arch = "wasm32")]
        let inputs = &self.inputs;
        #[cfg(not(target_arch = "wasm32"))]
        let inputs = &self.plugins.inputs;
        inputs.set_mix(id, expanded);
        let canvas = editor.read(cx).canvas.clone();
        let palette = editor.read(cx).palette.clone();
        canvas.update(cx, |c, cx| c.refresh_suggestions(cx));
        palette.update(cx, |p, cx| {
            p.invalidate_catalog();
            cx.notify();
        });
    }

    pub(crate) fn canvas_dialog(
        &mut self,
        event: &CanvasEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if let CanvasEvent::PieceActionRequested { action, at } = event
            && let Some((_, expanded)) = crate::palette::mix_request(action)
            && let Some(id) = at.instruction["id"].as_str()
        {
            self.set_mix(id, expanded, cx);
            return true;
        }
        let (CanvasEvent::Menu(menu), Some(editor)) = (event, self.dialog_editor()) else {
            return false;
        };
        let definitions = &editor.read(cx).canvas.read(cx).document().definitions;
        let Some(request) = blocks::request(menu, definitions) else {
            return false;
        };
        if self.modal.is_none() {
            match request {
                blocks::Request::Edit(Some(def)) => self.open_definition(Some(&def), window, cx),
                blocks::Request::Edit(None) => {
                    self.error = Some(
                        "Block definition missing: open the actor that defines this block".into(),
                    );
                    cx.notify();
                }
                blocks::Request::Details(details, def) => {
                    self.show_details(details, def, window, cx)
                }
            }
        }
        true
    }

    fn show_details(
        &mut self,
        details: blocks::Details,
        def: Option<Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut buttons = vec![("Close".into(), false)];
        if def.is_some() {
            buttons.push(("Edit block".into(), true));
        }
        let spec = Dialog {
            title: "Details".into(),
            show_close: true,
            width: 438.,
            content_height: if details.description.is_empty() {
                60.
            } else {
                122.
            },
            buttons,
        };
        let body = cx.new(|_| details);
        let view = cx.new(|cx| StitchDialog::new(self.kit.clone(), spec, body.into(), window, cx));
        self.show_dialog(view, Content::Details(def), window, cx);
    }

    pub fn palette_event(
        &mut self,
        event: &PaletteEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let PaletteEvent::Action(name) = event
            && let Some((ty, expanded)) = crate::palette::mix_request(name)
        {
            self.set_mix(&format!("palette-{ty}"), expanded, cx);
            return;
        }
        let action = match event {
            // Remove the first-script hint while dragging over the empty canvas.
            PaletteEvent::DragStarted { .. }
            | PaletteEvent::DragEnded(_)
            | PaletteEvent::DragCanceled => {
                cx.notify();
                return;
            }
            PaletteEvent::Action(name) => match name.as_str() {
                "makeBlock" => return self.open_definition(None, window, cx),
                "makeVariable" => Action::Create("variable"),
                "makeList" => Action::Create("list"),
                "makeDict" => Action::Create("dict"),
                _ => return,
            },
            PaletteEvent::RenameVariableRequested(name) => Action::RenameVariable(name.clone()),
            PaletteEvent::DeleteVariableRequested(name) => Action::DeleteVariable(name.clone()),
            PaletteEvent::CollectionShown { .. } => {
                if let Some(editor) = self.dialog_editor()
                    && let Some((cmd, args)) = crate::edits::palette_command(
                        event,
                        editor.read(cx).canvas.read(cx).document(),
                    )
                {
                    self.request(cmd, args, cx);
                }
                return;
            }
            _ => return,
        };
        self.open_dialog(action, window, cx);
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Modal {
    pub(super) fn script_reply(&self, token: u64, result: Result<Value, String>, cx: &mut App) {
        if let Content::Scripts(form) = &self.content {
            form.update(cx, |form, cx| form.reply(token, result, cx));
        }
    }

    pub(super) fn scene_reply(&self, token: u64, result: Result<Value, String>, cx: &mut App) {
        match &self.content {
            Content::Scene(form) => form.update(cx, |form, cx| form.reply(token, result, cx)),
            Content::Simulation(panel) => {
                panel.update(cx, |panel, cx| panel.reply(token, result, cx))
            }
            _ => {}
        }
    }

    pub(super) fn plugin_reply(&self, token: u64, result: Result<Value, String>, cx: &mut App) {
        if let Content::Plugins(form) = &self.content {
            form.update(cx, |form, cx| form.receive(token, result, cx));
        }
    }

    pub(super) fn loom_reply(&self, token: u64, result: Result<Value, String>, cx: &mut App) {
        if let Content::Publish(form) = &self.content {
            form.update(cx, |form, cx| form.receive(token, result, cx));
        }
    }

    pub(super) fn build_reply(&self, reply: crate::build_game::Reply, cx: &mut App) {
        if let Content::Build(form) = &self.content {
            form.update(cx, |form, cx| form.receive(reply, cx));
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Editor {
    pub(super) fn open_publish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::publish::{Dismiss, Form};
        if !crate::publish::enabled()
            || self.modal.is_some()
            || self.state["running"] == true
            || !self.state["project_path"].is_string()
        {
            return;
        }
        let width =
            (f64::from(window.viewport_size().width) - 2. * crate::frame::inset(window) - 32.)
                .clamp(300., 560.);
        let height =
            (f64::from(window.viewport_size().height) - 2. * crate::frame::inset(window) - 132.)
                .clamp(180., 452.);
        let body = cx.new(|cx| Form::new(self, width - 44., window, cx));
        let spec = Dialog {
            title: "Publish to Loom".into(),
            width,
            show_close: false,
            content_height: height,
            buttons: vec![],
        };
        let view =
            cx.new(|cx| StitchDialog::new(self.kit.clone(), spec, body.clone().into(), window, cx));
        cx.subscribe_in(&body, window, |this, source, _: &Dismiss, window, cx| {
            if matches!(this.modal.as_ref().map(|m| &m.content), Some(Content::Publish(active)) if active == source) {
                this.dismiss_dialog(window, cx);
            }
        }).detach();
        self.show_dialog(view, Content::Publish(body), window, cx);
    }

    pub(super) fn open_build(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::build_game::{BuildForm, Dismiss};
        if self.modal.is_some() || self.state["project"].is_null() {
            return;
        }
        let width =
            (f64::from(window.viewport_size().width) - 2. * crate::frame::inset(window) - 32.)
                .clamp(300., 524.);
        let height =
            (f64::from(window.viewport_size().height) - 2. * crate::frame::inset(window) - 132.)
                .clamp(180., 572.);
        let body = cx.new(|cx| BuildForm::new(self, width - 44., window, cx));
        let spec = Dialog {
            title: "Build a game".into(),
            width,
            show_close: false,
            content_height: height,
            buttons: vec![],
        };
        let view =
            cx.new(|cx| StitchDialog::new(self.kit.clone(), spec, body.clone().into(), window, cx));
        cx.subscribe_in(&body, window, |this, source, _: &Dismiss, window, cx| {
            if matches!(this.modal.as_ref().map(|m| &m.content), Some(Content::Build(active)) if active == source) {
                this.dismiss_dialog(window, cx);
            }
        }).detach();
        self.show_dialog(view, Content::Build(body), window, cx);
    }
}
