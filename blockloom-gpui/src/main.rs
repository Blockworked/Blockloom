#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

mod actor;
mod app_settings;
mod assets;
mod backend;
mod build_game;
mod commands;
mod devices;
mod dialogs;
mod interface;
mod plugins;
mod problems;
mod profiler;
mod project_settings;
mod workspace;
use workspace::{Panels, Tab, Workspace};
mod edits;
use blockloom_gpui::{frame, loom_auth, loom_publish};
mod game;
mod graph_canvas;
mod library;
mod mcp_ui;
#[cfg(target_os = "linux")]
mod native;
mod node_canvas;
mod publish;
#[cfg(target_os = "linux")]
mod ring;
#[cfg(not(target_os = "linux"))]
mod ring {
    pub type Route = ();
}
mod palette;
mod run_log;
mod scene_tools;
mod scripts;
mod shortcuts;
mod sidebar;
mod startup;
mod stream;
mod updates;
use blockstitch_gpui::canvas::{CanvasEvent, StitchCanvas};
use blockstitch_gpui::resize::SidebarWidth;
use blockstitch_gpui::{editor::StitchEditor, palette::StitchPalette};

use blockstitch_gpui::list_scroll::ListScroll;
use blockstitch_gpui::{FONT_FAMILY, controls::Kit, load_fonts};
use gpui::{prelude::*, *};
use serde_json::{Value, json};
use startup::Startup;
use std::{rc::Rc, sync::mpsc::Sender};

struct CursorPlatform(Rc<dyn Platform>);
impl Global for CursorPlatform {}

