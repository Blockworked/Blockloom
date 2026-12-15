mod actor;
mod backend;
mod dialogs;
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
mod shortcuts;
mod sidebar;
mod stream;
mod updates;
use blockstitch_gpui::canvas::{CanvasEvent, StitchCanvas};
use blockstitch_gpui::resize::SidebarWidth;
use blockstitch_gpui::{editor::StitchEditor, palette::StitchPalette};

use blockstitch_gpui::{FONT_FAMILY, controls::Kit, load_fonts};
use gpui::{prelude::*, *};
use serde_json::{Value, json};
use std::{path::Path, rc::Rc, sync::mpsc::Sender};

struct CursorPlatform(Rc<dyn Platform>);
impl Global for CursorPlatform {}

struct Editor {
    focus: FocusHandle,
    shortcuts: shortcuts::Shortcuts,
    kit: Rc<Kit>,
    editor: Option<(String, Entity<StitchEditor>)>,
    actors: Option<Entity<sidebar::Actors>>,
    sidebar_open: bool,
    actor_width: SidebarWidth,
    palette_width: SidebarWidth,
    modal: Option<dialogs::Modal>,
    route: ring::Route,
    game: Option<Entity<game::Game>>,
    dirty: updates::Dirty,
    editor_3d: bool,
    registry: Option<Rc<blockstitch_view::rows::Registry>>,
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

struct Panels {
    actors: f64,
    actor_limits: (f64, f64),
    palette: f64,
    palette_limits: (f64, f64),
    canvas: f64,
}

impl Panels {
    fn new(width: f64, open: bool, actors: &SidebarWidth, palette: &SidebarWidth) -> Self {
        // Keep room for both the palette and a usable strip of canvas.
        let actor_limits = (208., (width - 190. - 180.).clamp(208., 480.));
        let actors = if open {
            actors.width(f64::from(sidebar::WIDTH), actor_limits.0, actor_limits.1)
        } else {
            0.
        };
        let remaining = width - actors;
        let palette_limits = (190., (remaining - 180.).clamp(190., 600.));
        let palette = palette.width(
            (remaining * 0.42).min(304.),
            palette_limits.0,
            palette_limits.1,
        );
        Self {
            actors,
            actor_limits,
            palette,
            palette_limits,
            canvas: (remaining - palette).max(1.),
        }
    }
}

impl Editor {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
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
                        for message in reply.messages {
                            this.dirty.apply(&mut this.state, message);
                        }
                        if let Some(error) = reply.error {
                            this.error = Some(error);
                        }
                        if this.can_paste != reply.can_paste {
                            this.can_paste = reply.can_paste;
                            if let Some((_, editor)) = &this.editor {
                                let canvas = editor.read(cx).canvas.clone();
                                canvas.update(cx, |canvas, _| canvas.set_menu_setup(this.menu()));
                            }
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
            focus,
            shortcuts: shortcuts::bindings(&blockloom_app::keymap::overrides()),
            kit: Rc::new(Kit::new(cx, dark(window), None, vec![])),
            editor: None,
            actors: None,
            sidebar_open: true,
            actor_width: Default::default(),
            palette_width: Default::default(),
            modal: None,
            route,
            game: None,
            dirty: Default::default(),
            editor_3d: false,
            registry: None,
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
        let menu = self.menu();
        let commented = actor
            .document
            .comments
            .iter()
            .filter_map(|note| note.attached_to.clone())
            .collect();
        let three_d = self.state["project"]["world"]["mode"] == "ThreeD";
        let mode_changed = std::mem::replace(&mut self.editor_3d, three_d) != three_d;
        if let Some((id, editor)) = &mut self.editor {
            let changed_actor = *id != actor.id;
            let canvas = editor.read(cx).canvas.clone();
            let palette = editor.read(cx).palette.clone();
            let old = canvas.read(cx).document();
            if mode_changed
                || old.variables != actor.document.variables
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
            canvas.update(cx, |canvas, _| {
                canvas.accessible_name = Some(format!("{} blocks", actor.name));
                canvas.set_menu_setup(menu);
                canvas.set_commented(commented);
            });
            if changed_actor {
                *id = actor.id;
                editor.update(cx, |editor, cx| editor.switch_document(actor.document, cx));
                canvas.update(cx, |canvas, _| {
                    canvas.set_zoom(1.);
                    canvas.show_origin((32., 32.));
                });
            } else {
                canvas.update(cx, |canvas, cx| {
                    canvas.set_document(actor.document);
                    cx.notify();
                });
            }
            return;
        }
        let registry = self.registry.get_or_insert_with(actor::registry).clone();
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
        cx.subscribe_in(&palette, window, |this, source, event, window, cx| {
            if this
                .editor
                .as_ref()
                .is_some_and(|(_, e)| e.read(cx).palette == *source)
            {
                this.palette_event(event, window, cx);
            }
        })
        .detach();
        let editor = cx.new(|cx| StitchEditor::new(self.kit.clone(), palette, canvas, cx));
        cx.subscribe(&editor, |this, source, event: &CanvasEvent, cx| {
            if !this
                .editor
                .as_ref()
                .is_some_and(|(_, active)| *active == source)
            {
                return;
            }
            // StitchEditor already handles the drag. Only its final drop is an edit.
            if matches!(
                event,
                CanvasEvent::PaletteDragStarted { .. }
                    | CanvasEvent::PaletteDragMoved(_)
                    | CanvasEvent::PaletteDragEnded(_)
                    | CanvasEvent::PaletteDragCanceled
            ) {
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

    fn menu(&self) -> blockstitch_view::menus::MenuSetup {
        blockstitch_view::menus::MenuSetup {
            offer_clear: false,
            can_paste: self.can_paste,
            ..Default::default()
        }
    }

    fn request(&mut self, cmd: &'static str, args: Value, cx: &mut Context<Self>) {
        if self.error.take().is_some() {
            cx.notify();
        }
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

    fn open_game(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.game.is_some() {
            return;
        }
        if self.state["runtime_available"] != true {
            self.error = Some("Game runtime missing: launch the preview with run-game.sh".into());
        } else {
            let game = cx.new(|cx| game::Game::new(self.commands.clone(), &self.route, window, cx));
            cx.subscribe(&game, |_, _, _: &game::HintChanged, cx| cx.notify())
                .detach();
            self.game = Some(game);
            self.dirty.game = true;
            self.request("show_game", json!({}), cx);
        }
        cx.notify();
    }

    fn shortcut(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.state["project"].is_null() || self.modal.is_some() || cx.has_active_drag() {
            return;
        }
        let Some(cmd) = shortcuts::action(&self.shortcuts, &event.keystroke) else {
            return;
        };
        match cmd {
            "editor.showCode" if self.game.is_some() => {
                self.close_game(window, cx);
                self.request("close_runtime", json!({}), cx);
                cx.notify();
            }
            "stop_project" if self.state["running"] == true => self.request(cmd, json!({}), cx),
            "step_project" if self.state["paused"] == true => self.request(cmd, json!({}), cx),
            "run_project" if self.state["running"] != true && !event.is_held => {
                self.open_game(window, cx);
                if let Some(game) = &self.game {
                    game.read(cx).focus.clone().focus(window, cx);
                    self.request(cmd, json!({}), cx);
                }
            }
            _ if self.game.is_some() => return,
            "editor.showGame" => self.open_game(window, cx),
            "undo" if self.state["can_undo"] == true => self.request(cmd, json!({}), cx),
            "redo" if self.state["can_redo"] == true => self.request(cmd, json!({}), cx),
            "save_project" | "close_project" if !event.is_held => self.request(cmd, json!({}), cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn close_game(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(game) = self.game.take() {
            game.update(cx, |game, _| game.clear_frame(window));
            self.focus.focus(window, cx);
        }
    }

    fn project(&self, layout: &Panels, cx: &Context<Self>) -> impl IntoElement {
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
            self.button("Actors")
                .flex()
                .items_center()
                .gap_1()
                .child(sidebar::icon(
                    kit,
                    if self.sidebar_open {
                        "chevron-left"
                    } else {
                        "chevron-right"
                    },
                ))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.sidebar_open = !this.sidebar_open;
                    cx.notify();
                })),
        );
        bar = bar.child(
            self.button("Game")
                .on_click(cx.listener(|this, _, window, cx| this.open_game(window, cx))),
        );
        for (label, cmd) in [("Undo", "undo"), ("Redo", "redo")] {
            if self.state[format!("can_{cmd}")] == true {
                bar = bar.child(self.action(label, cmd, json!({}), cx));
            }
        }
        bar = bar.child(self.action("Save", "save_project", json!({}), cx));
        let sidebar = self
            .actors
            .clone()
            .filter(|_| self.sidebar_open)
            .map(|panel| {
                div()
                    .relative()
                    .h_full()
                    .w(px(layout.actors as f32))
                    .flex_none()
                    .child(panel.cached(StyleRefinement::default().size_full()))
                    .child(self.actor_width.handle(
                        layout.actors,
                        layout.actor_limits,
                        kit.c("accent"),
                        |editor| &mut editor.actor_width,
                        cx,
                    ))
            });
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap_px()
            .child(bar)
            .child(
                div().flex().flex_1().min_h_0().children(sidebar).child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .bg(kit.c("canvas"))
                        .relative()
                        .children(self.editor.as_ref().map(|(_, editor)| editor.clone()))
                        .when(self.editor.is_some(), |d| {
                            d.child(
                                div()
                                    .absolute()
                                    .left_0()
                                    .top_0()
                                    .bottom_0()
                                    .w(px(layout.palette as f32))
                                    .child(self.palette_width.handle(
                                        layout.palette,
                                        layout.palette_limits,
                                        kit.c("accent"),
                                        |editor| &mut editor.palette_width,
                                        cx,
                                    )),
                            )
                        }),
                ),
            )
    }
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.kit.dark != dark(window) {
            self.kit = Rc::new(Kit::new(cx, dark(window), None, vec![]));
            self.editor = None;
            self.actors = None;
            self.dirty = updates::Dirty::all();
        }
        // Leave canvas edits pending while Game is open. A frame or a pointer
        // lock change must not re-sync the actor panel or the hidden editor.
        let sync_canvas = self.game.is_none() && self.dirty.canvas;
        if self.dirty.actors || sync_canvas {
            if self.state["project"].is_null() {
                self.actors = None;
                self.modal = None;
            } else {
                let three_d = self.state["project"]["world"]["mode"] == "ThreeD";
                if self.actors.is_none() || self.editor_3d != three_d && self.dirty.actors {
                    let panel =
                        cx.new(|cx| sidebar::Actors::new(self.kit.clone(), three_d, window, cx));
                    cx.subscribe_in(
                        &panel,
                        window,
                        |this, _, (cmd, args): &backend::Command, window, cx| {
                            let actor = || args["actorId"].as_str().unwrap_or_default().to_string();
                            let name = || args["name"].as_str().unwrap_or_default().to_string();
                            match *cmd {
                                "remove_actor" => this.open_dialog(
                                    dialogs::Action::DeleteActor(actor(), name()),
                                    window,
                                    cx,
                                ),
                                "rename_actor" => this.open_dialog(
                                    dialogs::Action::RenameActor(actor(), name()),
                                    window,
                                    cx,
                                ),
                                _ => this.request(cmd, args.clone(), cx),
                            }
                        },
                    )
                    .detach();
                    self.actors = Some(panel);
                    self.dirty.actors = true;
                }
                if let Some(panel) = &self.actors {
                    panel.update(cx, |panel, cx| {
                        panel.sync(&self.state, self.dirty.actors, cx)
                    });
                }
            }
            self.dirty.actors = false;
        }
        if self.dirty.game || sync_canvas {
            if self.state["project"].is_null() {
                self.close_game(window, cx);
            }
            if let Some(game) = &self.game {
                self.dirty.game = false;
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
                self.dirty.game = false;
                if self.dirty.canvas {
                    self.dirty.canvas = false;
                    self.sync_actor(window, cx);
                }
            }
        }
        let size = window.viewport_size();
        let layout = Panels::new(
            f64::from(size.width),
            self.sidebar_open,
            &self.actor_width,
            &self.palette_width,
        );
        if self.game.is_none()
            && self.sidebar_open
            && let Some(actors) = &self.actors
        {
            actors.update(cx, |actors, cx| actors.set_width(layout.actors, cx));
        }
        if self.game.is_none()
            && let Some((_, editor)) = &self.editor
        {
            let height = (f64::from(size.height) - 47.).max(1.);
            let panel_width = layout.palette;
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
            canvas.update(cx, |canvas, _| canvas.set_size((layout.canvas, height)));
        }
        let mut root = div()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::shortcut))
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
            root.child(self.project(&layout, cx))
                .children(self.modal.as_ref().map(|m| m.view.clone()))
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
