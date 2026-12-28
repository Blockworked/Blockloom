//! Web entry point. Compile the native editor's adapters against a browser session.
mod actor;
#[path = "../web/src/backend.rs"]
mod backend;
#[path = "../web/src/cloud.rs"]
mod cloud;
#[path = "../web/src/coedit.rs"]
mod coedit;
mod dialogs;
#[path = "../web/src/director.rs"]
mod director;
#[allow(dead_code)]
mod edits;
mod first_script;
#[path = "frame_controls.rs"]
mod frame;
mod interface;
#[path = "../web/src/normals.rs"]
mod normals;
mod palette;
#[path = "../web/src/shader.rs"]
mod shader;
#[path = "../web/src/sharing.rs"]
mod sharing;
mod sidebar;
#[path = "../web/src/skeleton.rs"]
mod skeleton;
#[path = "../web/src/studio.rs"]
mod studio;
#[path = "../web/src/terrain.rs"]
mod terrain;
#[path = "../web/src/tilemap.rs"]
mod tilemap;

use backend::{Command, Session};
use blockstitch_gpui::{
    FONT_FAMILY,
    canvas::{CanvasEvent, StitchCanvas},
    controls::Kit,
    editor::StitchEditor,
    load_fonts,
    palette::StitchPalette,
};
use gpui::{prelude::*, *};
use serde_json::{Value, json};
use std::{borrow::Cow, cell::RefCell, rc::Rc};
use wasm_bindgen::prelude::*;

#[wasm_bindgen(raw_module = "./browser.js")]
extern "C" {
    fn ready();
    #[wasm_bindgen(js_name = previewOnly)]
    fn preview_only() -> bool;
    #[wasm_bindgen(js_name = isStudio)]
    fn is_studio() -> bool;
    #[wasm_bindgen(js_name = studioDark)]
    fn studio_dark() -> bool;
    #[wasm_bindgen(js_name = openGame)]
    fn open_game();
    #[wasm_bindgen(js_name = openInspector)]
    fn open_inspector(section: &str);
    #[wasm_bindgen(js_name = revealAsset)]
    fn reveal_asset(id: &str);
    #[wasm_bindgen(catch)]
    fn download(project: &str) -> Result<(), JsValue>;
}

struct Editor {
    start_panel_hidden: bool,
    actors: Option<Entity<sidebar::Actors>>,
    layout: studio::Layout,
    interface: interface::Interface,
    state: Value,
    reported: Option<(bool, bool, bool)>,
    session: Session,
    inputs: palette::Inputs,
    kit: Rc<Kit>,
    editor: Entity<StitchEditor>,
    modal: Option<dialogs::Modal>,
    focus: FocusHandle,
    error: Option<String>,
    shared: Option<coedit::CoEdit>,
}

impl Editor {
    fn new(
        session: Session,
        actor: actor::ActorCanvas,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let dark = matches!(
            window.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        );
        let kit = frame::kit(cx, if is_studio() { studio_dark() } else { dark });
        let inputs = palette::Inputs::default();
        inputs.sync_web(session.project(), session.selection());
        let registry = actor::registry_for(inputs.clone());
        let mut config = palette::config(
            &registry,
            &actor.document,
            session.project().world.mode.is_3d(),
        );
        inputs.prefill(&mut config);
        let palette =
            cx.new(|cx| StitchPalette::new(kit.clone(), registry.clone(), config, window, cx));
        let canvas = cx.new(|cx| {
            let mut canvas = StitchCanvas::new(
                kit.clone(),
                registry,
                actor.document,
                (800., 600.),
                (32., 32.),
                cx,
            );
            canvas.set_wrap_rows(true);
            canvas.accessible_name = Some(format!("{} blocks", actor.name));
            canvas.set_menu_setup(blockstitch_view::menus::MenuSetup {
                offer_clear: false,
                can_paste: false,
                ..Default::default()
            });
            canvas
        });
        cx.subscribe_in(&palette, window, |this, _, event, window, cx| {
            this.palette_event(event, window, cx);
        })
        .detach();
        let editor = cx.new(|cx| StitchEditor::new(kit.clone(), palette, canvas, cx));
        cx.subscribe_in(
            &editor,
            window,
            |this, source, event: &CanvasEvent, window, cx| {
                if this.canvas_dialog(event, window, cx) {
                    return;
                }
                if matches!(
                    event,
                    CanvasEvent::PaletteDragStarted { .. }
                        | CanvasEvent::PaletteDragMoved(_)
                        | CanvasEvent::PaletteDragEnded(_)
                        | CanvasEvent::PaletteDragCanceled
                ) {
                    if !matches!(event, CanvasEvent::PaletteDragMoved(_)) {
                        cx.notify();
                    }
                    return;
                }
                if let Some((cmd, args)) =
                    edits::command(event, source.read(cx).canvas.read(cx).document())
                {
                    this.request(cmd, args, cx);
                } else {
                    this.error = Some("Unavailable in this preview: try another block edit".into());
                    cx.notify();
                }
            },
        )
        .detach();
        let mut this = Self {
            start_panel_hidden: false,
            actors: None,
            layout: Default::default(),
            interface: Default::default(),
            state: Value::Null,
            reported: None,
            session,
            inputs,
            kit,
            editor,
            focus: cx.focus_handle(),
            modal: None,
            error: None,
            shared: None,
        };
        if is_studio() {
            this.connect(window, cx);
        }
        ready();
        this
    }

