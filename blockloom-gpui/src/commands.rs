//! Shared command routing for the native palette and the editor's keymap.
use crate::{Editor, Tab, dialogs::Content, frame, shortcuts, workspace::PanelId};
use blockstitch_gpui::{
    controls::{ControlEvent, Kit, StitchControl},
    popups::StitchDialog,
};
use blockstitch_view::{
    controls::{Control, Field},
    popups::{Dialog, MenuItem},
};
use gpui::{prelude::*, *};
use serde_json::{Value, json};
use std::rc::Rc;

type Text = &'static str;
#[derive(Clone, Copy)]
pub(super) struct Action {
    pub id: Text,
    title: Text,
    group: Text,
    icon: Text,
}
const fn action(id: Text, title: Text, group: Text, icon: Text) -> Action {
    Action {
        id,
        title,
        group,
        icon,
    }
}
const INSPECT: Text = "Diagnostics";
pub(super) const ACTIONS: &[Action] = &[
    action("save_project", "Save project", "File", "save"),
    action("editor.build", "Build a standalone game", "File", "package"),
    action(
        "editor.projectSettings",
        "Project settings",
        "File",
        "settings",
    ),
    action("editor.publish", "Publish to Loom", "File", "upload"),
    action("editor.appSettings", "App settings", "Edit", "settings"),
    action("editor.import", "Import a game", "File", "upload"),
    action("editor.export", "Export this project", "File", "download"),
    action("close_project", "All projects", "File", "folder-open"),
    action("editor.shareEdit", "Share for editing", "File", "radio"),
    action("editor.joinEdit", "Join a shared project", "File", "link"),
    action("stop_edit", "Stop editing together", "File", "unplug"),
    action("undo", "Undo", "Edit", "undo-2"),
    action("redo", "Redo", "Edit", "redo-2"),
    action("editor.showCode", "Code", "View", "blocks"),
    action("editor.showGame", "Game", "View", "gamepad-2"),
    action("editor.showInterface", "Interface", "View", "layout-grid"),
    action("editor.showDevices", "Devices", "View", "smartphone"),
    action("editor.split", "Game beside the code", "View", "columns-2"),
    action("editor.addActor", "Add actor", "Create", "plus"),
    action("editor.newImage", "New drawing", "Create", "brush"),
    action("editor.newModel", "New model", "Create", "box"),
    action("editor.new2DScene", "New 2D scene", "Create", "layout-grid"),
    action("editor.new3DScene", "New 3D scene", "Create", "layers"),
    action("editor.actors", "Actors", "View", "panel-left"),
    action(
        "editor.inspector",
        "Inspector",
        "View",
        "sliders-horizontal",
    ),
    action("editor.blocks", "Blocks", "View", "panels-top-left"),
    action("editor.resetLayout", "Reset layout", "Window", "rotate-ccw"),
    action(
        "editor.swapSidebars",
        "Swap sidebars",
        "Window",
        "arrow-right",
    ),
    action("editor.ai", "AI connections", "Tools", "plug-zap"),
    action("editor.assets", "Assets", "View", "folder"),
    action("editor.renameActor", "Rename actor", "Actor", "pencil"),
    action("editor.scripts", "Rust scripts", "Actor", "file-code"),
    action("editor.material", "Material", "Actor", "palette"),
    action("editor.terrain", "Terrain", "Actor", "map"),
    action("editor.lighting", "Lighting", "Scene", "sun"),
    action(
        "editor.simulation",
        "Simulation graph",
        "Project",
        "workflow",
    ),
    action(
        "editor.creatureSurfaces",
        "Creature surfaces",
        "Tools",
        "palette",
    ),
    action("editor.creatureKit", "Creature kit", "Tools", "paw-print"),
    action("editor.skillLab", "Skill Lab", "Tools", "flask-conical"),
    action("editor.roomLayout", "Room layout", "Tools", "layout-grid"),
    action("editor.plugins", "Plugins", "Project", "puzzle"),
    action("editor.runLog", "Run log", "View", "scroll"),
    action(
        "editor.versionControl",
        "Version control (Git)",
        "View",
        "git-branch",
    ),
    action("editor.problems", "Problems", "View", "triangle-alert"),
    action("editor.profiler", "Profiler", "View", "gauge"),
    action("editor.cutscenes", "Cutscenes", "View", "video"),
    action("editor.living", "Living world", "View", "sprout"),
    action("editor.machines", "Machines", "View", "cog"),
    action("editor.planets", "Planets", "View", "globe"),
    action("editor.systems", "Star system", "View", "orbit"),
    action("editor.captures", "Captures", "View", "camera"),
    action("editor.creatures", "Creatures", "View", "dna"),
    action("run_project", "Play", "Run", "play"),
    action("editor.run_in_vr", "Play on the headset", "Run", "glasses"),
    action("stop_project", "Stop", "Run", "square"),
    action("editor.pause", "Pause", "Run", "pause"),
    action("editor.multiplayer", "Multiplayer", "Run", "signal"),
    action("editor.blockRun", "Show running blocks", "Run", "eye"),
    action("step_project", "Advance one tick", "Run", "step-forward"),
    action("run_tests", "Run playmode tests", "Run", "flask-conical"),
    action("close_runtime", "Close game", "Run", "monitor-x"),
    action("editor.palette", "Command palette", "Edit", "search"),
    action("editor.shortcuts", "Keyboard shortcuts", "Edit", "keyboard"),
    // Only expose queries that can run without arguments or an extra confirmation.
    action("physics_check", "Check physics", INSPECT, "gauge"),
    action(
        "pipeline_status",
        "Asset pipeline status",
        INSPECT,
        "folder",
    ),
    action("plugin_list", "List plugins", INSPECT, "plug-zap"),
    action(
        "plugin_diagnostics",
        "Plugin diagnostics",
        INSPECT,
        "plug-zap",
    ),
    action(
        "list_locales",
        "List project languages",
        INSPECT,
        "languages",
    ),
];

