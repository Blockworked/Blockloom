//! The outer page places its GPU surface in the space between the GPUI panes.
use super::{Command, Editor, dialogs, sidebar};
use gpui::{prelude::*, *};
use serde::Deserialize;
use serde_json::{Value, json};
use std::cell::RefCell;
use wasm_bindgen::prelude::*;

#[derive(Default, Deserialize)]
pub(super) struct Layout {
    actors: f32,
    inspector: bool,
    pub(super) code: f32,
    pub(super) palette: f32,
    interface: bool,
}

#[wasm_bindgen(raw_module = "./browser.js")]
extern "C" {
    #[wasm_bindgen(js_name = studioState)]
    fn studio_state(undo: bool, redo: bool, modal: bool);
}

thread_local! {
    static ROOT: RefCell<Option<(AsyncApp, WeakEntity<Editor>)>> = const { RefCell::new(None) };
}

/// Runs `f` on the mounted editor.
pub(super) fn with_editor<R>(
    f: impl FnOnce(&mut Editor, &mut Context<Editor>) -> Result<R, String>,
) -> Result<R, String> {
    ROOT.with_borrow(|root| {
        let (app, editor) = root.as_ref().ok_or("Editor is still loading")?;
        app.update(|cx| {
            let editor = editor.upgrade().ok_or("Editor closed")?;
            editor.update(cx, f)
        })
    })
}

// Game commits through the same Session as GPUI. There is no second undo stack.
#[wasm_bindgen]
pub fn studio(command: &str, data: &str) -> Result<Option<String>, JsValue> {
    ROOT.with_borrow(|root| {
        let (app, editor) = root.as_ref().ok_or("Editor is still loading")?;
        app.update(|cx| {
            let editor = editor.upgrade().ok_or("Editor closed")?;
            editor.update(cx, |this, cx| {
                match command {
                    "layout" => {
                        this.layout = serde_json::from_str(data).map_err(|e| e.to_string())?;
                        cx.notify();
                        return Ok(None);
                    }
                    "stage_agent" => {
                        let proposal = serde_json::from_str(data).map_err(|e| e.to_string())?;
                        return this.session.stage_agent(proposal).map(Some);
                    }
                    "discard_agent" => {
                        this.session.discard_agent();
                        return Ok(None);
                    }
                    "apply_agent" => this.request(
                        "apply_agent",
                        serde_json::from_str(data).map_err(|e| e.to_string())?,
                        cx,
                    ),
                    "undo" => this.request("undo", Value::Null, cx),
                    "redo" => this.request("redo", Value::Null, cx),
                    "multiplayer" => this.request(
                        "multiplayer",
                        serde_json::from_str(data).map_err(|e| e.to_string())?,
                        cx,
                    ),
                    "add_actor" => this.request(
                        "add_actor",
                        serde_json::from_str(data).map_err(|e| e.to_string())?,
                        cx,
                    ),
                    "manage_scene" => {
                        this.request(
                            "manage_scene",
                            serde_json::from_str(data).map_err(|e| e.to_string())?,
                            cx,
                        );
                        this.sync_panels(cx);
                    }
                    "scene" => this.request(
                        "scene_edit",
                        serde_json::from_str(data).map_err(|e| e.to_string())?,
                        cx,
                    ),
                    _ => return Err("Unknown workspace action".into()),
                }
                if let Some(error) = &this.error {
                    return Err(error.clone());
                }
                Ok(None)
            })
        })
    })
    .map_err(JsValue::from)
}

impl Editor {
    pub(super) fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        ROOT.with_borrow_mut(|root| *root = Some((cx.to_async(), cx.weak_entity())));
        self.mount_actors(window, cx);
    }

    fn mount_actors(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let actors = cx.new(|cx| {
            sidebar::Actors::new(
                self.kit.clone(),
                self.session.project().world.mode.is_3d(),
                window,
                cx,
            )
        });
        cx.subscribe_in(
            &actors,
            window,
            |this, _, (cmd, args): &Command, window, cx| {
                let actor = || args["actorId"].as_str().unwrap_or_default().to_string();
                let name = || args["name"].as_str().unwrap_or_default().to_string();
                match *cmd {
                    "_gpui_show_asset" => {
                        if let Some(path) = args["path"].as_str() {
                            crate::reveal_asset(path);
                        }
                    }
                    "remove_actor" => {
                        this.open_dialog(dialogs::Action::DeleteActor(actor(), name()), window, cx)
                    }
                    "rename_actor" => {
                        this.open_dialog(dialogs::Action::RenameActor(actor(), name()), window, cx)
                    }
                    _ => this.request(cmd, args.clone(), cx),
                }
            },
        )
        .detach();
        self.actors = Some(actors);
        self.sync_panels(cx);
    }

    pub(super) fn sync_panels(&mut self, cx: &mut Context<Self>) {
        let Some(actors) = &self.actors else { return };
        let project = self.session.project();
        // The inspector needs components, never the graphs of every actor.
        let items: Vec<_> = project
            .actors
            .iter()
            .map(|a| json!({"id":a.id,"name":a.name,"components":a.components}))
            .collect();
        self.state = json!({"selected_actor":self.session.selection(),"project":{
            "id":project.id,"active_scene":project.active_scene().id,
            "actors":items,"world":{"interface":project.world.interface,"mode":project.world.mode}
        }});
        actors.update(cx, |panel, cx| panel.sync(&self.state, true, cx));
    }

    pub(super) fn studio_body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        // Shape menus and numeric fields depend on the active scene's axes.
        if self
            .actors
            .as_ref()
            .is_some_and(|a| a.read(cx).three_d != self.session.project().world.mode.is_3d())
        {
            self.mount_actors(window, cx);
        }
        let actors = self.actors.as_ref().unwrap().clone();
        let state = (
            self.can_step(true),
            self.can_step(false),
            self.modal.is_some() || actors.read(cx).menu_open(),
        );
        if self.reported != Some(state) {
            self.reported = Some(state);
            studio_state(state.0, state.1, state.2);
        }
        let mut row = div()
            .size_full()
            .flex()
            .overflow_hidden()
            .bg(self.kit.c("canvas"));
        if self.layout.interface {
            return row.child(self.interface_view(window, cx));
        }
        let layout = &self.layout;
        if layout.actors > 0. {
            actors.update(cx, |panel, cx| panel.set_width(layout.actors.into(), cx));
            row = row.child(
                div().h_full().flex_none().w(px(layout.actors)).child(
                    actors
                        .clone()
                        .cached(StyleRefinement::default().size_full()),
                ),
            );
        }
        if layout.code > 0. {
            let pane = div()
                .relative()
                .h_full()
                .w(px(layout.code))
                .flex_none()
                .overflow_hidden();
            let editor = self.editor.read(cx);
            let pane = if layout.palette > 0. {
                pane.child(self.editor.clone())
            } else {
                pane.child(editor.canvas.clone())
            };
            row = row.child(pane.children(crate::first_script::hint(
                editor,
                &self.kit,
                layout.palette,
                self.start_panel_hidden,
                cx,
            )));
        }
        row = row.child(div().flex_1());
        if layout.inspector {
            row = row.child(actors.read(cx).inspector.clone());
        }
        row
    }
}