    fn request(&mut self, cmd: &'static str, args: Value, cx: &mut Context<Self>) {
        if cmd == "game" {
            open_game();
            return;
        }
        if cmd == "download" {
            self.error = serde_json::to_string_pretty(self.session.project())
                .map_err(|e| e.to_string())
                .and_then(|json| {
                    download(&json)
                        .map_err(|_| "Download failed: allow downloads and try again".into())
                })
                .err();
            cx.notify();
            return;
        }
        let previous = self.session.selection().to_owned();
        let new_stack =
            cmd == "create_block" || (cmd == "multiplayer" && !args["controls"].is_null());
        if self.shared.is_some() && matches!(cmd, "undo" | "redo") {
            let result = self.shared_step(cmd == "undo");
            return self.show(cmd, &previous, false, result, cx);
        }
        let result = self.session.apply((cmd, args));
        if result.is_ok() && cmd != "select_actor" {
            self.share_edit();
        }
        self.show(cmd, &previous, new_stack, result, cx);
    }

    // Updates the panels and canvas after the project changed.
    fn show(
        &mut self,
        cmd: &str,
        previous: &str,
        new_stack: bool,
        result: Result<actor::ActorCanvas, String>,
        cx: &mut Context<Self>,
    ) {
        if matches!(
            cmd,
            "undo"
                | "redo"
                | "edit_interface"
                | "scene_edit"
                | "apply_agent"
                | "add_actor"
                | "rename_actor"
                | "select_actor"
                | "remove_actor"
                | "duplicate_actor"
                | "move_actor"
                | "add_component"
                | "set_property"
                | "coedit"
        ) {
            self.sync_panels(cx);
        }
        self.error = result.as_ref().err().cloned();
        if let Ok(actor) = result.or_else(|_| self.session.canvas()) {
            let canvas = self.editor.read(cx).canvas.clone();
            let old = canvas.read(cx).document();
            let names_changed = self
                .inputs
                .sync_web(self.session.project(), self.session.selection());
            if names_changed
                || actor.id != previous
                || old.definitions != actor.document.definitions
                || old.variables != actor.document.variables
                || old.list_editors != actor.document.list_editors
                || old.dict_editors != actor.document.dict_editors
            {
                let mut config = palette::config(
                    &canvas.read(cx).registry(),
                    &actor.document,
                    self.session.project().world.mode.is_3d(),
                );
                self.inputs.prefill(&mut config);
                self.editor
                    .read(cx)
                    .palette
                    .clone()
                    .update(cx, |palette, cx| {
                        palette.config = config;
                        if names_changed {
                            palette.invalidate_catalog();
                        }
                        cx.notify();
                    });
            }
            let commented = actor
                .document
                .comments
                .iter()
                .filter_map(|note| note.attached_to.clone())
                .collect();
            canvas.update(cx, |canvas, _| canvas.set_commented(commented));
            if actor.id != previous {
                self.start_panel_hidden = false;
                self.editor
                    .update(cx, |editor, cx| editor.switch_document(actor.document, cx));
                canvas.update(cx, |canvas, _| {
                    canvas.accessible_name = Some(format!("{} blocks", actor.name));
                    canvas.set_zoom(1.);
                    canvas.show_origin((32., 32.));
                });
            } else {
                canvas.update(cx, |canvas, cx| {
                    canvas.set_document(actor.document);
                    if new_stack && self.error.is_none() {
                        reveal_new_header(canvas, cx);
                    }
                    cx.notify();
                });
            }
        }
        cx.notify();
    }