fn rename_target(state: &Value) -> Option<(&str, &str)> {
    let id = state["selected_actor"].as_str()?;
    let actor = state["project"]["actors"]
        .as_array()?
        .iter()
        .find(|a| a["id"] == id)?;
    Some((id, actor["name"].as_str()?))
}

fn unavailable(id: &str, state: &Value, game: bool) -> Option<Text> {
    let running = state["running"] == true;
    Some(match id {
        "editor.addActor" | "editor.actors" | "editor.inspector"
            if crate::sidebar::fixed_room(state) =>
        {
            "Fixed room: edit key bindings in Code or Checkpoints"
        }
        "editor.addActor" if crate::sidebar::checkpoint_scene(state) && running => {
            "Stop Play first"
        }
        "editor.assets" | "editor.newImage" | "editor.newModel" | "editor.scripts"
        | "editor.material" | "editor.terrain" | "editor.lighting" | "editor.new2DScene"
        | "editor.new3DScene" | "editor.simulation" | "editor.roomLayout" | "editor.skillLab"
        | "editor.plugins" | "editor.cutscenes" | "editor.living" | "editor.machines"
        | "editor.planets" | "editor.systems"
            if !state["project"]["checkpoint"].is_null() =>
        {
            "Checkpoint room: use Code or Checkpoints"
        }
        "editor.publish"
        | "editor.shareEdit"
        | "editor.joinEdit"
        | "editor.multiplayer"
        | "editor.run_in_vr"
        | "editor.showDevices"
        | "editor.showInterface"
        | "editor.pause"
        | "step_project"
        | "run_tests"
        | "editor.blockRun"
        | "editor.profiler"
            if !state["project"]["checkpoint"].is_null() =>
        {
            "Checkpoint rooms run offline: use Play"
        }
        "editor.publish" if !crate::publish::enabled() => "Publishing disabled",
        "editor.build" | "editor.publish"
            if !state["project"]["multiplayer"]["cohort"].is_null() =>
        {
            "Arenas run from a saved project. Use Play to preview both players"
        }
        "editor.build" | "editor.export" | "undo" | "redo"
            if running && !state["project"]["checkpoint"].is_null() =>
        {
            "Stop Play first"
        }
        "undo" if state["can_undo"] != true => "Nothing to undo",
        "redo" if state["can_redo"] != true => "Nothing to redo",
        "run_project" if running => "Already playing",
        "editor.multiplayer" if !state["project"]["multiplayer"]["cohort"].is_null() => {
            "Edit the arena in Project settings"
        }
        "editor.run_in_vr" if state["project"]["world"]["mode"] != "ThreeD" => {
            "Open a 3D scene first"
        }
        "editor.run_in_vr"
        | "editor.publish"
        | "editor.terrain"
        | "editor.material"
        | "editor.renameActor"
        | "editor.scripts"
        | "editor.lighting"
        | "editor.newImage"
        | "editor.newModel"
        | "editor.new2DScene"
        | "editor.new3DScene"
        | "editor.simulation"
        | "editor.roomLayout"
        | "editor.creatureKit"
        | "editor.creatureSurfaces"
        | "editor.skillLab"
            if running || state["paused"] == true =>
        {
            "Stop playback first"
        }
        "editor.skillLab" | "editor.renameActor" if rename_target(state).is_none() => {
            "Select an actor"
        }
        "editor.terrain" | "editor.material" | "editor.scripts" | "editor.blocks"
            if !state["selected_actor"].is_string() =>
        {
            "Select an actor"
        }
        "stop_project" | "editor.pause" | "step_project" if !running => "Start playback first",
        "editor.multiplayer"
            if state["project"]["multiplayer"]["enabled"] != true
                && state["lan_session"]["enabled"] != true =>
        {
            "Enable LAN multiplayer in Project settings"
        }
        "step_project" if state["paused"] != true => "Pause first",
        "close_runtime" if !game && state["runtime_open"] != true => "Game closed",
        "editor.shareEdit"
            if !state["coedit"].is_null() && !state["coedit"]["invite"].is_string() =>
        {
            "Only the host can share"
        }
        "editor.joinEdit" if !state["coedit"].is_null() => "Already connected",
        "stop_edit" if state["coedit"].is_null() => "No shared session",
        _ => return None,
    })
}

