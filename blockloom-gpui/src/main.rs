#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

mod actor;
mod app_settings;
mod arena;
mod assets;
mod backend;
mod block_run;
mod build_game;
mod captures;
mod commands;
mod creatures;
mod cutscenes;
mod devices;
mod dialogs;
mod first_script;
mod interface;
mod living;
mod machines;
mod planets;
mod plugins;
mod problems;
mod profiler;
mod project_settings;
mod systems;
mod workspace;
use workspace::{Panels, Tab, Workspace};
mod edits;
use blockloom_gpui::{frame, loom_auth, loom_publish};
mod creature_kit;
mod game;
mod graph_canvas;
mod layout;
mod library;
mod mcp_ui;
mod multiplayer;
#[cfg(target_os = "linux")]
mod native;
mod node_canvas;
mod publish;
#[cfg(target_os = "linux")]
mod ring;
mod skill_lab;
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
mod simulation;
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
    main_window: WindowHandle<Editor>,
    focus: FocusHandle,
    appearance: app_settings::Appearance,
    reports: app_settings::Reports,
    shortcuts: shortcuts::Shortcuts,
    kit: Rc<Kit>,
    editor: Option<(String, Entity<StitchEditor>)>,
    start_panel_hidden: bool,
    actors: Option<Entity<sidebar::Actors>>,
    inspector: Option<Entity<sidebar::Inspector>>,
    workspace: Workspace,
    interface: interface::Interface,
    devices: devices::Devices,
    palette_width: SidebarWidth,
    modal: Option<dialogs::Modal>,
    loom_account: publish::Account,
    library: library::Library,
    route: ring::Route,
    game: Option<Entity<game::Game>>,
    arena: Option<arena::Preview>,
    assets: Option<Entity<assets::Assets>>,
    plugin_manager: Option<Entity<plugins::Plugins>>,
    plugin_views: std::collections::HashMap<plugins::PanelKey, Entity<plugins::Plugins>>,
    run_log: Option<Entity<run_log::RunLog>>,
    profiler: Option<Entity<profiler::Profiler>>,
    cutscenes: Option<Entity<cutscenes::Cutscenes>>,
    living: Option<Entity<living::LivingPanel>>,
    machines: Option<Entity<machines::MachinesPanel>>,
    planets: Option<Entity<planets::PlanetsPanel>>,
    systems: Option<Entity<systems::SystemsPanel>>,
    captures: Option<Entity<captures::CapturesPanel>>,
    creatures: Option<Entity<creatures::CreaturesPanel>>,
    watching_metrics: bool,
    problems: Option<Entity<problems::Problems>>,
    git: Option<Entity<problems::Problems>>,
    problems_refresh: Option<Task<()>>,
    next_query: u64,
    problems_query: u64,
    git_query: u64,
    checkout_pending: Option<u64>,
    /// Share for editing was asked for: show the invite when it arrives.
    pending_invite: bool,
    dirty: updates::Dirty,
    /// A block to show once its actor's canvas is open: the actor, then it.
    reveal: Option<(String, String)>,
    editor_3d: bool,
    editor_checkpoint: bool,
    plugins: palette::Plugins,
    asset_choices: Option<Task<()>>,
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
        let main_window = window.window_handle().downcast::<Editor>().unwrap();
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let route = ring::Route::default();
        let (commands, replies, worker) = backend::start(route.clone());
        let stop = commands.clone();
        let mut handle = Some(worker);
        let quit_editor = cx.entity().downgrade();
        App::on_app_quit(cx, move |cx| {
            let _ = quit_editor.update(cx, |this, cx| {
                this.arena = None;
                this.close_all_detached_windows(cx);
            });
            let _ = stop.send(("quit", Value::Null));
            let worker = handle.take();
            async move {
                if let Some(worker) = worker {
                    let _ = worker.join();
                }
            }
        })
        .detach();
        cx.on_release(|this: &mut Editor, cx: &mut App| {
            this.close_all_detached_windows_app(cx);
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
                        let check_project = this
                            .panel_visible_anywhere(&workspace::PanelId::Problems)
                            && reply.messages.iter().any(|m| match m {
                                updates::Message::Full(_) | updates::Message::Patch(_) => true,
                                updates::Message::Blocks(run) => {
                                    run["failed"] != this.state["block_run"]["failed"]
                                }
                                _ => false,
                            });
                        for message in reply.messages {
                            refresh |= !matches!(
                                message,
                                updates::Message::Log(_)
                                    | updates::Message::Status(_)
                                    | updates::Message::Blocks(_)
                            );
                            if let updates::Message::Status(next) = &message {
                                let old = &this.state["status"];
                                if this.inspecting_blend() {
                                    refresh |= old.is_null() != next.is_null()
                                        || old["volumes"] != next["volumes"]
                                        || old["volume_trace"] != next["volume_trace"];
                                }
                                let selected =
                                    this.state["selected_actor"].as_str().unwrap_or_default();
                                if sidebar::inspector::live::of(old, selected)
                                    != sidebar::inspector::live::of(next, selected)
                                {
                                    refresh = true;
                                    this.dirty.actors = true;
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
                        if refresh && let Some(dialog) = &this.modal {
                            dialog.sync_multiplayer(&this.state, cx);
                            dialog.sync_layout(&this.state, cx);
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
                            && this.panel_visible_anywhere(&workspace::PanelId::RunLog)
                            && let Some(log) = &this.run_log
                        {
                            log.update(cx, |log, cx| log.sync(&this.state, cx));
                        }
                        if std::mem::take(&mut this.dirty.blocks) {
                            this.sync_block_run(cx);
                        }
                        if std::mem::take(&mut this.dirty.status) {
                            if this.panel_visible_anywhere(&workspace::PanelId::Profiler)
                                && let Some(panel) = &this.profiler
                            {
                                panel.update(cx, |panel, cx| panel.sync(&this.state, cx));
                            }
                            this.sync_living_run(cx);
                            this.sync_machines_run(cx);
                            this.sync_planets_run(cx);
                            this.sync_systems_run(cx);
                            this.sync_creatures_run(cx);
                        }
                        match reply.panel {
                            Some(backend::PanelReply::CreatureKit(id, result)) => {
                                let form =
                                    this.modal.as_ref().and_then(dialogs::Modal::creature_kit);
                                creature_kit::receive(form, &this.commands, id, result, cx);
                            }
                            Some(backend::PanelReply::Skill(id, result)) => {
                                if let Some(dialog) = &this.modal {
                                    dialog.skill_reply(id, result, cx);
                                }
                            }
                            Some(backend::PanelReply::Layout(id, result)) => {
                                let form = this.modal.as_ref().and_then(dialogs::Modal::layout);
                                layout::receive(form, &this.commands, id, result, cx);
                            }
                            Some(backend::PanelReply::Creatures(token, result)) => {
                                this.creatures_reply(token, result, cx);
                            }
                            Some(backend::PanelReply::Planets(token, result)) => {
                                this.planets_reply(token, result, cx);
                            }
                            Some(backend::PanelReply::Systems(token, result)) => {
                                this.systems_reply(token, result, cx);
                            }
                            Some(backend::PanelReply::Machines(token, result)) => {
                                this.machines_reply(token, result, cx);
                            }
                            Some(backend::PanelReply::Captures(token, result)) => {
                                this.captures_reply(token, result, cx);
                            }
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
                                if let Some(inspector) = &this.inspector {
                                    inspector.update(cx, |view, cx| {
                                        view.player_reply(token, result, cx)
                                    });
                                }
                            }
                            Some(backend::PanelReply::Plugins(token, result)) => {
                                if let Some(panel) = this
                                    .plugin_views
                                    .values()
                                    .find(|p| p.read(cx).awaiting(token))
                                    .cloned()
                                {
                                    panel.update(cx, |panel, cx| panel.receive(token, result, cx));
                                } else if let Some(manager) = this
                                    .plugin_manager
                                    .as_ref()
                                    .filter(|m| m.read(cx).awaiting(token))
                                    .cloned()
                                {
                                    manager
                                        .update(cx, |panel, cx| panel.receive(token, result, cx));
                                } else if let Some(modal) = &this.modal {
                                    modal.plugin_reply(token, result, cx);
                                }
                            }
                            Some(backend::PanelReply::Assets(token, result)) => {
                                this.refresh_asset_choices(cx);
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
                        let mut checkout = false;
                        if let Some(reply) = reply.problems {
                            match reply.source {
                                backend::ProblemsSource::Checks => {
                                    if reply.token == this.problems_query
                                        && let Some(panel) = &this.problems
                                    {
                                        panel
                                            .update(cx, |p, cx| p.receive_checks(reply.result, cx));
                                    }
                                }
                                backend::ProblemsSource::Git => {
                                    if Some(reply.token) == this.checkout_pending {
                                        this.checkout_pending = None;
                                        refresh = true;
                                    }
                                    checkout = reply
                                        .result
                                        .as_ref()
                                        .is_ok_and(|v| v["git"]["reloaded"] == true);
                                    if reply.token == this.git_query
                                        && let Some(panel) = &this.git
                                    {
                                        panel.update(cx, |p, cx| p.receive_git(reply.result, cx));
                                    }
                                }
                            }
                        }
                        if !refresh && !checkout {
                            return;
                        }
                        let changed_project = on_dashboard != this.state["project"].is_null()
                            || (!on_dashboard && project_path != this.state["project_path"]);
                        if changed_project
                            || checkout
                            || this.state["project"]["multiplayer"]["cohort"].is_null()
                        {
                            this.arena = None;
                        }
                        if changed_project || checkout {
                            this.close_all_detached_windows(cx);
                            this.library = Default::default();
                            this.interface = Default::default();
                            this.devices = Default::default();
                            this.workspace = Workspace::default();
                            this.modal = None;
                            this.close_game(window, cx);
                            this.editor = None;
                            this.actors = None;
                            this.inspector = None;
                            this.dirty = updates::Dirty::all();
                            this.assets = None;
                            this.plugins = Default::default();
                            this.refresh_asset_choices(cx);
                            this.plugin_manager = None;
                            this.plugin_views.clear();
                            this.run_log = None;
                            this.profiler = None;
                            this.cutscenes = None;
                            this.living = None;
                            this.machines = None;
                            this.planets = None;
                            this.systems = None;
                            this.captures = None;
                            // A repaint of the kit goes on in a copy with the same creatures.
                            let variants = this
                                .creatures
                                .take()
                                .filter(|panel| panel.read(cx).has_variants_for(&this.state));
                            this.problems_refresh = None;
                            this.problems = None;
                            if changed_project {
                                this.git = None;
                            }
                            this.focus.focus(window, cx);
                            if let Some(panel) = variants {
                                let shown = panel.read(cx).shown();
                                this.creatures = Some(panel);
                                if shown {
                                    // The copy's own layout first, or it closes the panel.
                                    this.restore_layout(window, cx);
                                    let panel = workspace::PanelId::Creatures;
                                    this.reveal_dock_panel(panel, window, cx);
                                }
                            }
                        }
                        this.refresh_plugin_views(cx);
                        this.sync_cutscenes(cx);
                        this.sync_living(cx);
                        this.sync_machines(cx);
                        this.sync_planets(cx);
                        this.sync_systems(cx);
                        this.sync_captures(cx);
                        this.sync_creatures(cx);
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
            main_window,
            focus,
            shortcuts: shortcuts::bindings(&blockloom_app::keymap::overrides()),
            kit: frame::kit(cx, appearance.is_dark(dark(window))),
            appearance,
            reports: Default::default(),
            editor: None,
            start_panel_hidden: false,
            actors: None,
            inspector: None,
            workspace: Default::default(),
            devices: Default::default(),
            interface: Default::default(),
            palette_width: Default::default(),
            modal: None,
            loom_account: Default::default(),
            library: Default::default(),
            route,
            game: None,
            arena: None,
            assets: None,
            plugin_manager: None,
            plugin_views: Default::default(),
            run_log: None,
            profiler: None,
            cutscenes: None,
            living: None,
            machines: None,
            planets: None,
            systems: None,
            captures: None,
            creatures: None,
            watching_metrics: false,
            problems: None,
            git: None,
            problems_refresh: None,
            next_query: 0,
            problems_query: 0,
            git_query: 0,
            checkout_pending: None,
            pending_invite: false,
            dirty: Default::default(),
            reveal: None,
            editor_3d: false,
            editor_checkpoint: false,
            plugins: Default::default(),
            asset_choices: None,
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

    fn refresh_choices(&self, cx: &mut Context<Self>) {
        if let Some((_, editor)) = &self.editor {
            let palette = editor.read(cx).palette.clone();
            let canvas = editor.read(cx).canvas.clone();
            palette.update(cx, |p, cx| {
                p.invalidate_catalog();
                cx.notify();
            });
            canvas.update(cx, |c, cx| c.refresh_suggestions(cx));
        }
    }

    fn refresh_asset_choices(&mut self, cx: &mut Context<Self>) {
        self.asset_choices = None;
        let Some(dir) = self.state["project_path"]
            .as_str()
            .map(std::path::PathBuf::from)
        else {
            return;
        };
        let references = self.plugins.inputs.references();
        self.asset_choices = Some(cx.spawn(async move |this, cx| {
            let files = cx
                .background_executor()
                .spawn(async move { references.load(&dir) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.plugins.inputs.set_files(files) {
                    this.refresh_choices(cx);
                }
            });
        }));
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
        let checkpoint = !self.state["project"]["checkpoint"].is_null();
        let mode_changed = std::mem::replace(&mut self.editor_3d, three_d) != three_d;
        if std::mem::replace(&mut self.editor_checkpoint, checkpoint) != checkpoint {
            self.editor = None;
        }
        if self.plugins.sync(&self.state["plugins"]["blocks"]) {
            self.editor = None;
            self.refresh_asset_choices(cx);
        }
        let choices_changed = self.plugins.inputs.sync(&self.state["project"], &actor.id);
        if self.plugins.inputs.files_changed() {
            self.refresh_asset_choices(cx);
        }
        self.plugins.prepare(&mut actor.document);
        if let Some((id, editor)) = &mut self.editor {
            let changed_actor = *id != actor.id;
            let canvas = editor.read(cx).canvas.clone();
            let palette = editor.read(cx).palette.clone();
            let old = canvas.read(cx).document();
            if choices_changed
                || mode_changed
                || old.variables != actor.document.variables
                || old.definitions != actor.document.definitions
                || old.list_editors != actor.document.list_editors
                || old.dict_editors != actor.document.dict_editors
            {
                let config = self.plugins.project_config(
                    &canvas.read(cx).registry(),
                    &actor.document,
                    three_d,
                    checkpoint,
                );
                palette.update(cx, |p, cx| {
                    p.config = config;
                    if choices_changed || mode_changed {
                        p.invalidate_catalog();
                    }
                    cx.notify();
                });
            }
            canvas.update(cx, |canvas, _| {
                canvas.accessible_name = Some(format!("{} blocks", actor.name));
                canvas.set_menu_setup(menu);
                canvas.set_commented(commented);
            });
            if changed_actor {
                self.start_panel_hidden = false;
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
        let config = self
            .plugins
            .project_config(&registry, &actor.document, three_d, checkpoint);
        let palette = cx.new(|cx| {
            let mut palette =
                StitchPalette::new(self.kit.clone(), registry.clone(), config, window, cx);
            if checkpoint {
                palette.set_category("events", cx);
            }
            palette
        });
        let canvas = cx.new(|cx| {
            let mut canvas = StitchCanvas::new(
                self.kit.clone(),
                registry,
                actor.document,
                (800., 600.),
                (32., 32.),
                cx,
            );
            canvas.set_wrap_rows(true);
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
                if this.editor_checkpoint
                    && matches!(event, blockstitch_gpui::palette::PaletteEvent::Action(_))
                {
                    this.error =
                        Some("Fixed room: use the key and checkpoint blocks in Events.".into());
                    cx.notify();
                    return;
                }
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
                if let CanvasEvent::MarkClicked(_) = event {
                    this.show_errors(window, cx);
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
                    this.error =
                        Some("This action is unavailable: choose another canvas command.".into());
                    cx.notify();
                }
            },
        )
        .detach();
        self.start_panel_hidden = false;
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
        if self.game.is_some() || !self.state["project"]["checkpoint"].is_null() {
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

    fn handle_sidebar_command(
        &mut self,
        (cmd, args): &backend::Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let actor = || args["actorId"].as_str().unwrap_or_default().to_string();
        let name = || args["name"].as_str().unwrap_or_default().to_string();
        match *cmd {
            "_gpui_show_asset" => {
                if let Some(path) = args["path"].as_str() {
                    self.show_asset(path, window, cx);
                }
            }
            "_gpui_edit_art" => {
                let scope = &args["scope"];
                if scope["folder"] == self.state["project_path"]
                    && scope["scene"] == self.state["project"]["active_scene"]
                    && scope["actorId"] == self.state["selected_actor"]
                {
                    let model = args["model"] == true;
                    if let Some(path) = args["path"].as_str() {
                        self.open_art(model, Some(path.into()), None, window, cx);
                    } else if let Some(visual) = args.get("originalVisual") {
                        let target = json!({
                            "project":scope["folder"], "scene":scope["scene"], "actorId":scope["actorId"],
                            "mode":self.state["project"]["world"]["mode"], "originalVisual":visual
                        });
                        self.open_art(model, None, Some(target), window, cx);
                    }
                }
            }
            "_gpui_open" => {
                if let Some(action) = commands::ACTIONS.iter().find(|a| args == a.id) {
                    self.run_action(action.id, window, cx);
                }
            }
            "_gpui_planet" => {
                let body = args["body"].as_str().unwrap_or_default();
                self.open_planet(body.into(), window, cx);
            }
            "_gpui_machine" => self.open_machine(actor(), window, cx),
            "_gpui_capture" => {
                let capture = args["capture"].as_str().unwrap_or_default();
                self.open_capture(capture.into(), window, cx);
            }
            "remove_actor" => {
                self.open_dialog(dialogs::Action::DeleteActor(actor(), name()), window, cx)
            }
            "rename_actor" => {
                self.open_dialog(dialogs::Action::RenameActor(actor(), name()), window, cx)
            }
            _ => self.request(cmd, args.clone(), cx),
        }
    }

    pub(crate) fn ensure_problems(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<problems::Problems> {
        use problems::{Action, Problems};
        if let Some(panel) = &self.problems {
            return panel.clone();
        }
        let panel = cx.new(|cx| Problems::new(self.kit.clone(), false, window, cx));
        cx.subscribe_in(
            &panel,
            window,
            |this, source, event: &Action, window, cx| {
                if this.problems.as_ref() != Some(source) {
                    return;
                }
                match event {
                    Action::Refresh => {
                        this.problems_refresh = None;
                        this.refresh_problems(cx);
                    }
                    Action::Reveal(path) => {
                        this.request("open_asset_location", json!({"path":path}), cx)
                    }
                    Action::Block(actor, block) => this.show_block(actor, block, window, cx),
                    Action::Git(_) | Action::Initialize(_) => {}
                }
            },
        )
        .detach();
        self.problems = Some(panel.clone());
        self.refresh_problems(cx);
        panel
    }

    pub(crate) fn ensure_git(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<problems::Problems> {
        use problems::{Action, Problems};
        if let Some(panel) = &self.git {
            return panel.clone();
        }
        let panel = cx.new(|cx| Problems::new(self.kit.clone(), true, window, cx));
        cx.subscribe_in(
            &panel,
            window,
            |this, source, event: &Action, window, cx| {
                if this.git.as_ref() != Some(source) {
                    return;
                }
                match event {
                    Action::Git(args) => {
                        this.next_query += 1;
                        this.git_query = this.next_query;
                        if matches!(args["action"].as_str(), Some("switch" | "merge" | "track")) {
                            this.checkout_pending = Some(this.git_query);
                            this.focus.focus(window, cx);
                            cx.notify();
                        }
                        let mut args = args.clone();
                        args["token"] = this.git_query.into();
                        args["path"] = this.state["project_path"].clone();
                        this.request("project_git", args, cx);
                    }
                    Action::Initialize(object_format) => {
                        this.next_query += 1;
                        this.git_query = this.next_query;
                        this.request(
                            "init_project_git",
                            json!({
                                "objectFormat": object_format,
                                "token": this.git_query,
                                "path": this.state["project_path"]
                            }),
                            cx,
                        );
                    }
                    Action::Refresh => {
                        this.refresh_git(cx);
                    }
                    Action::Reveal(path) => {
                        this.request("open_asset_location", json!({"path":path}), cx)
                    }
                    Action::Block(actor, block) => this.show_block(actor, block, window, cx),
                }
            },
        )
        .detach();
        self.git = Some(panel.clone());
        self.refresh_git(cx);
        panel
    }

    pub(crate) fn refresh_problems(&mut self, cx: &mut Context<Self>) {
        if self.problems.is_some() {
            self.next_query += 1;
            self.problems_query = self.next_query;
            self.request("read_problems", self.problems_query.into(), cx);
        }
    }

    pub(crate) fn refresh_git(&mut self, cx: &mut Context<Self>) {
        if self.git.is_some() {
            self.next_query += 1;
            self.git_query = self.next_query;
            self.request(
                "project_git",
                json!({"token":self.git_query,"path":self.state["project_path"]}),
                cx,
            );
        }
    }

    fn toggle_problems(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.toggle_dock_panel(workspace::PanelId::Problems, window, cx);
    }

    fn open_problems(&mut self, git: bool, window: &mut Window, cx: &mut Context<Self>) {
        let panel = if git {
            workspace::PanelId::Git
        } else {
            workspace::PanelId::Problems
        };
        self.toggle_dock_panel(panel, window, cx);
    }

    pub(crate) fn handle_detached_shortcut(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.state["project"].is_null()
            || self.modal.is_some()
            || self.checkout_pending.is_some()
            || self.workspace.popup_open()
            || cx.has_active_drag()
        {
            return false;
        }
        let Some(cmd) = shortcuts::action(&self.shortcuts, &event.keystroke) else {
            return false;
        };
        if !event.is_held || matches!(cmd, "undo" | "redo" | "step_project") {
            self.run_action(cmd, window, cx);
            if self.modal.is_some()
                || matches!(
                    cmd,
                    "editor.showCode"
                        | "editor.showGame"
                        | "editor.showInterface"
                        | "editor.showDevices"
                        | "editor.split"
                        | "run_project"
                )
            {
                window.activate_window();
            }
        }
        true
    }

    fn shortcut(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.state["project"].is_null() {
            self.dashboard_key(event, window, cx);
            return;
        }
        // Let the platform deliver text input to the active panel or scene field.
        // Stopping key propagation on the popup also suppresses text commits.
        if self.modal.is_some()
            || self.any_panel_editing(window, cx)
            || self.editing_plugin_options(window, cx)
            || self.checkout_pending.is_some()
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
        if !self.state["project"]["checkpoint"].is_null() {
            self.request("run_project", json!({}), cx);
            return;
        }
        if !self.state["project"]["multiplayer"]["cohort"].is_null() {
            self.error = self.play_arena(cx).err();
            cx.notify();
            return;
        }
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
            self.inspector = None;
            self.interface = Default::default();
            self.dirty = updates::Dirty::all();
            if let Some(assets) = &self.assets {
                assets.update(cx, |p, cx| p.set_kit(self.kit.clone(), window, cx));
            }
            if let Some(run_log) = &self.run_log {
                run_log.update(cx, |p, cx| p.set_kit(self.kit.clone(), window, cx));
            }
            if let Some(profiler) = &self.profiler {
                profiler.update(cx, |p, cx| p.set_kit(self.kit.clone(), window, cx));
            }
            if let Some(cutscenes) = &self.cutscenes {
                cutscenes.update(cx, |p, cx| p.set_kit(self.kit.clone(), cx));
            }
            if let Some(planets) = &self.planets {
                planets.update(cx, |p, cx| p.set_kit(self.kit.clone(), cx));
            }
            if let Some(systems) = &self.systems {
                systems.update(cx, |p, cx| p.set_kit(self.kit.clone(), cx));
            }
            if let Some(machines) = &self.machines {
                machines.update(cx, |p, cx| p.set_kit(self.kit.clone(), cx));
            }
            if let Some(captures) = &self.captures {
                captures.update(cx, |p, cx| p.set_kit(self.kit.clone(), cx));
            }
            if let Some(creatures) = &self.creatures {
                creatures.update(cx, |p, cx| p.set_kit(self.kit.clone(), cx));
            }
            if let Some(living) = &self.living {
                living.update(cx, |p, cx| p.set_kit(self.kit.clone(), cx));
            }
            if let Some(problems) = &self.problems {
                problems.update(cx, |p, cx| p.set_kit(self.kit.clone(), window, cx));
            }
            if let Some(git) = &self.git {
                git.update(cx, |p, cx| p.set_kit(self.kit.clone(), window, cx));
            }
        }
        let open = !self.state["project"].is_null();
        if open {
            self.restore_layout(window, cx);
            if !self.state["project"]["checkpoint"].is_null() {
                if self.game.is_some() {
                    self.close_game(window, cx);
                }
                if matches!(self.workspace.tab, Tab::Interface | Tab::Devices) {
                    self.select_tab(Tab::Code, window, cx);
                }
            }
        }
        self.sync_devices(open && self.workspace.tab == Tab::Devices, window, cx);
        let sync_canvas = open && self.workspace.code_shown() && self.dirty.canvas;
        if self.dirty.actors || self.dirty.selection || sync_canvas {
            self.dirty.selection = false;
            if self.state["project"].is_null() {
                self.actors = None;
                self.inspector = None;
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
                        |this, _, cmd: &backend::Command, window, cx| {
                            this.handle_sidebar_command(cmd, window, cx);
                        },
                    )
                    .detach();
                    self.actors = Some(panel);
                    self.dirty.actors = true;
                }
                if self
                    .inspector
                    .as_ref()
                    .is_none_or(|i| i.read(cx).is_3d() != three_d)
                {
                    let panel =
                        cx.new(|cx| sidebar::Inspector::new(&self.kit, three_d, window, cx));
                    cx.subscribe_in(
                        &panel,
                        window,
                        |this, _, cmd: &backend::Command, window, cx| {
                            this.handle_sidebar_command(cmd, window, cx);
                        },
                    )
                    .detach();
                    self.inspector = Some(panel);
                    self.dirty.actors = true;
                }
                if let Some(panel) = &self.actors {
                    panel.update(cx, |panel, cx| {
                        panel.sync(&self.state, self.dirty.actors, cx)
                    });
                }
                if let Some(panel) = &self.inspector {
                    panel.update(cx, |panel, cx| panel.sync(&self.state, cx));
                }
            }
            self.dirty.actors = false;
        }
        if open {
            self.restore_windows(window, cx);
            self.sync_panel_hosts(window, cx);
            self.sync_detached_windows(cx);
            self.save_layout(cx);
        }
        if open
            && self.workspace.code_shown()
            && std::mem::take(&mut self.dirty.choices)
            && !sync_canvas
            && self.plugins.inputs.sync(
                &self.state["project"],
                self.state["selected_actor"].as_str().unwrap_or_default(),
            )
        {
            if self.plugins.inputs.files_changed() {
                self.refresh_asset_choices(cx);
            }
            self.refresh_choices(cx);
        }
        if sync_canvas {
            self.dirty.canvas = false;
            self.sync_actor(window, cx);
            self.sync_block_run(cx);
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
                g.set_headset(self.state["headset"].as_str(), cx);
                g.connect(port, window, cx);
            });
        }
        let size = window.viewport_size();
        let gutter = 2. * frame::inset(window);
        let error_height = if self.error.is_some() {
            ERROR_HEIGHT
        } else {
            0.
        };
        let usable_h = (f64::from(size.height)
            - error_height
            - gutter
            - workspace::HEADER
            - workspace::TABS
            - workspace::TRAY)
            .max(1.);
        let layout = Panels::new(
            f64::from(size.width) - gutter,
            usable_h,
            &self.workspace,
            &self.palette_width,
            &|panel| self.panel_available(panel),
        );
        self.sync_resolved_dock(&layout.dock, window, cx);
        self.show_cutscenes(cx);
        self.show_living(cx);
        self.show_machines(cx);
        self.show_planets(cx);
        self.show_systems(cx);
        self.show_captures(cx);
        self.show_creatures(cx);
        let watch = self.panel_visible_anywhere(&workspace::PanelId::Profiler)
            || self.panel_visible_anywhere(&workspace::PanelId::Living)
            || self.panel_visible_anywhere(&workspace::PanelId::Machines)
            || self.panel_visible_anywhere(&workspace::PanelId::Planets)
            || self.panel_visible_anywhere(&workspace::PanelId::Systems)
            || self.panel_visible_anywhere(&workspace::PanelId::Creatures)
            || self.inspecting_blend();
        if self.watching_metrics != watch {
            self.watching_metrics = watch;
            let _ = self
                .commands
                .send(("watch_render_metrics", self.watching_metrics.into()));
        }
        if self.workspace.code_shown()
            && let Some((_, editor)) = &self.editor
        {
            let height = layout.dock.center_h.max(1.);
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
            modal.fit_content(window, cx);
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
            .children(self.bottom_dock(&layout, cx))
            .child(self.tray_tabs(layout.width, cx))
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