    fn button(
        &self,
        id: SharedString,
        label: SharedString,
        selected: bool,
        cmd: Command,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let hover = self.kit.c("hover");
        div()
            .id(id)
            .cursor_pointer()
            .rounded(px(6.))
            .px_3()
            .py_1()
            .bg(self.kit.c("panelRaised"))
            .border_1()
            .border_color(self.kit.c(if selected { "accent" } else { "panelRaised" }))
            .hover(move |s| s.bg(hover))
            .child(label)
            .on_click(cx.listener(move |this, _, _, cx| this.request(cmd.0, cmd.1.clone(), cx)))
    }
}

// New definitions are appended to the right of the last stack. Keep the
// current view when the new header fits, including at a fractional zoom.
fn reveal_new_header(canvas: &mut StitchCanvas, cx: &mut Context<StitchCanvas>) {
    use blockstitch_view::layout::Kind;
    let Some(id) = canvas
        .document()
        .strands
        .last()
        .and_then(|s| s["instructions"][0]["id"].as_str())
    else {
        return;
    };
    let (width, height) = canvas.view_size();
    if let Some((x, y, w, h)) =
        canvas.node_rect(|kind| matches!(kind, Kind::Block {id: block, ..} if block == id))
        && (x < 0. || y < 0. || x + w > width || y + h > height)
    {
        canvas.reveal_instruction(&id.to_owned(), cx);
    }
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let size = window.viewport_size();
        let width = f64::from(size.width);
        let embedded = self.actors.is_some();
        let height = (f64::from(size.height) - if embedded { 0. } else { 48. }).max(1.);
        let width = if embedded && self.layout.code > 0. {
            f64::from(self.layout.code)
        } else {
            width
        };
        let panel = if embedded {
            f64::from(self.layout.palette)
        } else {
            (width * 0.36).clamp(190., 304.)
        };
        let editor = self.editor.read(cx);
        let (palette, canvas) = (editor.palette.clone(), editor.canvas.clone());
        if !embedded || self.layout.code > 0. {
            palette.update(cx, |p, cx| {
                if (p.state.width, p.state.height) != (panel, height) {
                    p.state.width = panel;
                    p.state.height = height;
                    cx.notify();
                }
            });
            let view_size = ((width - panel).max(1.), height);
            if canvas.read(cx).view_size() != view_size {
                canvas.update(cx, |c, cx| {
                    c.set_size(view_size);
                    cx.notify();
                });
            }
        }
        let root = div()
            .size_full()
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .font_family(FONT_FAMILY)
            .text_size(px(14.))
            .bg(self.kit.c("window"))
            .text_color(self.kit.c("text"));
        let root = if embedded {
            root.child(self.studio_body(window, cx))
        } else {
            root.child(self.standalone(panel as f32, cx))
        };
        root.children(self.modal.as_ref().map(|m| m.view.clone()))
            .children(self.error.as_ref().map(|message| {
                div()
                    .absolute()
                    .bottom_2()
                    .right_2()
                    .p_2()
                    .rounded(px(6.))
                    .bg(self.kit.c("dangerBackground"))
                    .child(message.clone())
            }))
    }
}