pub(crate) fn enabled(id: &str, state: &Value, game: bool) -> bool {
    unavailable(id, state, game).is_none()
}

impl Editor {
    fn action_reason(&self, id: Text) -> Option<Text> {
        match id {
            "stop_project" if self.arena.is_some() => None,
            "run_project" if self.arena.is_some() => Some("Already playing"),
            _ => unavailable(id, &self.state, self.game.is_some()),
        }
    }

    pub(crate) fn command_item(&self, id: Text) -> MenuItem {
        let command = ACTIONS
            .iter()
            .find(|a| a.id == id)
            .expect("Unknown toolbar command");
        let (title, icon) = command.label(&self.state);
        let reason = self.action_reason(id);
        MenuItem {
            text: title.into(),
            icon_name: icon.into(),
            enabled: reason.is_none(),
            shortcut_text: reason
                .map(str::to_owned)
                .unwrap_or_else(|| self.shortcuts.keys(id).first().cloned().unwrap_or_default()),
            ..Default::default()
        }
    }

    pub(super) fn run_action(&mut self, id: Text, window: &mut Window, cx: &mut Context<Self>) {
        if self.state["project"].is_null() || self.action_reason(id).is_some() {
            return;
        }
        match id {
            "stop_project" if self.arena.is_some() => {
                self.arena = None;
                cx.notify();
            }
            "editor.palette" | "editor.shortcuts" => {
                self.open_commands(id == "editor.shortcuts", window, cx)
            }
            "editor.publish" => self.open_publish(window, cx),
            "editor.build" => self.open_build(window, cx),
            "editor.multiplayer" => self.open_multiplayer(window, cx),
            "editor.appSettings" => self.open_app_settings(window, cx),
            "editor.projectSettings" => self.open_project_settings(window, cx),
            "editor.export" => self.export_project(cx),
            "editor.import" => self.import_project(cx),
            "editor.addActor" => self.choose_actor_shape(window, cx),
            "editor.renameActor" => {
                if let Some((id, name)) = rename_target(&self.state) {
                    self.open_dialog(
                        crate::dialogs::Action::RenameActor(id.into(), name.into()),
                        window,
                        cx,
                    );
                }
            }
            "editor.newImage" | "editor.newModel" => {
                self.new_art(id == "editor.newModel", window, cx)
            }
            "editor.new2DScene" | "editor.new3DScene" => {
                self.new_scene(id == "editor.new3DScene", window, cx)
            }
            "editor.actors" => self.toggle_dock_panel(PanelId::Actors, window, cx),
            "editor.inspector" => self.toggle_dock_panel(PanelId::Inspector, window, cx),
            "editor.blocks" => self.toggle_blocks(window, cx),
            "editor.resetLayout" => self.reset_layout(window, cx),
            "editor.swapSidebars" => self.swap_sidebars(cx),
            "editor.creatureSurfaces" => self.open_kit(true, window, cx),
            "editor.creatureKit" => self.open_creature_kit(window, cx),
            "editor.skillLab" => self.open_skill(window, cx),
            "editor.roomLayout" => self.open_layout(window, cx),
            "editor.ai" => self.open_mcp(window, cx),
            "editor.assets" => self.toggle_assets(window, cx),
            "editor.scripts" => self.open_scripts(window, cx),
            "editor.simulation" => self.open_simulation(window, cx),
            "editor.material" | "editor.terrain" | "editor.lighting" => {
                self.open_scene_tool(id, window, cx)
            }
            "editor.plugins" => self.open_plugins(window, cx),
            "editor.runLog" => self.toggle_log(window, cx),
            "editor.profiler" => self.toggle_profiler(window, cx),
            "editor.cutscenes" => self.toggle_dock_panel(PanelId::Cutscenes, window, cx),
            "editor.living" => self.toggle_dock_panel(PanelId::Living, window, cx),
            "editor.machines" => self.toggle_dock_panel(PanelId::Machines, window, cx),
            "editor.planets" => self.toggle_dock_panel(PanelId::Planets, window, cx),
            "editor.systems" => self.toggle_dock_panel(PanelId::Systems, window, cx),
            "editor.captures" => self.toggle_dock_panel(PanelId::Captures, window, cx),
            "editor.creatures" => self.toggle_dock_panel(PanelId::Creatures, window, cx),
            "editor.problems" => self.toggle_problems(window, cx),
            "editor.versionControl" => self.open_problems(true, window, cx),
            "editor.showCode" => self.select_tab(Tab::Code, window, cx),
            "editor.showGame" => self.select_tab(Tab::Game, window, cx),
            "editor.showInterface" => self.select_tab(Tab::Interface, window, cx),
            "editor.showDevices" => self.select_tab(Tab::Devices, window, cx),
            "editor.split" => self.toggle_split(window, cx),
            "editor.pause" => self.request(
                "pause_project",
                json!({"paused":self.state["paused"] != true}),
                cx,
            ),
            "editor.blockRun" => self.toggle_block_run(cx),
            "run_tests" => self.run_tests(window, cx),
            "editor.shareEdit" => self.share_edit(window, cx),
            "editor.joinEdit" => self.open_dialog(crate::dialogs::Action::JoinEdit, window, cx),
            "run_project" => self.play(window, cx),
            "editor.run_in_vr" => self.request("run_project", json!({"headset": true}), cx),
            "close_runtime" => self.close_runtime(window, cx),
            "save_project" | "close_project" | "undo" | "redo" | "step_project"
            | "stop_project" | "stop_edit" => self.request(id, json!({}), cx),
            _ => {
                if let Some(query) = ACTIONS.iter().find(|a| a.id == id && a.group == INSPECT) {
                    self.show_output(window, cx);
                    self.request(id, json!({"_diagnostic":query.title}), cx);
                }
            }
        }
    }

