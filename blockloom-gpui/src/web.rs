//! Web entry point. Compile the native editor's adapters against a browser session.
mod actor;
#[path = "../web/src/backend.rs"]
mod backend;
#[allow(dead_code)]
mod edits;
mod palette;

use backend::{Command, Session};
use blockstitch_gpui::{
    FONT_FAMILY,
    canvas::{CanvasEvent, StitchCanvas},
    controls::Kit,
    editor::StitchEditor,
    load_fonts,
    palette::{PaletteEvent, StitchPalette},
};
use gpui::{prelude::*, *};
use serde_json::{Value, json};
use std::{cell::RefCell, rc::Rc};
use wasm_bindgen::prelude::*;

#[wasm_bindgen(raw_module = "./browser.js")]
extern "C" {
    fn ready();
    #[wasm_bindgen(catch)]
    fn download(project: &str) -> Result<(), JsValue>;
}

struct Editor {
    session: Session,
    kit: Rc<Kit>,
    editor: Entity<StitchEditor>,
    error: Option<String>,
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
        let kit = Rc::new(Kit::new(cx, dark, None, vec![]));
        let registry = actor::registry();
        let config = palette::config(
            &registry,
            &actor.document,
            session.project().world.mode.is_3d(),
        );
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
            canvas.accessible_name = Some(format!("{} blocks", actor.name));
            canvas.set_menu_setup(blockstitch_view::menus::MenuSetup {
                offer_clear: false,
                can_paste: false,
                ..Default::default()
            });
            canvas
        });
        cx.subscribe(&palette, |this, _, event: &PaletteEvent, cx| {
            if matches!(event, PaletteEvent::Action(_) | PaletteEvent::Activated(_)) {
                this.error = Some(
                    "Drag a block onto the canvas to add it. Creation dialogs are unavailable."
                        .into(),
                );
                cx.notify();
            }
        })
        .detach();
        let editor = cx.new(|cx| StitchEditor::new(kit.clone(), palette, canvas, cx));
        cx.subscribe(&editor, |this, source, event: &CanvasEvent, cx| {
            if matches!(
                event,
                CanvasEvent::PaletteDragStarted { .. }
                    | CanvasEvent::PaletteDragMoved(_)
                    | CanvasEvent::PaletteDragEnded(_)
                    | CanvasEvent::PaletteDragCanceled
            ) {
                return;
            }
            if let Some(command) = edits::command(event, source.read(cx).canvas.read(cx).document())
            {
                this.request(command, cx);
            } else {
                this.error = Some("Unavailable in this preview: try another block edit".into());
                cx.notify();
            }
        })
        .detach();
        ready();
        Self {
            session,
            kit,
            editor,
            error: None,
        }
    }

    fn request(&mut self, command: Command, cx: &mut Context<Self>) {
        if command.0 == "download" {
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
        let result = self.session.apply(command);
        self.error = result.as_ref().err().cloned();
        if let Ok(actor) = result.or_else(|_| self.session.canvas()) {
            let canvas = self.editor.read(cx).canvas.clone();
            if actor.id != previous {
                let config = palette::config(
                    &canvas.read(cx).registry(),
                    &actor.document,
                    self.session.project().world.mode.is_3d(),
                );
                self.editor
                    .read(cx)
                    .palette
                    .clone()
                    .update(cx, |palette, cx| {
                        palette.config = config;
                        cx.notify();
                    });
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
            .on_click(cx.listener(move |this, _, _, cx| this.request(cmd.clone(), cx)))
    }
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let size = window.viewport_size();
        let width = f64::from(size.width);
        let height = (f64::from(size.height) - 48.).max(1.);
        let panel = (width * 0.36).clamp(190., 304.);
        let editor = self.editor.read(cx);
        let (palette, canvas) = (editor.palette.clone(), editor.canvas.clone());
        palette.update(cx, |p, cx| {
            if (p.state.width, p.state.height) != (panel, height) {
                p.state.width = panel;
                p.state.height = height;
                cx.notify();
            }
        });
        canvas.update(cx, |c, _| c.set_size(((width - panel).max(1.), height)));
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
        for actor in &self.session.project().actors {
            bar = bar.child(self.button(
                actor.id.clone().into(),
                actor.name.clone().into(),
                actor.id == self.session.selection(),
                ("select_actor", json!({"actorId":actor.id})),
                cx,
            ));
        }
        bar = bar.child(div().flex_1());
        for (enabled, label, name) in [
            (self.session.can_undo(), "Undo", "undo"),
            (self.session.can_redo(), "Redo", "redo"),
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
        bar = bar.child(
            div()
                .text_size(px(13.))
                .text_color(self.kit.c("textDim"))
                .child("Saved in this browser"),
        );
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
                    .child(self.editor.clone()),
            )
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

thread_local! {
    static APPLICATION: RefCell<Option<ApplicationHandle>> = const { RefCell::new(None) };
}

#[wasm_bindgen(start)]
pub fn start() -> Result<(), JsValue> {
    gpui_platform::web_init();
    blockloom_core::init();
    let session = Session::open()?;
    let actor = session.canvas()?;
    let handle = gpui_platform::single_threaded_web().run_embedded(move |cx| {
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
