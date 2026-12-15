//! Project actions that need an actor or collection name.
use crate::{Editor, backend::Command};
use blockstitch_gpui::{
    controls::{ControlEvent, StitchControl},
    palette::PaletteEvent,
    popups::{DialogEvent, StitchDialog},
};
use blockstitch_view::{
    controls::{Check, Control, Field},
    popups::Dialog,
};
use gpui::{prelude::*, *};
use serde_json::json;

pub enum Action {
    Create(&'static str),
    RenameVariable(String),
    DeleteVariable(String),
    DeleteActor(String, String),
    RenameActor(String, String),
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
        }
    }
}

struct Body {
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
    body: Entity<Body>,
    action: Action,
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
        };
        let shared = matches!(action, Action::Create(_));
        let field = initial.map(|text| {
            cx.new(|cx| {
                let mut field = StitchControl::new(
                    Control::Field(Field {
                        text: text.to_owned(),
                        placeholder_text: "Name".into(),
                        enabled: true,
                        ..Default::default()
                    }),
                    self.kit.clone(),
                    window,
                    cx,
                );
                field.size = Some((336., 32.));
                field.set_accessible_name(Some("Name".into()), cx);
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
            content_height: if shared { 70. } else { 34. },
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
                    let Some(modal) = &this.modal else {
                        return;
                    };
                    if modal.body.read(cx).field.as_ref() != Some(source) {
                        return;
                    }
                    match event {
                        ControlEvent::Edited(name) => modal.view.update(cx, |d, cx| {
                            d.set_button_enabled(1, !name.trim().is_empty(), cx)
                        }),
                        ControlEvent::Accepted => this.submit_dialog(window, cx),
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
                if !this.modal.as_ref().is_some_and(|m| m.view == *source) {
                    return;
                }
                if *event == DialogEvent::Button(1) {
                    this.submit_dialog(window, cx);
                } else {
                    this.modal = None;
                    this.focus.focus(window, cx);
                    cx.notify();
                }
            },
        )
        .detach();
        self.modal = Some(Modal { view, body, action });
        cx.notify();
    }
    fn submit_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(modal) = &self.modal else {
            return;
        };
        let body = modal.body.read(cx);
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
        let (cmd, args) = modal.action.submit(name.trim(), shared);
        self.modal = None;
        self.focus.focus(window, cx);
        self.request(cmd, args, cx);
        cx.notify();
    }
    pub fn palette_event(
        &mut self,
        event: &PaletteEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let action = match event {
            PaletteEvent::Action(name) => match name.as_str() {
                "makeVariable" => Action::Create("variable"),
                "makeList" => Action::Create("list"),
                "makeDict" => Action::Create("dict"),
                _ => return,
            },
            PaletteEvent::RenameVariableRequested(name) => Action::RenameVariable(name.clone()),
            PaletteEvent::DeleteVariableRequested(name) => Action::DeleteVariable(name.clone()),
            PaletteEvent::CollectionShown { .. } => {
                if let Some((_, editor)) = &self.editor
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