    /// Shares the project, or shows the invite again once shared.
    pub(super) fn share_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.state["coedit"]["invite"].as_str() {
            Some(invite) => {
                let invite = crate::dialogs::Action::Invite(invite.to_owned());
                self.open_dialog(invite, window, cx);
            }
            None => {
                // The invite dialog opens when the shared state arrives.
                self.pending_invite = true;
                self.request("share_edit", json!({}), cx);
            }
        }
    }

    pub(super) fn open_commands(
        &mut self,
        editing: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.modal.is_some() || self.state["project"].is_null() {
            return;
        }
        let inset = 2. * frame::inset(window);
        let width = (f64::from(window.viewport_size().width) - inset - 36.).clamp(300., 550.);
        let height = (f64::from(window.viewport_size().height) - inset - 130.).clamp(180., 418.);
        let spec = Dialog {
            title: if editing {
                "Keyboard shortcuts"
            } else {
                "Command palette"
            }
            .into(),
            width,
            content_height: height,
            buttons: vec![],
            show_close: true,
        };
        let body = cx.new(|cx| Picker::new(self, editing, width - 44., window, cx));
        let view = cx.new(|cx| {
            let mut dialog =
                StitchDialog::new(self.kit.clone(), spec, body.clone().into(), window, cx);
            dialog.focus_on_open(body.read(cx).field.focus_handle(cx));
            dialog
        });
        cx.subscribe_in(
            &body,
            window,
            |this, _, event: &Choice, window, cx| match event {
                Choice::Run(id) => {
                    this.dismiss_dialog(window, cx);
                    this.run_action(id, window, cx);
                }
                Choice::Rebound(keys) => this.shortcuts = keys.clone(),
            },
        )
        .detach();
        self.show_dialog(view, Content::Commands, window, cx);
    }
}

impl Action {
    fn label(self, state: &Value) -> (Text, Text) {
        match self.id {
            "editor.pause" if state["paused"] == true => ("Resume", "play"),
            "editor.blockRun" if !state["block_run"].is_null() => {
                ("Hide running blocks", self.icon)
            }
            "editor.shareEdit" if state["coedit"]["invite"].is_string() => ("Show invite", "radio"),
            _ => (self.title, self.icon),
        }
    }

