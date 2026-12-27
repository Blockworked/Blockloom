//! The two creation tools share modal focus, file handling and tray selection.
use super::{
    art_file::{Loaded, Target},
    drawing::Drawing,
    model_builder::ModelBuilder,
};
use crate::{Editor, dialogs::Content, frame, workspace::PanelId};
use blockstitch_gpui::{controls::Kit, popups::StitchDialog};
use blockstitch_view::popups::Dialog;
use gpui::{prelude::*, *};
use serde_json::{Value, json};
use std::rc::Rc;

pub(super) enum ArtEvent {
    Save {
        name: String,
        source: Value,
        bytes: Vec<u8>,
    },
    Close,
}
enum Tool {
    Drawing(Entity<Drawing>),
    Model(Entity<ModelBuilder>),
}
pub(crate) struct Art {
    tool: Tool,
    kit: Rc<Kit>,
    error: Option<String>,
    saving: bool,
    target: Target,
}
enum Done {
    Saved(String),
    Closed,
}
impl EventEmitter<Done> for Art {}

impl Art {
    pub(crate) fn size(window: &Window) -> (f64, f64) {
        let inset = 2. * frame::inset(window);
        let size = window.viewport_size();
        (
            (f64::from(size.width) - inset - 16.).clamp(320., 1520.),
            (f64::from(size.height) - inset - 52.).clamp(220., 1024.),
        )
    }
    pub(crate) fn cancel(&mut self, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        match &self.tool {
            Tool::Drawing(view) => view.update(cx, |v, cx| v.cancel(cx)),
            Tool::Model(view) => view.update(cx, |v, cx| v.cancel(cx)),
        }
    }
    fn handle(&mut self, event: &ArtEvent, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let ArtEvent::Save {
            name,
            source,
            bytes,
        } = event
        else {
            cx.emit(Done::Closed);
            return;
        };
        self.saving = true;
        self.error = None;
        cx.notify();
        let target = self.target.clone();
        let (name, source, bytes) = (name.clone(), source.clone(), bytes.clone());
        let save = cx
            .background_executor()
            .spawn(async move { target.save(&name, &source, bytes) });
        cx.spawn(async move |this, cx| {
            let result = save.await;
            let _ = this.update(cx, |this, cx| {
                this.saving = false;
                match result {
                    Ok(path) => cx.emit(Done::Saved(path)),
                    Err(e) => this.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for Art {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let view: AnyView = match &self.tool {
            Tool::Drawing(v) => v.clone().into(),
            Tool::Model(v) => v.clone().into(),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .relative()
            .overflow_hidden()
            .when_some(self.error.clone(), |s, e| {
                s.child(div().text_color(self.kit.c("danger")).child(e))
            })
            .child(div().flex_1().min_h_0().child(view))
            .when(self.saving, |s| {
                s.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .occlude()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(self.kit.c("panel").opacity(0.85))
                        .child("Saving asset…"),
                )
            })
    }
}

impl Editor {
    pub(crate) fn show_asset(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = blockloom_core::assets::normalize(path) else {
            return;
        };
        self.reveal_dock_panel(PanelId::Assets, window, cx);
        self.ensure_assets(window, cx).update(cx, |panel, cx| {
            if !panel.busy() {
                panel.go(blockloom_core::assets::parent_of(&path), cx);
                panel.selected = path;
                cx.notify();
            }
        });
    }

    pub(crate) fn new_art(&mut self, model: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.open_art(model, None, None, window, cx);
    }

    pub(crate) fn open_art(
        &mut self,
        model: bool,
        path: Option<String>,
        assignment: Option<Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.state["project_path"].as_str() else {
            return;
        };
        if self.modal.is_some() || self.checkout_pending.is_some() {
            return;
        }
        if self.state["running"] == true || self.state["paused"] == true {
            self.error = Some("Playback active: stop the game before editing assets.".into());
            cx.notify();
            return;
        }
        let folder = self
            .assets
            .as_ref()
            .map(|a| a.read(cx).folder.clone())
            .unwrap_or_default();
        let target = Target::new(root.into(), folder, model);
        let root = root.to_owned();
        let task = cx
            .background_executor()
            .spawn(async move { target.load(path) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.state["project_path"] != root
                    || this.modal.is_some()
                    || this.checkout_pending.is_some()
                    || this.state["running"] == true
                    || this.state["paused"] == true
                {
                    return;
                }
                match result {
                    Ok(mut loaded) => {
                        if let Some(target) = &assignment
                            && let Some(actor) = this.state["project"]["actors"]
                                .as_array()
                                .and_then(|actors| {
                                    actors.iter().find(|a| a["id"] == target["actorId"])
                                })
                            && let Some(name) = actor["name"].as_str()
                            && name.len() <= 224
                            && blockloom_core::assets::is_valid_name(name)
                        {
                            loaded.name = name.into();
                        }
                        this.show_art(loaded, assignment, window, cx)
                    }
                    Err(e) => {
                        this.error = Some(e);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn show_art(
        &mut self,
        loaded: Loaded,
        assignment: Option<Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let kit = self.kit.clone();
        let target = loaded.target.clone();
        let assign = assignment.is_some();
        let body = cx.new(|cx: &mut Context<Art>| {
            let tool = if target.model {
                let view = cx.new(|cx| ModelBuilder::new(loaded, assign, kit.clone(), window, cx));
                cx.subscribe(&view, |this, _, ev, cx| this.handle(ev, cx))
                    .detach();
                Tool::Model(view)
            } else {
                let view = cx.new(|cx| Drawing::new(loaded, assign, kit.clone(), window, cx));
                cx.subscribe(&view, |this, _, ev, cx| this.handle(ev, cx))
                    .detach();
                Tool::Drawing(view)
            };
            Art {
                tool,
                kit: kit.clone(),
                saving: false,
                error: None,
                target,
            }
        });
        let focus = match &body.read(cx).tool {
            Tool::Drawing(v) => v.focus_handle(cx),
            Tool::Model(v) => v.focus_handle(cx),
        };
        let (width, content_height) = Art::size(window);
        let spec = Dialog {
            title: String::new(),
            width,
            content_height,
            show_close: false,
            buttons: vec![],
        };
        let view = cx.new(|cx| StitchDialog::new(kit, spec, body.clone().into(), window, cx));
        view.update(cx, |v, _| v.focus_on_open(focus));
        cx.subscribe_in(
            &body,
            window,
            move |this, source, event: &Done, window, cx| {
                if !this.modal.as_ref().is_some_and(|m| m.is_art(source)) {
                    return;
                }
                this.dismiss_dialog(window, cx);
                if let Done::Saved(path) = event {
                    this.request("resource_index", json!({}), cx);
                    this.request("reimport_assets", json!({"paths":[path]}), cx);
                    if let Some(inspector) = &this.inspector {
                        inspector.update(cx, |v, cx| v.reload_art(cx));
                    }
                    if let Some(mut args) = assignment.clone() {
                        args["path"] = path.clone().into();
                        this.request("_gpui_use_asset", args, cx);
                    }
                    // Keep the inspector open when saving from an actor.
                    if assignment.is_some()
                        || source.read(cx).target.original_path() == Some(path.as_str())
                    {
                        if let Some(panel) = &this.assets {
                            panel.update(cx, |panel, cx| panel.refresh(cx));
                        }
                        return;
                    }
                    this.show_asset(path, window, cx);
                }
            },
        )
        .detach();
        self.show_dialog(view, Content::Art(body), window, cx);
    }
}