struct Editor {
    moving: Rc<std::cell::Cell<bool>>,
    focus: FocusHandle,
    appearance: app_settings::Appearance,
    reports: app_settings::Reports,
    shortcuts: shortcuts::Shortcuts,
    kit: Rc<Kit>,
    editor: Option<(String, Entity<StitchEditor>)>,
    actors: Option<Entity<sidebar::Actors>>,
    workspace: Workspace,
    interface: interface::Interface,
    devices: devices::Devices,
    actor_width: SidebarWidth,
    palette_width: SidebarWidth,
    modal: Option<dialogs::Modal>,
    loom_account: publish::Account,
    library: library::Library,
    route: ring::Route,
    game: Option<Entity<game::Game>>,
    assets: Option<Entity<assets::Assets>>,
    plugin_dock: Option<Entity<plugins::Plugins>>,
    parked_plugins: Option<Entity<plugins::Plugins>>,
    plugin_views: std::collections::HashMap<plugins::PanelKey, Entity<plugins::Plugins>>,
    run_log: Option<Entity<run_log::RunLog>>,
    profiler: Option<Entity<profiler::Profiler>>,
    watching_metrics: bool,
    problems: Option<Entity<problems::Problems>>,
    problems_refresh: Option<Task<()>>,
    problems_query: u64,
    checkout_pending: Option<u64>,
    /// Share for editing was asked for: show the invite when it arrives.
    pending_invite: bool,
    dirty: updates::Dirty,
    editor_3d: bool,
    plugins: palette::Plugins,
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
        let startup = startup::parse(std::env::args_os().skip(1));
        let mut create = matches!(startup, Startup::NewForm);
        cx.spawn_in(window, async move |editor, cx| {
            while let Ok(reply) = replies.recv().await {
                if editor
                    .update_in(cx, |this, window, cx| {
                        if reply.activate {
                            startup::activate_from_hub(window);
                        }
                        let on_dashboard = this.state["project"].is_null();
                        let project_path = this.state["project_path"].clone();
                        let mut refresh =
                            reply.error.is_some() || this.can_paste != reply.can_paste;
                        let check_project = this.problems.as_ref().is_some_and(|p| !p.read(cx).git)
                            && reply.messages.iter().any(|m| {
                                matches!(m, updates::Message::Full(_) | updates::Message::Patch(_))
                            });
                        for message in reply.messages {
                            refresh |= !matches!(
                                message,
                                updates::Message::Log(_) | updates::Message::Status(_)
                            );
                            if let updates::Message::Status(next) = &message {
                                let old = &this.state["status"];
                                if this.inspecting_blend() {
                                    refresh |= old.is_null() != next.is_null()
                                        || old["volumes"] != next["volumes"]
                                        || old["volume_trace"] != next["volume_trace"];
                                }
                                if old["encounter_trace"] != next["encounter_trace"]
                                    || old["workbench"] != next["workbench"]
                                {
                                    refresh = true;
                                    this.dirty.actors = true;
                                }
                            }
                            this.dirty.apply(&mut this.state, message);
                        }
                        if this.pending_invite {
                            if let Some(invite) = this.state["coedit"]["invite"].as_str() {
                                this.pending_invite = false;
                                let invite = dialogs::Action::Invite(invite.to_owned());
                                this.open_dialog(invite, window, cx);
                            } else if reply.error.is_some() {
                                this.pending_invite = false;
                            }
                        }
                        // Wait for the backend's default project directory before opening the form.
                        if create && !this.state.is_null() {
                            create = false;
                            this.new_project(window, cx);
                        }
                        if std::mem::take(&mut this.dirty.log)
                            && let Some(log) = &this.run_log
                        {
                            log.update(cx, |log, cx| log.sync(&this.state, cx));
                        }
                        if std::mem::take(&mut this.dirty.status)
                            && let Some(panel) = &this.profiler
                        {
                            panel.update(cx, |panel, cx| panel.sync(&this.state, cx));
                        }
                        match reply.panel {
                            Some(backend::PanelReply::Loom(token, result)) => {
                                if let Some(modal) = &this.modal {
                                    modal.loom_reply(token, result, cx);
                                }
                            }
                            Some(backend::PanelReply::Mcp(token, result)) => {
                                if let Some(modal) = &this.modal {
                                    modal.mcp_reply(token, result, cx);
                                }
                            }
                            Some(backend::PanelReply::Scripts(token, result)) => {
                                if let Some(modal) = &this.modal {
                                    modal.script_reply(token, result, cx);
                                }
                            }
                            Some(backend::PanelReply::Interface(token, result)) => {
                                this.interface.reply(token, result, cx);
                            }
                            Some(backend::PanelReply::Scene(token, result)) => {
                                if let Some(modal) = &this.modal {
                                    modal.scene_reply(token, result, cx);
                                }
                            }
                            Some(backend::PanelReply::Player(token, result)) => {
                                if let Some(actors) = &this.actors {
                                    actors.read(cx).inspector.clone().update(cx, |view, cx| {
                                        view.player_reply(token, result, cx)
                                    });
                                }
                            }
                            Some(backend::PanelReply::Plugins(token, result)) => {
                                if let Some(panel) = this
                                    .plugin_views
                                    .values()
                                    .find(|p| p.read(cx).awaiting(token))
                                    .or(this.plugin_dock.as_ref())
                                    .or(this.parked_plugins.as_ref())
                                {
                                    panel.update(cx, |panel, cx| panel.receive(token, result, cx));
                                } else if let Some(modal) = &this.modal {
                                    modal.plugin_reply(token, result, cx);
                                }
                            }
                            Some(backend::PanelReply::Assets(token, result)) => {
                                if let Some(panel) = &this.assets {
                                    panel.update(cx, |p, cx| p.receive(token, result, cx));
                                }
                            }
                            None => {}
                        }
                        if let Some(reply) = reply.build
                            && let Some(modal) = &this.modal
                        {
                            modal.build_reply(reply, cx);
                        }
                        if let Some(result) = reply.device {
                            this.device_reply(result, cx);
                            refresh = true;
                        }
                        if let Some((token, _)) = &reply.problems
                            && Some(*token) == this.checkout_pending
                        {
                            this.checkout_pending = None;
                            refresh = true;
                        }
                        let checkout = reply.problems.as_ref().is_some_and(|(_, result)| {
                            result.as_ref().is_ok_and(|v| v["git"]["reloaded"] == true)
                        });
                        if let Some((token, result)) = reply.problems
                            && token == this.problems_query
                            && let Some(panel) = &this.problems
                        {
                            panel.update(cx, |p, cx| p.receive(result, cx));
                        }
                        if !refresh && !checkout {
                            return;
                        }
                        let changed_project = on_dashboard != this.state["project"].is_null()
                            || (!on_dashboard && project_path != this.state["project_path"]);
                        if changed_project || checkout {
                            this.library = Default::default();
                            this.interface = Default::default();
                            this.devices = Default::default();
                            this.reset_dock(cx);
                            this.workspace = Workspace::default();
                            this.modal = None;
                            this.close_game(window, cx);
                            this.editor = None;
                            this.actors = None;
                            this.dirty = updates::Dirty::all();
                            this.assets = None;
                            this.plugin_dock = None;
                            this.parked_plugins = None;
                            this.plugin_views.clear();
                            this.run_log = None;
                            this.profiler = None;
                            if changed_project {
                                this.close_problems();
                            }
                            this.focus.focus(window, cx);
                        }
                        this.refresh_plugin_views(cx);
                        if check_project && this.problems.is_some() {
                            this.problems_refresh = Some(cx.spawn(async move |editor, cx| {
                                cx.background_executor()
                                    .timer(std::time::Duration::from_millis(700))
                                    .await;
                                let _ = editor.update(cx, |this, cx| this.refresh_problems(cx));
                            }));
                        }
                        if let Some(error) = reply.error {
                            // Restore any inspector edit the backend rejected.
                            this.dirty.actors = true;
                            this.project_error(error, window, cx);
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
        Self::watch_library(window, cx);
        let appearance = app_settings::Appearance::load();
        let mut editor = Self {
            moving: Default::default(),
            focus,
            shortcuts: shortcuts::bindings(&blockloom_app::keymap::overrides()),
            kit: frame::kit(cx, appearance.is_dark(dark(window))),
            appearance,
            reports: Default::default(),
            editor: None,
            actors: None,
            workspace: Default::default(),
            devices: Default::default(),
            interface: Default::default(),
            actor_width: Default::default(),
            palette_width: Default::default(),
            modal: None,
            loom_account: Default::default(),
            library: Default::default(),
            route,
            game: None,
            assets: None,
            plugin_dock: None,
            parked_plugins: None,
            plugin_views: Default::default(),
            run_log: None,
            profiler: None,
            watching_metrics: false,
            problems: None,
            problems_refresh: None,
            problems_query: 0,
            checkout_pending: None,
            pending_invite: false,
            dirty: Default::default(),
            editor_3d: false,
            plugins: Default::default(),
            can_paste: false,
            commands,
            state: Value::Null,
            error: None,
        };
        match startup {
            Startup::Open(path) => editor.open_folder(&path, cx),
            Startup::Create(args) => editor.request("create_project", args, cx),
            Startup::NewForm | Startup::Library => {}
        }
        editor
    }

    fn sync_actor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut actor = match actor::selected_actor(&self.state) {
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
        if self.plugins.sync(&self.state["plugins"]["blocks"]) {
            self.editor = None;
        }
        self.plugins.prepare(&mut actor.document);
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
                let config =
                    self.plugins
                        .config(&canvas.read(cx).registry(), &actor.document, three_d);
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
        let registry = self.plugins.registry();
        let config = self.plugins.config(&registry, &actor.document, three_d);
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
        cx.subscribe_in(
            &editor,
            window,
            |this, source, event: &CanvasEvent, window, cx| {
                if !this
                    .editor
                    .as_ref()
                    .is_some_and(|(_, active)| *active == *source)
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
                if this.canvas_dialog(event, window, cx) {
                    return;
                }
                if let Some((cmd, args)) = this
                    .plugins
                    .command(event, source.read(cx).canvas.read(cx).document())
                {
                    this.request(cmd, args, cx);
                } else {
                    this.error = Some("This action is available in the Qt editor.".into());
                    cx.notify();
                }
            },
        )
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
            self.checkout_pending = None;
            self.library.failed_request();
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

    fn open_game(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.game.is_some() {
            return;
        }
        if self.state["runtime_available"] != true {
            self.error =
                Some("Game runtime missing. Place blockloom-runtime beside the editor.".into());
        } else {
            let game = cx.new(|cx| game::Game::new(self.commands.clone(), &self.route, window, cx));
            cx.subscribe(&game, |_, _, _: &game::HintChanged, cx| cx.notify())
                .detach();
            self.game = Some(game);
            self.dirty.game = true;
            self.apply_scene(cx);
            self.request("show_game", json!({}), cx);
        }
        cx.notify();
    }

    fn close_problems(&mut self) {
        self.problems_refresh = None;
        self.problems = None;
    }

    fn refresh_problems(&mut self, cx: &mut Context<Self>) {
        if let Some(panel) = &self.problems {
            self.problems_query += 1;
            if panel.read(cx).git {
                self.request(
                    "project_git",
                    json!({"token":self.problems_query,"path":self.state["project_path"]}),
                    cx,
                );
            } else {
                self.request("read_problems", self.problems_query.into(), cx);
            }
        }
    }

    fn toggle_problems(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_problems(false, window, cx);
    }

    fn open_problems(&mut self, git: bool, window: &mut Window, cx: &mut Context<Self>) {
        use problems::{Action, Problems};
        self.problems_refresh = None;
        if self
            .problems
            .as_ref()
            .is_some_and(|p| p.read(cx).git == git)
        {
            self.close_problems();
            self.focus.focus(window, cx);
        } else {
            self.assets = None;
            self.run_log = None;
            self.profiler = None;
            let panel = cx.new(|cx| Problems::new(self.kit.clone(), git, window, cx));
            cx.subscribe_in(
                &panel,
                window,
                |this, source, event: &Action, window, cx| {
                    if this.problems.as_ref() != Some(source) {
                        return;
                    }
                    match event {
                        Action::Close => {
                            this.close_problems();
                            this.focus.focus(window, cx);
                            cx.notify();
                        }
                        Action::Git(args) => {
                            this.problems_query += 1;
                            if matches!(args["action"].as_str(), Some("switch" | "merge" | "track"))
                            {
                                this.checkout_pending = Some(this.problems_query);
                                this.focus.focus(window, cx);
                                cx.notify();
                            }
                            let mut args = args.clone();
                            args["token"] = this.problems_query.into();
                            args["path"] = this.state["project_path"].clone();
                            this.request("project_git", args, cx);
                        }
                        Action::Initialize(object_format) => {
                            this.problems_query += 1;
                            this.request(
                                "init_project_git",
                                json!({
                                    "objectFormat": object_format,
                                    "token": this.problems_query,
                                    "path": this.state["project_path"]
                                }),
                                cx,
                            );
                        }
                        Action::Refresh => {
                            this.problems_refresh = None;
                            this.refresh_problems(cx);
                        }
                        Action::Reveal(path) => {
                            this.request("open_asset_location", json!({"path":path}), cx)
                        }
                    }
                },
            )
            .detach();
            self.problems = Some(panel);
            self.refresh_problems(cx);
        }
        cx.notify();
    }

    fn shortcut(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.state["project"].is_null() {
            self.dashboard_key(event, window, cx);
            return;
        }
        // Let the platform deliver text input to the active scene field.
        // Stopping key propagation on the popup also suppresses text commits.
        if self.modal.is_some()
            || self
                .plugin_dock
                .as_ref()
                .is_some_and(|panel| panel.read(cx).editing(window, cx))
            || self.editing_plugin_options(window, cx)
            || self.checkout_pending.is_some()
            || self
                .problems
                .as_ref()
                .is_some_and(|p| p.read(cx).editing(window, cx))
            || self.editing_scene_field(window, cx)
            || self.workspace.popup_open()
            || cx.has_active_drag()
            || (self.workspace.editor_shown()
                && self
                    .actors
                    .as_ref()
                    .is_some_and(|actors| actors.read(cx).menu_open()))
        {
            return;
        }
        let Some(cmd) = shortcuts::action(&self.shortcuts, &event.keystroke) else {
            self.scene_key(event, window, cx);
            return;
        };
        if !event.is_held || matches!(cmd, "undo" | "redo" | "step_project") {
            self.run_action(cmd, window, cx);
        }
        cx.stop_propagation();
    }

    fn play(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_tab(Tab::Game, window, cx);
        if let Some(game) = &self.game {
            game.read(cx).focus.clone().focus(window, cx);
            self.request("run_project", json!({}), cx);
        }
    }

    fn close_game(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(game) = self.game.take() {
            game.update(cx, |game, _| game.clear_frame(window));
            self.focus.focus(window, cx);
        }
    }
}

const ERROR_HEIGHT: f64 = 40.;

fn plugin_blocker(error: &str) -> bool {
    let lower = error.to_ascii_lowercase();
    lower.contains("project runtime")
        || lower.contains("project's runtime")
        || lower.contains("plugin manager")
        || (lower.contains("engine plugin")
            && (lower.contains("runtime") || lower.contains("plugins")))
        || (lower.contains("trust ") && lower.contains("engine crate"))
}

impl Editor {
    fn error_row(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        let error = self.error.as_ref()?;
        let mut row = div()
            .flex()
            .flex_none()
            .h(px(ERROR_HEIGHT as f32))
            .items_center()
            .px_3()
            .gap_2()
            .bg(self.kit.c("dangerBackground"))
            .child(
                div()
                    .id("error-message")
                    .flex_1()
                    .min_w_0()
                    .max_h(px(36.))
                    .list_scroll_y(window, cx)
                    .child(error.clone()),
            );
        if plugin_blocker(error) {
            row = row.child(
                self.button("Open Plugins")
                    .on_click(cx.listener(|this, _, window, cx| this.open_plugins(window, cx))),
            );
        }
        Some(
            row.child(
                self.button("Dismiss")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.error = None;
                        cx.notify();
                    })),
            ),
        )
    }
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dark = self.appearance.is_dark(dark(window));
        if self.kit.dark != dark {
            self.kit = frame::kit(cx, dark);
            self.refresh_library_theme(window, cx);
            self.editor = None;
            self.actors = None;
            self.interface = Default::default();
            self.dirty = updates::Dirty::all();
            if self.assets.take().is_some() {
                self.toggle_assets(window, cx);
            } else if self.run_log.take().is_some() {
                self.toggle_log(window, cx);
            } else if self.profiler.take().is_some() {
                self.toggle_profiler(window, cx);
            } else if let Some(panel) = self.problems.take() {
                self.open_problems(panel.read(cx).git, window, cx);
            }
        }
        let open = !self.state["project"].is_null();
        if open {
            self.restore_layout(window, cx);
        }
        let watch = self.profiler.is_some() || self.inspecting_blend();
        if self.watching_metrics != watch {
            self.watching_metrics = watch;
            let _ = self
                .commands
                .send(("watch_render_metrics", self.watching_metrics.into()));
        }
        self.sync_devices(open && self.workspace.tab == Tab::Devices, window, cx);
        let sync_canvas = open && self.workspace.code_shown() && self.dirty.canvas;
        if self.dirty.actors || self.dirty.selection || sync_canvas {
            self.dirty.selection = false;
            if self.state["project"].is_null() {
                self.actors = None;
            } else {
                let three_d = self.state["project"]["world"]["mode"] == "ThreeD";
                if self
                    .actors
                    .as_ref()
                    .is_none_or(|a| a.read(cx).three_d != three_d)
                {
                    let panel =
                        cx.new(|cx| sidebar::Actors::new(self.kit.clone(), three_d, window, cx));
                    cx.subscribe_in(
                        &panel,
                        window,
                        |this, _, (cmd, args): &backend::Command, window, cx| {
                            let actor = || args["actorId"].as_str().unwrap_or_default().to_string();
                            let name = || args["name"].as_str().unwrap_or_default().to_string();
                            match *cmd {
                                "_gpui_open" => {
                                    if let Some(action) =
                                        commands::ACTIONS.iter().find(|a| args == a.id)
                                    {
                                        this.run_action(action.id, window, cx);
                                    }
                                }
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
        if open {
            self.restore_windows(window, cx);
            self.sync_plugin_tray(window, cx);
            self.save_layout(cx);
        }
        if sync_canvas {
            self.dirty.canvas = false;
            self.sync_actor(window, cx);
        }
        if std::mem::take(&mut self.dirty.game)
            && let Some(game) = &self.game
        {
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
        }
        let size = window.viewport_size();
        let gutter = 2. * frame::inset(window);
        let layout = Panels::new(
            f64::from(size.width) - gutter,
            &self.workspace,
            &self.actor_width,
            &self.palette_width,
        );
        if layout.actors > 0.
            && let Some(actors) = &self.actors
        {
            actors.update(cx, |actors, cx| actors.set_width(layout.actors, cx));
        }
        if self.workspace.code_shown()
            && let Some((_, editor)) = &self.editor
        {
            let log_height = if let Some(panel) = &self.problems {
                panel.read(cx).height(window)
            } else if self.docked_plugins().is_some()
                || self.assets.is_some()
                || self.run_log.is_some()
                || self.profiler.is_some()
            {
                run_log::height(window)
            } else {
                0.
            };
            let error_height = if self.error.is_some() {
                ERROR_HEIGHT
            } else {
                0.
            };
            let height = (f64::from(size.height)
                - error_height
                - gutter
                - workspace::HEADER
                - workspace::TABS
                - workspace::TRAY
                - log_height)
                .max(1.);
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
        let root = div()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::shortcut))
            .size_full()
            .flex()
            .flex_col()
            .font_family(FONT_FAMILY)
            .text_size(px(14.))
            .relative()
            .text_color(self.kit.c("text"));
        if let Some(modal) = &self.modal {
            let margin = frame::inset(window);
            if modal.view.read(cx).dim_margin != margin {
                modal.view.update(cx, |view, cx| {
                    view.dim_margin = margin;
                    view.dim_radius = f64::from(frame::corner(window));
                    cx.notify();
                });
            }
        }
        let page = if self.state.is_null() {
            root.child(frame::simple_header(&self.kit, self.moving.clone(), window))
                .children(self.error_row(window, cx))
                .child("Loading projects…")
        } else if self.state["project"].is_null() {
            root.child(frame::simple_header(&self.kit, self.moving.clone(), window))
                .when(!self.library.has_form(), |page| {
                    page.children(self.error_row(window, cx))
                })
                .child(div().flex_1().min_h_0().child(self.dashboard(window, cx)))
                .children(self.modal.as_ref().map(|m| m.view.clone()))
        } else {
            root.child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(self.project(&layout, window, cx)),
            )
            .child(self.tray_tabs(cx))
            .children(self.docked_plugins())
            .children(self.assets.clone())
            .children(self.run_log.clone())
            .children(self.profiler.clone())
            .children(self.problems.clone())
            .when(self.checkout_pending.is_some(), |page| {
                page.child(
                    div()
                        .id("git-checkout")
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .occlude()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(self.kit.c("panel").opacity(0.8))
                        .child("Checking and loading the project…"),
                )
            })
            .children(self.modal.as_ref().map(|m| m.view.clone()))
        };
        frame::frame(page.into_any_element(), &self.kit, window)
    }
}

#[cfg(test)]
mod tests {
    use super::plugin_blocker;

    #[test]
    fn runtime_blockers_offer_the_plugin_panel() {
        for message in [
            "This project's engine plugins need their own runtime: open Plugins and choose Build runtime.",
            "An engine plugin changed since this project's runtime was built: rebuild it.",
            "Trust com.example.ticker in the Plugin Manager before its engine crate is compiled",
        ] {
            assert!(plugin_blocker(message), "{message}");
        }
        assert!(!plugin_blocker("The project file is malformed."));
    }
}

fn main() {
    blockloom_core::crash::install("editor");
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
        cx.open_window(
            frame::options("Blockloom", "com.blockworked.Blockloom", cx),
            |window, cx| cx.new(|cx| Editor::new(window, cx)),
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