    fn search(self, keys: &[String]) -> String {
        let aliases = match self.id {
            "editor.addActor" => "new object character sprite",
            "editor.newImage" => "image vector paint picture sprite costume",
            "editor.newModel" => "build 3d mesh geometry shape",
            "editor.cutscenes" => "cinematic timeline camera film reel animation director",
            "editor.living" => {
                "simulation settlement economy ecology trade region background world"
            }
            "editor.creatures" => "animal plant evolution genes breed grow lineage organism life",
            "editor.systems" => {
                "star sun orbit moon gravity mass eclipse light climate space solar"
            }
            "editor.planets" => "world globe orbit space gravity terrain moon round sphere sky",
            "editor.machines" => "door lift gate lever switch puzzle elevator platform mechanism",
            "editor.captures" => {
                "photo scan depth lidar photogrammetry splat reconstruct real place"
            }
            "editor.actors" => "tree hierarchy objects sprites",
            "editor.inspector" => "properties components transform appearance",
            "editor.blocks" => "palette",
            "editor.blockRun" => "debug highlight waiting failed errors",
            "editor.assets" => "files images models textures sounds",
            "editor.creatureSurfaces" => "shape material pattern texture lock grain mark",
            "editor.creatureKit" => "family parts joints sockets regenerate marking motion",
            "editor.roomLayout" => "modular dungeon generate garden intent constraints preview",
            "editor.ai" => "mcp server",
            "editor.resetLayout" => "restore workspace windows panels",
            "editor.material" => "shader graph textures",
            "editor.simulation" => "gpu compute particles ink islands fireflies wgsl",
            _ => "",
        };
        format!("{} {} {} {aliases}", self.title, self.id, keys.join(" ")).to_lowercase()
    }
}

struct Entry {
    action: Action,
    keys: Vec<String>,
    reason: Option<Text>,
    search: String,
}
impl Entry {
    fn new(mut action: Action, keys: &shortcuts::Shortcuts, state: &Value, game: bool) -> Self {
        let reason = unavailable(action.id, state, game);
        (action.title, action.icon) = action.label(state);
        let keys = keys.keys(action.id).to_vec();
        let search = action.search(&keys);
        Self {
            action,
            keys,
            reason,
            search,
        }
    }
}

fn matches(entries: &[Entry], query: &str, editing: bool) -> Vec<usize> {
    let query = query.to_lowercase();
    let words: Vec<_> = query.split_whitespace().collect();
    let mut scored = vec![];
    for (i, entry) in entries.iter().enumerate() {
        if !editing
            && (entry.action.id == "editor.palette" || (words.is_empty() && entry.reason.is_some()))
        {
            continue;
        }
        let mut score = if editing || entry.reason.is_none() {
            10
        } else {
            0
        };
        let mut hit = true;
        for word in &words {
            score += if entry.search.starts_with(word) {
                3
            } else if entry.search.contains(word) {
                2
            } else if entry.action.group.to_ascii_lowercase().contains(word) {
                1
            } else {
                hit = false;
                break;
            };
        }
        if hit {
            scored.push((i, score));
        }
    }
    scored.sort_by_key(|(_, score)| std::cmp::Reverse(*score));
    scored.into_iter().map(|(i, _)| i).collect()
}

enum Choice {
    Run(Text),
    Rebound(shortcuts::Shortcuts),
}
struct Picker {
    kit: Rc<Kit>,
    field: Entity<StitchControl>,
    scroll: UniformListScrollHandle,
    entries: Vec<Entry>,
    results: Vec<usize>,
    selected: usize,
    editing: bool,
    capture: Option<usize>,
    capture_focus: FocusHandle,
    error: String,
}
impl EventEmitter<Choice> for Picker {}

impl Picker {
    fn new(
        editor: &Editor,
        editing: bool,
        width: f64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let kit = editor.kit.clone();
        let prompt = if editing {
            "Find an action or shortcut"
        } else {
            "Search actions and commands"
        };
        let field = cx.new(|cx| {
            let mut field = StitchControl::new(
                Control::Field(Field {
                    enabled: true,
                    placeholder_text: prompt.into(),
                    ..Default::default()
                }),
                kit.clone(),
                window,
                cx,
            );
            field.size = Some((width, 34.));
            field.set_accessible_name(Some(prompt.into()), cx);
            field
        });
        cx.subscribe_in(
            &field,
            window,
            |this, _, event: &ControlEvent, window, cx| match event {
                ControlEvent::Edited(query) => {
                    this.results = matches(&this.entries, query, this.editing);
                    this.selected = 0;
                    this.scroll.scroll_to_item(0, ScrollStrategy::Top);
                    cx.notify();
                }
                ControlEvent::Accepted => this.choose(window, cx),
                _ => {}
            },
        )
        .detach();
        let entries: Vec<_> = ACTIONS
            .iter()
            .filter(|a| a.id != "editor.publish" || (!editing && crate::publish::enabled()))
            .map(|action| {
                let mut entry = Entry::new(
                    *action,
                    &editor.shortcuts,
                    &editor.state,
                    editor.game.is_some(),
                );
                entry.reason = editor.action_reason(action.id);
                entry
            })
            .collect();
        let results = matches(&entries, "", editing);
        Self {
            kit,
            field,
            entries,
            results,
            editing,
            selected: 0,
            scroll: Default::default(),
            capture: None,
            capture_focus: cx.focus_handle(),
            error: String::new(),
        }
    }

