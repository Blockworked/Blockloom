mod actor;
mod backend;
mod edits;
mod game;
#[cfg(target_os = "linux")]
mod native;
#[cfg(target_os = "linux")]
mod ring;
#[cfg(not(target_os = "linux"))]
mod ring {
    pub type Route = ();
}
mod palette;
mod stream;
use blockstitch_gpui::canvas::{CanvasEvent, StitchCanvas};
use blockstitch_gpui::{editor::StitchEditor, palette::StitchPalette};

use blockstitch_gpui::{FONT_FAMILY, controls::Kit, load_fonts};
use gpui::{prelude::*, *};
use serde_json::{Value, json};
use std::{path::Path, rc::Rc, sync::mpsc::Sender};

struct CursorPlatform(Rc<dyn Platform>);
impl Global for CursorPlatform {}

struct Editor {
    kit: Rc<Kit>,
    editor: Option<(String, Entity<StitchEditor>)>,
    route: ring::Route,
    game: Option<Entity<game::Game>>,
    pending_sync: bool,
    can_paste: bool,
    state: Value,
    error: Option<String>,
    commands: Sender<backend::Command>,
}

fn dark(window: &Window) -> bool {
    matches!(
        window.appearance(),
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    )
}

impl Editor {
    fn new(window: &Window, cx: &mut Context<Self>) -> Self {
        let route = ring::Route::default();
        let (commands, replies, worker) = backend::start(route.clone());
        let stop = commands.clone();
        let mut handle = Some(worker);
        App::on_app_quit(cx, move |_| {
            let _ = stop.send(("quit", Value::Null));
            let worker = handle.take();
            async move {
                if let Some(worker) = worker {
                    let _ = worker.join();
                }
            }
        })
        .detach();
        cx.spawn(async move |editor, cx| {
            while let Ok(reply) = replies.recv().await {
                if editor
                    .update(cx, |this, cx| {
                        this.error = reply.error;
                        this.can_paste = reply.can_paste;
                        match reply.state {
                            Ok(state) => {
                                this.state = state;
                                this.pending_sync = true;
                            }
                            Err(error) => this.error = Some(error),
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        if let Some(path) = std::env::args_os().nth(1) {
            let _ = commands.send(("open_project", json!({"path": Path::new(&path)})));
        }
        Self {
            kit: Rc::new(Kit::new(cx, dark(window), None, vec![])),
            editor: None,
            route,
            game: None,
            pending_sync: false,
            can_paste: false,
            commands,
            state: Value::Null,
            error: None,
        }
    }

    fn sync_actor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let actor = match actor::selected_actor(&self.state) {
            Ok(Some(actor)) => actor,
            result => {
                self.editor = None;
                if let Err(err) = result {
                    self.error = Some(format!("{err:#}"));
                }
                return;
            }
        };
        let menu = blockstitch_view::menus::MenuSetup {
            offer_clear: false,
            can_paste: self.can_paste,
            ..Default::default()
        };
        let commented = actor
            .document
            .comments
            .iter()
            .filter_map(|note| note.attached_to.clone())
            .collect();
        let three_d = self.state["project"]["world"]["mode"] == "ThreeD";
        if let Some((id, editor)) = &self.editor
            && *id == actor.id
        {
            let editor = editor.read(cx);
            let canvas = editor.canvas.clone();
            let palette = editor.palette.clone();
            let old = canvas.read(cx).document();
            if old.variables != actor.document.variables
                || old.definitions != actor.document.definitions
                || old.list_editors != actor.document.list_editors
                || old.dict_editors != actor.document.dict_editors
            {
                let config = palette::config(&canvas.read(cx).registry(), &actor.document, three_d);
                palette.update(cx, |p, cx| {
                    p.config = config;
                    cx.notify();
                });
            }
            canvas.update(cx, |canvas, cx| {
                canvas.set_menu_setup(menu);
                canvas.set_commented(commented);
                canvas.set_document(actor.document);
                cx.notify();
            });
            return;
        }
        let registry = actor::registry();
        let config = palette::config(&registry, &actor.document, three_d);
        let palette =
            cx.new(|cx| StitchPalette::new(self.kit.clone(), registry.clone(), config, window, cx));
        let canvas = cx.new(|cx| {
            let mut canvas = StitchCanvas::new(
                self.kit.clone(),
                registry,
                actor.document,
                (800., 600.),
                (32., 32.),
                cx,
            );
            canvas.set_commented(commented);
            canvas.set_menu_setup(menu);
            canvas.accessible_name = Some(format!("{} blocks", actor.name));
            canvas
        });
        let editor = cx.new(|cx| StitchEditor::new(self.kit.clone(), palette, canvas, cx));
        cx.subscribe(&editor, |this, source, event: &CanvasEvent, cx| {
            if !this
                .editor
                .as_ref()
                .is_some_and(|(_, active)| *active == source)
            {
                return;
            }
            if let Some((cmd, args)) =
                edits::command(event, source.read(cx).canvas.read(cx).document())
            {
                this.request(cmd, args, cx);
            } else {
                this.error = Some(
                    "This action is unavailable in the preview. Open the project in Qt to use it."
                        .into(),
                );
                cx.notify();
            }
        })
        .detach();
        self.editor = Some((actor.id, editor));
    }

    fn request(&mut self, cmd: &'static str, args: Value, cx: &mut Context<Self>) {
        if self.commands.send((cmd, args)).is_err() {
            self.error = Some("Editor stopped: reopen Blockloom".into());
            cx.notify();
        }
    }

    fn button(&self, label: &'static str) -> Stateful<Div> {
        let hover = self.kit.c("hover");
        div()
            .id(label)
            .cursor_pointer()
            .rounded(px(6.))
            .px_3()
            .py_1()
            .bg(self.kit.c("panelRaised"))
            .hover(move |s| s.bg(hover))
            .child(label)
    }

    fn action(
        &self,
        label: &'static str,
        cmd: &'static str,
        args: Value,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        self.button(label)
            .on_click(cx.listener(move |this, _, _, cx| this.request(cmd, args.clone(), cx)))
    }

    fn dashboard(&self, cx: &Context<Self>) -> impl IntoElement {
        let kit = &self.kit;
        let mut rows = div().id("projects").flex_1().overflow_y_scroll();
        for (i, entry) in self.state["library"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            let path = entry["path"].as_str().unwrap_or_default().to_owned();
            let hover = kit.c("hover");
            rows = rows.child(
                div()
                    .id(i)
                    .cursor_pointer()
                    .p_3()
                    .bg(kit.c("panel"))
                    .border_b_1()
                    .border_color(kit.c("borderSoft"))
                    .hover(move |s| s.bg(hover))
                    .child(entry["name"].as_str().unwrap_or_default().to_owned())
                    .child(
                        div()
                            .text_color(kit.c("textDim"))
                            .truncate()
                            .child(path.clone()),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.request("open_project", json!({"path": path}), cx)
                    })),
            );
        }
        if self.state["library"].as_array().is_some_and(Vec::is_empty) {
            rows = rows.child(
                div()
                    .py_4()
                    .text_color(kit.c("textDim"))
                    .child("Create a project or open a project folder to get started."),
            );
        }
        div().flex().flex_col().size_full().p_6().gap_3()
            .child(div().flex().items_center().gap_2()
                .child(div().flex_1().text_xl().font_weight(FontWeight::SEMIBOLD).child("Projects"))
                .child(self.button("Open folder").on_click(cx.listener(|_, _, _, cx| {
                    let picked = cx.prompt_for_paths(PathPromptOptions {files:false, directories:true, multiple:false, prompt:Some("Open project".into())});
                    cx.spawn(async move |editor, cx| {
                        let result = picked.await.map_err(|e| e.to_string()).and_then(|r| r.map_err(|e| e.to_string()));
                        let _ = editor.update(cx, |this, cx| match result {
                            Ok(Some(paths)) if !paths.is_empty() => this.request("open_project", json!({"path": paths[0]}), cx),
                            Err(e) => {this.error=Some(e); cx.notify();},
                            _ => {}
                        });
                    }).detach();
                })))
                .child(self.button("New project").on_click(cx.listener(|this, _, _, cx| {
                    let folder = Path::new(this.state["default_project_location"].as_str().unwrap_or("."));
                    let picked = cx.prompt_for_new_path(folder, Some("My game"));
                    cx.spawn(async move |editor, cx| {
                        let result = picked.await.map_err(|e| e.to_string()).and_then(|r| r.map_err(|e| e.to_string()));
                        let _ = editor.update(cx, |this, cx| match result {
                            Ok(Some(path)) => this.request("create_project", json!({"name": path.file_name().unwrap_or_default().to_string_lossy(), "location": path.parent()}), cx),
                            Err(e) => {this.error=Some(e); cx.notify();},
                            _ => {}
                        });
                    }).detach();
                }))))
            .child(rows)
    }

    fn close_game(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(game) = self.game.take() {
            game.update(cx, |game, _| game.clear_frame(window));
        }
    }

    fn project(&self, cx: &Context<Self>) -> impl IntoElement {
        let project = &self.state["project"];
        let kit = &self.kit;
        let mut bar = div()
            .flex()
            .items_center()
            .gap_2()
            .p_2()
            .bg(kit.c("panel"))
            .child(self.action("Projects", "close_project", json!({}), cx))
            .child(
                div()
                    .flex_1()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(project["name"].as_str().unwrap_or_default().to_owned()),
            );
        if let Some(game) = &self.game {
            if let Some(hint) = game.read(cx).hint {
                bar = bar.child(div().text_sm().child(hint));
            }
            if self.state["running"] == true {
                let paused = self.state["paused"] == true;
                if paused {
                    bar = bar.child(self.action("Step", "step_project", json!({}), cx));
                }
                bar = bar
                    .child(self.action(
                        if paused { "Resume" } else { "Pause" },
                        "pause_project",
                        json!({"paused":!paused}),
                        cx,
                    ))
                    .child(self.action("Stop", "stop_project", json!({}), cx));
            } else if self.state["runtime_open"] == true {
                bar = bar.child(self.button("Play").on_click(cx.listener(
                    |this, _, window, cx| {
                        if let Some(game) = &this.game {
                            game.read(cx).focus.clone().focus(window, cx);
                        }
                        this.request("run_project", json!({}), cx);
                    },
                )));
            } else {
                bar = bar.child(self.action("Retry", "show_game", json!({}), cx));
            }
            bar = bar.child(self.button("Close game").on_click(cx.listener(
                |this, _, window, cx| {
                    this.close_game(window, cx);
                    this.request("close_runtime", json!({}), cx);
                    cx.notify();
                },
            )));
            return div()
                .size_full()
                .flex()
                .flex_col()
                .child(bar)
                .child(div().flex_1().min_h_0().child(game.clone()));
        }
        bar = bar.child(
            self.button("Game")
                .on_click(cx.listener(|this, _, window, cx| {
                    if this.state["runtime_available"] != true {
                        this.error = Some(
                            "Game runtime missing: launch the preview with run-game.sh".into(),
                        );
                    } else {
                        let game = cx.new(|cx| {
                            game::Game::new(this.commands.clone(), &this.route, window, cx)
                        });
                        cx.subscribe(&game, |_, _, _: &game::HintChanged, cx| cx.notify())
                            .detach();
                        this.game = Some(game);
                        this.request("show_game", json!({}), cx);
                    }
                    cx.notify();
                })),
        );
        for (label, cmd) in [("Undo", "undo"), ("Redo", "redo")] {
            if self.state[format!("can_{cmd}")] == true {
                bar = bar.child(self.action(label, cmd, json!({}), cx));
            }
        }
        bar = bar.child(self.action("Save", "save_project", json!({}), cx));
        let mut actors = div().id("actors").flex_1().overflow_y_scroll();
        for (i, actor) in project["actors"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            let id = actor["id"].clone();
            let selected = self.state["selected_actor"] == id;
            let hover = kit.c("hover");
            actors = actors.child(
                div()
                    .id(i)
                    .p_2()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .when(selected, |s| s.bg(kit.c("selection")))
                    .hover(move |s| s.bg(hover))
                    .truncate()
                    .child(actor["name"].as_str().unwrap_or_default().to_owned())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.request("select_actor", json!({"actorId": id}), cx)
                    })),
            );
        }
        let shape = if project["world"]["mode"] == "ThreeD" {
            "Cuboid"
        } else {
            "Rect"
        };
        let sidebar = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .w(px(224.))
            .bg(kit.c("panel"))
            .child(
                div()
                    .px_2()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Actors"),
            )
            .child(actors)
            .child(self.action("Add actor", "add_actor", json!({"shape": shape}), cx));
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap_px()
            .child(bar)
            .child(
                div().flex().flex_1().min_h_0().child(sidebar).child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .bg(kit.c("canvas"))
                        .children(self.editor.as_ref().map(|(_, editor)| editor.clone())),
                ),
            )
    }
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.kit.dark != dark(window) {
            self.kit = Rc::new(Kit::new(cx, dark(window), None, vec![]));
            self.editor = None;
            self.pending_sync = true;
        }
        if self.pending_sync {
            self.pending_sync = false;
            if self.state["project"].is_null() {
                self.close_game(window, cx);
            }
            if let Some(game) = &self.game {
                let port = self.state["preview_port"]
                    .as_u64()
                    .and_then(|n| u16::try_from(n).ok());
                game.update(cx, |g, cx| {
                    g.set_mode(
                        self.state["running"] == true,
                        self.state["pointer_locked"] == true,
                        self.state["project"]["world"]["mode"] == "ThreeD",
                        cx,
                    );
                    g.connect(port, window, cx);
                });
            } else {
                self.sync_actor(window, cx);
            }
        }
        if let Some((_, editor)) = &self.editor {
            let size = window.viewport_size();
            let width = (f64::from(size.width) - 224.).max(1.);
            let height = (f64::from(size.height) - 47.).max(1.);
            let panel_width = (width * 0.42).clamp(190., 304.);
            let editor = editor.read(cx);
            let palette = editor.palette.clone();
            let canvas = editor.canvas.clone();
            palette.update(cx, |palette, cx| {
                if (palette.state.width, palette.state.height) != (panel_width, height) {
                    palette.state.width = panel_width;
                    palette.state.height = height;
                    cx.notify();
                }
            });
            canvas.update(cx, |canvas, _| {
                canvas.set_size((width - panel_width, height))
            });
        }
        let mut root = div()
            .size_full()
            .flex()
            .flex_col()
            .font_family(FONT_FAMILY)
            .text_size(px(14.))
            .bg(self.kit.c("window"))
            .text_color(self.kit.c("text"));
        if let Some(error) = &self.error {
            root = root.child(
                div()
                    .flex()
                    .items_center()
                    .p_2()
                    .bg(self.kit.c("dangerBackground"))
                    .child(div().flex_1().child(error.clone()))
                    .child(
                        self.button("Dismiss")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.error = None;
                                cx.notify();
                            })),
                    ),
            );
        }
        if self.state.is_null() {
            root.child("Loading projects…")
        } else if self.state["project"].is_null() {
            root.child(self.dashboard(cx))
        } else {
            root.child(self.project(cx))
        }
    }
}

fn main() {
    let platform = gpui_platform::current_platform(false);
    Application::with_platform(platform.clone()).run(move |cx| {
        cx.set_global(CursorPlatform(platform));
        load_fonts(cx).expect("Load Blockstitch fonts");
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit()
            }
        })
        .detach();
        let bounds = Bounds::centered(None, size(px(1120.), px(760.)), cx);
        cx.open_window(
            WindowOptions {
                app_id: Some("com.blockworked.Blockloom.GPUI".into()),
                titlebar: Some(TitlebarOptions {
                    title: Some("Blockloom".into()),
                    ..Default::default()
                }),
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(620.), px(420.))),
                ..Default::default()
            },
            |window, cx| cx.new(|cx| Editor::new(window, cx)),
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