impl Editor {
    fn standalone(&self, palette: f32, cx: &Context<Self>) -> Div {
        let mut bar = div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(48.))
            .px_3()
            .gap_2()
            .child(
                div()
                    .font_weight(FontWeight::BOLD)
                    .mr_2()
                    .child("Blockloom"),
            );
        let actors = &self.session.project().actors;
        let selected = actors
            .iter()
            .position(|a| a.id == self.session.selection())
            .unwrap_or_default();
        let actor_button = |index: usize, label: SharedString, key: SharedString| {
            self.button(
                key,
                label,
                index == selected,
                ("select_actor", json!({"actorId":actors[index].id})),
                cx,
            )
        };
        // Keep history and export controls reachable even in a scene with many actors.
        if actors.len() > 3 || actors.iter().any(|a| a.name.chars().count() > 20) {
            let count = actors.len();
            let mut label: String = actors[selected].name.chars().take(22).collect();
            if actors[selected].name != label {
                label.push('…');
            }
            bar = bar
                .child(actor_button(
                    (selected + count - 1) % count,
                    "‹".into(),
                    "previous".into(),
                ))
                .child(div().child(format!("{} / {}  {}", selected + 1, count, label)))
                .child(actor_button(
                    (selected + 1) % count,
                    "›".into(),
                    "next".into(),
                ));
        } else {
            for (index, actor) in actors.iter().enumerate() {
                bar = bar.child(actor_button(
                    index,
                    actor.name.clone().into(),
                    format!("actor-{index}").into(),
                ));
            }
        }
        if !is_studio() {
            bar = bar.child(self.button(
                "game".into(),
                "Game view".into(),
                false,
                ("game", Value::Null),
                cx,
            ));
        }
        bar = bar.child(div().flex_1());
        for (enabled, label, name) in [
            (self.can_step(true), "Undo", "undo"),
            (self.can_step(false), "Redo", "redo"),
        ] {
            if enabled {
                bar = bar.child(self.button(
                    name.into(),
                    label.into(),
                    false,
                    (name, Value::Null),
                    cx,
                ));
            }
        }
        bar = bar.child(self.button(
            "download".into(),
            "Download".into(),
            false,
            ("download", Value::Null),
            cx,
        ));
        if !is_studio() {
            bar = bar.child(
                div()
                    .text_size(px(13.))
                    .text_color(self.kit.c("textDim"))
                    .child("Saved in this browser"),
            );
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .font_family(FONT_FAMILY)
            .text_size(px(14.))
            .bg(self.kit.c("window"))
            .text_color(self.kit.c("text"))
            .child(bar)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .bg(self.kit.c("canvas"))
                    .child(self.editor.clone())
                    .children(first_script::hint(
                        self.editor.read(cx),
                        &self.kit,
                        palette,
                        self.start_panel_hidden,
                        cx,
                    )),
            )
    }
}

thread_local! {
    static APPLICATION: RefCell<Option<ApplicationHandle>> = const { RefCell::new(None) };
}

// GPUI's SVG renderer has its own font database for rotated widget labels.
// Supply the same bundled face as Blockstitch in its fixed sans-serif slot.
struct SvgFonts;

impl AssetSource for SvgFonts {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        if path == "fonts/ibm-plex-sans/IBMPlexSans-Regular.ttf" {
            Ok(Some(Cow::Borrowed(include_bytes!(
                "../../res/fonts/AtkinsonHyperlegibleNext-Regular.ttf"
            ))))
        } else {
            Ok(None)
        }
    }

    fn list(&self, _: &str) -> anyhow::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

#[wasm_bindgen(start)]
pub fn start() -> Result<(), JsValue> {
    blockloom_core::init();
    if preview_only() {
        return Ok(());
    }
    gpui_platform::web_init();
    let session = Session::open()?;
    let actor = session.canvas()?;
    let app = gpui_platform::single_threaded_web().with_assets(SvgFonts);
    let handle = app.run_embedded(move |cx| {
        load_fonts(cx).expect("Load Blockstitch fonts");
        cx.open_window(WindowOptions::default(), move |window, cx| {
            cx.new(|cx| Editor::new(session, actor, window, cx))
        })
        .detach_and_log_err(cx);
        cx.activate(true);
    });
    APPLICATION.with(|cell| *cell.borrow_mut() = Some(handle));
    Ok(())
}