    fn choose(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(&i) = self.results.get(self.selected) else {
            return;
        };
        let entry = &self.entries[i];
        if self.editing {
            self.capture = Some(i);
            self.error.clear();
            self.capture_focus.focus(window, cx);
            cx.notify();
        } else if entry.reason.is_none() {
            cx.emit(Choice::Run(entry.action.id));
        }
    }

    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.capture = None;
        self.error.clear();
        self.field.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    fn bind(&mut self, keys: Option<Vec<String>>, window: &mut Window, cx: &mut Context<Self>) {
        use blockloom_app::keymap;
        let Some(i) = self.capture else { return };
        let id = self.entries[i].action.id;
        let defaults = keymap::KEYMAP
            .iter()
            .find(|b| b.action == id)
            .map(|b| b.keys)
            .unwrap_or_default();
        let requested = keys
            .as_ref()
            .map(|s| s.iter().map(String::as_str).collect::<Vec<_>>())
            .unwrap_or_else(|| defaults.to_vec());
        let mut overrides = keymap::overrides();
        for (other, assigned) in keymap::effective(&overrides) {
            if other != id
                && let Some(key) = assigned
                    .iter()
                    .find(|key| requested.iter().any(|k| k.eq_ignore_ascii_case(key)))
            {
                let name = ACTIONS
                    .iter()
                    .find(|a| a.id == other)
                    .map_or(other.as_str(), |a| a.title);
                self.error = format!("{key} is assigned to {name}. Change that shortcut first.");
                cx.notify();
                return;
            }
        }
        if let Err(e) = keymap::set_keybinding(id, keys.clone()) {
            self.error = e;
            cx.notify();
            return;
        }
        if let Some(keys) = keys {
            overrides.insert(id.to_owned(), keys);
        } else {
            overrides.remove(id);
        }
        let map = shortcuts::bindings(&overrides);
        let entry = &mut self.entries[i];
        entry.keys = map.keys(id).to_vec();
        entry.search = entry.action.search(&entry.keys);
        self.results = matches(
            &self.entries,
            &self.field.read(cx).text().unwrap_or_default(),
            true,
        );
        self.selected = self.selected.min(self.results.len().saturating_sub(1));
        cx.emit(Choice::Rebound(map));
        self.back(window, cx);
    }

    fn key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = ev.keystroke.key.as_str();
        if self.capture.is_some() {
            cx.stop_propagation();
            if ev.is_held {
                return;
            }
            if key == "escape" {
                self.back(window, cx);
                return;
            }
            let m = ev.keystroke.modifiers;
            if !(m.control
                || m.platform
                || m.alt
                || key
                    .strip_prefix('f')
                    .is_some_and(|s| s.parse::<u8>().is_ok()))
            {
                self.error = "Include Ctrl, Alt or Command, or use a function key.".into();
                cx.notify();
                return;
            }
            self.bind(Some(vec![shortcuts::chord(&ev.keystroke)]), window, cx);
            return;
        }
        let last = self.results.len().saturating_sub(1);
        self.selected = match key {
            "up" => self.selected.saturating_sub(1),
            "down" => (self.selected + 1).min(last),
            _ => return,
        };
        self.scroll
            .scroll_to_item(self.selected, ScrollStrategy::Nearest);
        cx.notify();
        cx.stop_propagation();
    }

    fn row(&self, idx: usize, cx: &Context<Self>) -> Stateful<Div> {
        let entry = &self.entries[self.results[idx]];
        let action = entry.action;
        let kit = &self.kit;
        let hover = kit.c("hover");
        let live = entry.reason.is_none() || self.editing;
        div()
            .id(("action", idx))
            .w_full()
            .role(Role::Button)
            .aria_label(action.title)
            .flex()
            .items_center()
            .h(px(39.))
            .px_2()
            .gap_3()
            .rounded(px(5.))
            .when(idx == self.selected, |d| d.bg(kit.c("hover")))
            .when(!live, |d| d.text_color(kit.c("textDim")))
            .when(live, |d| {
                d.cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.selected = idx;
                        this.choose(window, cx);
                    }))
            })
            .child(frame::icon(kit, action.icon, 15., "textDim"))
            .child(div().flex_1().min_w_0().truncate().child(action.title))
            .child(div().text_size(px(12.)).text_color(kit.c("textDim")).child(
                if let Some(reason) = entry.reason
                    && !self.editing
                {
                    reason.to_owned()
                } else if entry.keys.is_empty() {
                    if self.editing {
                        "Unassigned".to_owned()
                    } else {
                        action.group.to_owned()
                    }
                } else {
                    entry.keys.join("  ")
                },
            ))
    }
}

impl Render for Picker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let kit = &self.kit;
        let body = div()
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .text_size(px(14.))
            .track_focus(&self.capture_focus)
            .capture_key_down(cx.listener(Self::key));
        if let Some(i) = self.capture {
            let entry = &self.entries[i];
            return body
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(entry.action.title),
                )
                .child(
                    div()
                        .text_color(kit.c("textDim"))
                        .child(if entry.keys.is_empty() {
                            "No shortcut assigned".to_owned()
                        } else {
                            entry.keys.join("  ")
                        }),
                )
                .child("Press a new shortcut to replace the current binding.")
                .when(!self.error.is_empty(), |b| {
                    b.child(div().text_color(kit.c("danger")).child(self.error.clone()))
                })
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .flex_wrap()
                        .child(
                            frame::button(kit, "Cancel", false)
                                .on_click(cx.listener(|this, _, window, cx| this.back(window, cx))),
                        )
                        .child(frame::button(kit, "Clear", false).on_click(
                            cx.listener(|this, _, window, cx| this.bind(Some(vec![]), window, cx)),
                        ))
                        .child(frame::button(kit, "Restore default", false).on_click(
                            cx.listener(|this, _, window, cx| this.bind(None, window, cx)),
                        )),
                );
        }
        let body = body.child(self.field.clone());
        if self.results.is_empty() {
            return body.child(
                div()
                    .p_2()
                    .text_color(kit.c("textDim"))
                    .child("No matching actions"),
            );
        }
        body.child(
            div().flex_1().min_h_0().overflow_hidden().child(
                blockstitch_gpui::list_scroll::vertical_list(
                    uniform_list(
                        "editor-commands",
                        self.results.len(),
                        cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                            range.map(|i| this.row(i, cx)).collect()
                        }),
                    ),
                    &self.scroll,
                    window,
                    cx,
                )
                .size_full(),
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{ACTIONS, Entry, enabled, matches};
    use crate::shortcuts;
    use serde_json::json;

    #[test]
    fn every_default_editor_binding_reaches_the_native_command_map() {
        let keys = shortcuts::bindings(&Default::default());
        for binding in blockloom_app::keymap::KEYMAP {
            assert_eq!(
                keys.keys(binding.action),
                binding.keys,
                "{}",
                binding.action
            );
        }
    }

    #[test]
    fn keyboard_rename_needs_a_current_stopped_actor() {
        let mut state =
            json!({"project":{"actors":[{"id":"a","name":"Scout"}]}, "selected_actor":"a"});
        assert_eq!(super::rename_target(&state), Some(("a", "Scout")));
        assert!(enabled("editor.renameActor", &state, false));
        state["running"] = json!(true);
        assert!(!enabled("editor.renameActor", &state, true));
        state["running"] = json!(false);
        state["selected_actor"] = json!("gone");
        assert!(!enabled("editor.renameActor", &state, false));
    }

    #[test]
    fn command_search_ranks_enabled_actions_and_accepts_keys_and_groups() {
        let keys = shortcuts::bindings(&Default::default());
        let entries: Vec<_> = ACTIONS
            .iter()
            .map(|a| Entry::new(*a, &keys, &json!({}), false))
            .collect();
        let ids = |text: &str, editing: bool| {
            matches(&entries, text, editing)
                .into_iter()
                .map(|i| entries[i].action.id)
                .collect::<Vec<_>>()
        };
        if std::env::var_os("BLOCKLOOM_PUBLISH").is_none() {
            assert_eq!(ids("Publish to Loom", false), ["editor.publish"]);
            assert!(enabled("editor.publish", &json!({"running": false}), false));
        }
        assert!(!enabled("editor.publish", &json!({"running": true}), false));
        assert_eq!(ids("git", false), ["editor.versionControl"]);
        assert_eq!(ids("draw sprite", false), ["editor.newImage"]);
        assert_eq!(ids("mesh", false), ["editor.newModel"]);
        assert_eq!(ids("build model", false), ["editor.newModel"]);
        assert_eq!(ids("mcp", false), ["editor.ai"]);
        assert_eq!(ids("generate dungeon", false), ["editor.roomLayout"]);
        assert_eq!(ids("rename actor", false), ["editor.renameActor"]);
        assert!(!enabled(
            "editor.roomLayout",
            &json!({"paused":true}),
            false
        ));
        assert_eq!(ids("properties", false), ["editor.inspector"]);
        assert_eq!(ids("restore workspace", false), ["editor.resetLayout"]);
        assert_eq!(ids("actor tree", false), ["editor.actors"]);
        assert_eq!(ids("shader graph", false), ["editor.material"]);
        assert_eq!(ids("gpu graph", false), ["editor.simulation"]);
        assert_eq!(ids("SETT project", false), ["editor.projectSettings"]);
        assert_eq!(ids("ctrl+alt+p", false), ["editor.profiler"]);
        assert_eq!(ids("ctrl+alt+,", false), ["editor.appSettings"]);
        assert_eq!(ids("ctrl+shift+a", false), ["editor.assets"]);
        assert_eq!(ids("ctrl+shift+x", false), ["editor.plugins"]);
        assert_eq!(ids("diagnostics physics", false), ["physics_check"]);
        assert!(ids("xmlnothing", false).is_empty());
        assert!(!ids("", false).contains(&"undo"));
        assert!(ids("", true).contains(&"undo"));
        assert!(ids("", true).contains(&"editor.palette"));
        assert!(ids("", false).iter().all(|id| *id != "editor.palette"));
    }

    #[test]
    fn diagnostics_are_queries_with_no_required_arguments() {
        let commands: serde_json::Value =
            serde_json::from_str(&blockloom_app::shell::specs_json()).unwrap();
        for action in ACTIONS.iter().filter(|a| a.group == super::INSPECT) {
            let command = commands["commands"]
                .as_array()
                .unwrap()
                .iter()
                .find(|c| c["cmd"] == action.id)
                .unwrap();
            assert!(
                command["args"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|arg| arg["required"] != true),
                "{}",
                action.id
            );
        }
    }

    #[test]
    fn checkpoint_scene_keeps_actor_authoring_in_an_empty_room() {
        let mut state = json!({"project":{"checkpoint":{"scenario":"Scene"},"actors":[]}});
        for id in ["editor.addActor", "editor.actors", "editor.inspector"] {
            assert!(enabled(id, &state, false), "{id}");
        }
        for id in [
            "editor.assets",
            "editor.scripts",
            "editor.new2DScene",
            "editor.shareEdit",
        ] {
            assert!(!enabled(id, &state, false), "{id}");
        }
        state["running"] = json!(true);
        assert!(!enabled("editor.addActor", &state, false));
    }

    #[test]
    fn checkpoint_rooms_only_offer_native_play_and_build() {
        let mut state = json!({"project":{"checkpoint":{"scenario":"Bridge"}}});
        for id in ["run_project", "editor.build", "editor.projectSettings"] {
            assert!(enabled(id, &state, false), "{id}");
        }
        for id in [
            "editor.addActor",
            "editor.plugins",
            "editor.shareEdit",
            "editor.skillLab",
            "editor.simulation",
            "editor.showInterface",
        ] {
            assert!(!enabled(id, &state, false), "{id}");
        }
        state["running"] = json!(true);
        for id in [
            "editor.build",
            "run_project",
            "editor.pause",
            "step_project",
            "editor.run_in_vr",
            "editor.publish",
            "editor.multiplayer",
            "run_tests",
            "editor.showInterface",
            "editor.showDevices",
        ] {
            assert!(!enabled(id, &state, false), "{id}");
        }
        assert!(enabled("stop_project", &state, false));
    }

    #[test]
    fn command_gates_follow_runtime_and_pause_state() {
        let live = json!({"running":true});
        let paused = json!({"running":true,"paused":true});
        for id in [
            "editor.newImage",
            "editor.newModel",
            "editor.new2DScene",
            "editor.new3DScene",
            "editor.simulation",
        ] {
            assert!(enabled(id, &json!({}), false));
            assert!(!enabled(id, &live, true));
            assert!(!enabled(id, &paused, true));
        }
        assert!(!enabled("run_project", &live, true));
        let mut scene = json!({"project":{"world":{"mode":"TwoD"}}});
        assert!(!enabled("editor.run_in_vr", &scene, false));
        scene["project"]["world"]["mode"] = json!("ThreeD");
        assert!(enabled("editor.run_in_vr", &scene, false));
        scene["running"] = json!(true);
        assert!(!enabled("editor.run_in_vr", &scene, true));
        assert_eq!(
            super::unavailable("editor.material", &live, true),
            Some("Stop playback first")
        );
        assert_eq!(
            super::unavailable("editor.material", &json!({}), false),
            Some("Select an actor")
        );
        assert!(enabled(
            "editor.blocks",
            &json!({"selected_actor": "hero"}),
            false
        ));
        assert!(enabled("editor.pause", &live, true));
        assert!(!enabled("step_project", &live, true));
        assert!(enabled("step_project", &paused, true));
        assert!(!enabled("close_runtime", &json!({}), false));
        let action = *ACTIONS.iter().find(|a| a.id == "editor.pause").unwrap();
        let keys = shortcuts::bindings(&Default::default());
        assert_eq!(
            Entry::new(action, &keys, &paused, true).action.title,
            "Resume"
        );
    }
}
