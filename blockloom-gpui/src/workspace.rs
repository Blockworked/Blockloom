//! Shared editor chrome. Switching tabs keeps the same document and game session.
mod brush;
mod docking;
mod layout;
pub(crate) use docking::{DockItem, PLUGIN_WIDTH, Pane, Slot, handle};
mod diagnostics;
mod plugin_tools;
mod scenes;
mod tiles;

use crate::{Editor, frame, sidebar};
use blockstitch_gpui::list_scroll::ListScroll;
use blockstitch_gpui::{
    controls::{Kit, StitchControl},
    resize::SidebarWidth,
};
use blockstitch_view::controls::{Control, Field};
use gpui::{prelude::*, *};
use serde_json::{Value, json};
use std::rc::Rc;

pub const HEADER: f64 = frame::HEADER as f64;
pub const TABS: f64 = 36.;
pub const TRAY: f64 = 32.;
const DIVIDER: f64 = 6.;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Tab {
    #[default]
    Code,
    Game,
    Interface,
    Devices,
}

const VIEWS: [(Tab, &str, &str); 4] = [
    (Tab::Code, "Code", "blocks"),
    (Tab::Game, "Game", "gamepad-2"),
    (Tab::Interface, "Interface", "layout-grid"),
    (Tab::Devices, "Devices", "smartphone"),
];

#[derive(Default)]
pub struct Workspace {
    pub tab: Tab,
    split: bool,
    split_width: SidebarWidth,
    actors: Option<bool>,
    inspector: Option<bool>,
    palette: Option<bool>,
    dock: docking::Dock,
    layout: layout::Session,
    pub(crate) plugin_slot: Slot,
    scene: Scene,
    scene_popup: Option<scenes::Popup>,
}

impl Workspace {
    pub(crate) fn sync_slot(&mut self, slot: Slot) {
        self.dock.plugin_slot = slot;
    }

    pub fn popup_open(&self) -> bool {
        self.dock.menu.is_some()
            || self.scene_popup.is_some()
            || self.scene.diagnostics.menu.is_some()
    }
    pub fn editor_shown(&self) -> bool {
        matches!(self.tab, Tab::Code | Tab::Game)
    }
    pub fn game_shown(&self) -> bool {
        self.tab == Tab::Game || (self.tab == Tab::Code && self.split)
    }
    pub fn code_shown(&self) -> bool {
        self.tab == Tab::Code || (self.tab == Tab::Game && self.split)
    }
}

pub struct Panels {
    pub actors: f64,
    actor_limits: (f64, f64),
    pub palette: f64,
    palette_limits: (f64, f64),
    pub canvas: f64,
    inspector: bool,
    center: f64,
    code: f64,
    code_limits: (f64, f64),
    game: f64,
    width: f64,
}

impl Panels {
    pub fn new(width: f64, ws: &Workspace, actors: &SidebarWidth, palette: &SidebarWidth) -> Self {
        let full = width;
        let width = if ws.dock.plugin_slot == Slot::Tray {
            full
        } else {
            full - PLUGIN_WIDTH
        };
        let both = ws.game_shown() && ws.code_shown();
        let right = sidebar::Inspector::WIDTH;
        let min_center = if both { 470. } else { 370. };
        let inspector = !ws.dock.out(Pane::Inspector)
            && ws.editor_shown()
            && ws
                .inspector
                .unwrap_or(width >= if both { 1320. } else { 980. })
            && width >= min_center + right;
        let available = width - if inspector { right } else { 0. };
        let actor_limits = (208., (available - min_center).clamp(208., 480.));
        let actors = if !ws.dock.out(Pane::Actors)
            && ws.editor_shown()
            && ws.actors.unwrap_or(!both || width >= 920.)
            && available >= min_center + 208.
        {
            // The right sidebar grows as the splitter moves left.
            if ws.dock.flipped {
                -ws.dock.right_width.width(
                    ws.layout.widths.right.unwrap_or(-f64::from(sidebar::WIDTH)),
                    -actor_limits.1,
                    -actor_limits.0,
                )
            } else {
                actors.width(
                    ws.layout.widths.left.unwrap_or(f64::from(sidebar::WIDTH)),
                    actor_limits.0,
                    actor_limits.1,
                )
            }
        } else {
            0.
        };
        let center = available - actors;
        let code_limits = (220., (center - DIVIDER - 220.).max(220.));
        let code = if both {
            ws.split_width.width(
                ws.layout
                    .widths
                    .split
                    .unwrap_or_else(|| (center * 0.56).round()),
                code_limits.0,
                code_limits.1,
            )
        } else if ws.code_shown() {
            center
        } else {
            0.
        };
        let game = if both {
            center - code - DIVIDER
        } else if ws.game_shown() {
            center
        } else {
            0.
        };
        let palette_limits = (190., (code - 180.).clamp(190., 600.));
        let palette = if code >= 370. && ws.palette.unwrap_or(!both || code >= 490.) {
            palette.width(
                ws.layout
                    .widths
                    .palette
                    .unwrap_or_else(|| (code * 0.42).round().min(304.)),
                palette_limits.0,
                palette_limits.1,
            )
        } else {
            0.
        };
        Self {
            actors,
            actor_limits,
            palette,
            palette_limits,
            canvas: (code - palette).max(1.),
            inspector,
            code,
            code_limits,
            game,
            center,
            width: full,
        }
    }
}

struct Tip(Rc<Kit>, &'static str);
impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .bg(self.0.c("panelRaised"))
            .border_1()
            .border_color(self.0.c("border"))
            .rounded(px(6.))
            .px_2()
            .py_1()
            .text_color(self.0.c("text"))
            .text_size(px(12.))
            .child(self.1)
    }
}

pub(super) fn tool(
    kit: &Rc<Kit>,
    label: &'static str,
    glyph: &str,
    selected: bool,
    text: bool,
) -> Stateful<Div> {
    let hover = kit.c("hover");
    let theme = kit.clone();
    div()
        .id(label)
        .role(Role::Button)
        .aria_label(label)
        .flex_none()
        .h(px(29.))
        .flex()
        .items_center()
        .justify_center()
        .gap_1()
        .rounded(px(5.))
        .cursor_pointer()
        .text_size(px(12.))
        .when(selected, |s| {
            s.bg(kit.c("hover"))
                .text_color(kit.c("text"))
                .font_weight(FontWeight::SEMIBOLD)
        })
        .hover(move |s| s.bg(hover))
        .child(frame::icon(kit, glyph, 16., "text"))
        .when(text, |s| s.px_2().child(label))
        .when(!text, |s| {
            s.w(px(30.))
                .tooltip(move |_, cx| cx.new(|_| Tip(theme.clone(), label)).into())
        })
}

pub(crate) fn tab(kit: &Kit, id: impl Into<ElementId>, active: bool) -> Stateful<Div> {
    let hover = kit.c("hover");
    let focus = kit.c("textDim");
    div()
        .id(id)
        .role(Role::Button)
        .tab_index(0)
        .h_full()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(6.))
        .px_3()
        .text_size(px(12.))
        .cursor_pointer()
        .text_color(kit.c(if active { "text" } else { "textDim" }))
        .border_t_2()
        .border_color(if active {
            kit.c("text")
        } else {
            transparent_black().into()
        })
        .when(active, |s| {
            s.bg(kit.c("panelRaised")).font_weight(FontWeight::SEMIBOLD)
        })
        .when(!active, |s| s.hover(move |s| s.bg(hover)))
        .focus_visible(move |s| s.border_color(focus))
}

fn divider(kit: &Kit) -> Div {
    div()
        .w(px(1.))
        .h(px(18.))
        .mx_1()
        .flex_none()
        .bg(kit.c("border"))
}

fn scene_field(
    kit: &Rc<Kit>,
    name: &str,
    text: String,
    width: f64,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> Entity<StitchControl> {
    cx.new(|cx| {
        let mut control = StitchControl::new(
            Control::Field(Field {
                text,
                enabled: true,
                font_size: Some(12.),
                ..Default::default()
            }),
            kit.clone(),
            window,
            cx,
        );
        control.size = Some((width, 27.));
        control.set_accessible_name(Some(name.into()), cx);
        control
    })
}

#[derive(Default)]
struct Scene {
    camera: bool,
    tool: Tool,
    brush: blockloom_core::terrain::sculpt::Brush,
    tiles: tiles::Tiles,
    plugins: plugin_tools::PluginTools,
    diagnostics: diagnostics::Diagnostics,
    fields: Vec<Entity<StitchControl>>,
    fields_dark: bool,
    snap: bool,
    hide_grid: bool,
    local: bool,
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Tool {
    #[default]
    Move,
    Rotate,
    Scale,
    Brush,
    Tiles,
    Plugin,
}

impl Scene {
    fn settings(&self, three_d: bool) -> Value {
        use blockloom_protocol::{SceneTool, SceneView};
        let mut view = SceneView {
            enabled: !self.camera,
            tool: match self.tool {
                Tool::Rotate => SceneTool::Rotate,
                Tool::Scale => SceneTool::Scale,
                Tool::Brush if three_d => SceneTool::Brush,
                Tool::Tiles => SceneTool::Tiles,
                Tool::Plugin if three_d => SceneTool::Plugin,
                _ => SceneTool::Move,
            },
            local: three_d && self.local,
            snap: self.snap,
            show_grid: !self.hide_grid,
            brush: self.brush,
            tile_brush: self.tiles.brush.clone(),
            tiles: self.tiles.overlays,
            ..Default::default()
        };
        if three_d {
            view.plugin_overlays = self.plugins.overlays();
            if self.tool == Tool::Plugin {
                view.plugin_tool = self.plugins.view().map(Box::new);
                if view.plugin_tool.is_none() {
                    view.tool = SceneTool::Move;
                }
            }
        }
        self.diagnostics.apply(&mut view, three_d);
        json!({"view":view})
    }
}

impl Editor {
    pub(super) fn editing_scene_field(&self, window: &Window, cx: &App) -> bool {
        let scene = &self.workspace.scene;
        scene
            .fields
            .iter()
            .chain(&scene.tiles.fields)
            .chain(&scene.diagnostics.fields)
            .any(|f| f.focus_handle(cx).is_focused(window))
    }

    pub(super) fn scene_key(
        &mut self,
        event: &KeyDownEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let m = event.keystroke.modifiers;
        if event.is_held
            || m.control
            || m.alt
            || m.platform
            || self.workspace.scene.camera
            || !self
                .game
                .as_ref()
                .is_some_and(|g| g.read(cx).editing(window))
        {
            return;
        }
        let scene = &mut self.workspace.scene;
        match event.keystroke.key.as_str() {
            "b" if self.state["project"]["world"]["mode"] == "ThreeD" => scene.tool = Tool::Brush,
            "t" => scene.tool = Tool::Tiles,
            "w" => scene.tool = Tool::Move,
            "e" => scene.tool = Tool::Rotate,
            "r" => scene.tool = Tool::Scale,
            "g" => scene.hide_grid = !scene.hide_grid,
            "f" => return self.request("frame_selected", json!({}), cx),
            _ => return,
        }
        self.apply_scene(cx);
        cx.notify();
    }

    pub(super) fn apply_scene(&mut self, cx: &mut Context<Self>) {
        self.request(
            "set_scene_view",
            self.workspace
                .scene
                .settings(self.state["project"]["world"]["mode"] == "ThreeD"),
            cx,
        );
    }

    pub(super) fn show_tab(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        self.workspace.tab = tab;
        if self.workspace.game_shown() {
            self.open_game(window, cx);
        }
        if tab == Tab::Game
            && let Some(game) = &self.game
        {
            game.read(cx).focus.clone().focus(window, cx);
        } else {
            self.focus.focus(window, cx);
        }
        cx.notify();
    }

    pub(super) fn toggle_split(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.workspace.split = !self.workspace.split;
        let tab = if self.workspace.editor_shown() {
            self.workspace.tab
        } else {
            Tab::Code
        };
        self.show_tab(tab, window, cx);
    }

    pub(super) fn close_runtime(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.workspace.split = false;
        if self.workspace.tab == Tab::Game {
            self.workspace.tab = Tab::Code;
        }
        self.close_game(window, cx);
        self.request("close_runtime", json!({}), cx);
        cx.notify();
    }

    /// Share for editing and Join, or who is editing together and Stop.
    fn coedit_tools(&self, row: Div, cx: &Context<Self>) -> Div {
        let kit = &self.kit;
        let coedit = &self.state["coedit"];
        let button = |label: &'static str, glyph: &str, id: &'static str| {
            tool(kit, label, glyph, false, true)
                .on_click(cx.listener(move |this, _, window, cx| this.run_action(id, window, cx)))
        };
        match coedit["role"].as_str() {
            None => row
                .child(button("Share for editing", "radio", "editor.shareEdit"))
                .child(button("Join", "link", "editor.joinEdit")),
            Some("host") => {
                let label = match coedit["peers"].as_u64().unwrap_or(0) {
                    0 => "Shared: invite",
                    1 => "1 editing with you",
                    _ => "Editing together",
                };
                row.child(tool(kit, label, "radio", true, true).on_click(cx.listener(
                    |this, _, window, cx| this.run_action("editor.shareEdit", window, cx),
                )))
                .child(button("Stop sharing", "unplug", "stop_edit"))
            }
            Some(_) => {
                let label = if coedit["joined"] == true {
                    "Editing together"
                } else {
                    "Joining"
                };
                row.child(tool(kit, label, "link", true, true))
                    .child(button("Leave", "unplug", "stop_edit"))
            }
        }
        .child(divider(kit))
    }

    fn header(&self, window: &Window, cx: &Context<Self>) -> Div {
        let kit = &self.kit;
        let name = self.state["project"]["name"]
            .as_str()
            .unwrap_or("Blockloom")
            .to_owned();
        let mut row = div()
            .h(px(frame::HEADER))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(3.))
            .pl_4()
            .pr_2()
            .bg(kit.c("panel"))
            .border_b_1()
            .border_color(kit.c("borderSoft"))
            .child(frame::logo(window))
            .child(divider(kit))
            .child(
                tool(kit, "All projects", "folder-open", false, false).on_click(
                    cx.listener(|this, _, _, cx| this.request("close_project", json!({}), cx)),
                ),
            )
            .child(
                frame::drag_area(window, self.moving.clone()).child(
                    div()
                        .truncate()
                        .text_size(px(14.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(name),
                ),
            );
        row = row
            .child(
                tool(kit, "Command palette", "search", false, false).on_click(
                    cx.listener(|this, _, window, cx| this.open_commands(false, window, cx)),
                ),
            )
            .child(
                tool(kit, "Project settings", "settings", false, false).on_click(
                    cx.listener(|this, _, window, cx| this.open_project_settings(window, cx)),
                ),
            )
            .child(divider(kit));
        for (name, label, glyph, enabled) in [
            ("undo", "Undo", "undo-2", self.state["can_undo"] == true),
            ("redo", "Redo", "redo-2", self.state["can_redo"] == true),
            ("save_project", "Save", "save", true),
        ] {
            row = row.child(
                tool(kit, label, glyph, false, false)
                    .when(!enabled, |b| b.opacity(0.38).cursor(CursorStyle::Arrow))
                    .when(enabled, |b| {
                        b.on_click(
                            cx.listener(move |this, _, _, cx| this.request(name, json!({}), cx)),
                        )
                    }),
            );
        }
        row = row
            .child(
                tool(kit, "Build a game", "package", false, false)
                    .on_click(cx.listener(|this, _, window, cx| this.open_build(window, cx))),
            )
            .when(crate::publish::enabled(), |row| {
                row.child(
                    tool(
                        kit,
                        "Publish to Loom",
                        "upload",
                        false,
                        window.viewport_size().width >= px(1240.),
                    )
                    .when(self.state["running"] == true, |b| {
                        b.opacity(0.38).cursor(CursorStyle::Arrow)
                    })
                    .when(self.state["running"] != true, |b| {
                        b.on_click(cx.listener(|this, _, window, cx| this.open_publish(window, cx)))
                    }),
                )
            })
            .child(divider(kit));
        if window.viewport_size().width >= px(1120.) {
            row = self.coedit_tools(row, cx);
        }
        if self.game.is_some() {
            row = row.child(tool(kit, "Close game", "monitor-x", false, false).on_click(
                cx.listener(|this, _, window, cx| {
                    this.close_runtime(window, cx);
                }),
            ));
        }
        let running = self.state["running"] == true;
        if running {
            let paused = self.state["paused"] == true;
            if paused {
                row = row.child(tool(kit, "Step", "step-forward", false, false).on_click(
                    cx.listener(|this, _, _, cx| this.request("step_project", json!({}), cx)),
                ));
            }
            row = row.child(
                tool(
                    kit,
                    if paused { "Resume" } else { "Pause" },
                    if paused { "play" } else { "pause" },
                    false,
                    false,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.request("pause_project", json!({"paused":!paused}), cx)
                })),
            );
        }
        let label = if running { "Stop" } else { "Play" };
        let hover = if running {
            kit.c("dangerBorder")
        } else {
            kit.c("text").opacity(0.88)
        };
        let play = div()
            .id(label)
            .role(Role::Button)
            .aria_label(label)
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(6.))
            .w(px(78.))
            .h(px(32.))
            .rounded(px(7.))
            .cursor_pointer()
            .text_size(px(13.))
            .font_weight(FontWeight::SEMIBOLD)
            .bg(kit.c(if running { "dangerBackground" } else { "text" }))
            .text_color(if running {
                kit.c("danger")
            } else {
                kit.c("panel")
            })
            .hover(move |s| s.bg(hover))
            .child(frame::icon(
                kit,
                if running { "square" } else { "play" },
                15.,
                if running { "danger" } else { "panel" },
            ))
            .child(label)
            .on_click(cx.listener(move |this, _, window, cx| {
                if running {
                    this.request("stop_project", json!({}), cx);
                } else {
                    this.play(window, cx);
                }
            }));
        frame::finish_header(row.child(play), kit, window)
    }

    fn tabs(&self, layout: &Panels, cx: &Context<Self>) -> Div {
        let kit = &self.kit;
        let mut row = div()
            .flex_none()
            .h(px(TABS as f32))
            .flex()
            .items_center()
            .px_1()
            .gap_px()
            .bg(kit.c("panel"))
            .border_b_1()
            .border_color(kit.c("borderSoft"));
        for (tab, label, glyph) in VIEWS {
            let active = self.workspace.tab == tab
                || (self.workspace.split
                    && self.workspace.editor_shown()
                    && matches!(tab, Tab::Game | Tab::Code));
            row = row.child(
                self::tab(kit, label, active)
                    .aria_label(label)
                    .px(px(if layout.width < 780. { 7. } else { 12. }))
                    .child(frame::icon(
                        kit,
                        glyph,
                        16.,
                        if active { "text" } else { "textDim" },
                    ))
                    .child(label)
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.show_tab(tab, window, cx)),
                    ),
            );
        }
        if self.workspace.editor_shown() {
            row = row.child(divider(kit)).child(
                tool(
                    kit,
                    "Split Code and Game",
                    "columns-2",
                    self.workspace.split,
                    false,
                )
                .on_click(cx.listener(|this, _, window, cx| this.toggle_split(window, cx))),
            );
        }
        if self.workspace.code_shown() && layout.code >= 370. {
            let shown = layout.palette > 0.;
            row = row.child(
                tool(kit, "Blocks", "panels-top-left", shown, false).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.workspace.palette = Some(!shown);
                        cx.notify();
                    },
                )),
            );
        }
        if layout.width >= 750. {
            row = row.child(
                tool(kit, "AI", "plug-zap", false, layout.width >= 970.)
                    .on_click(cx.listener(|this, _, window, cx| this.open_mcp(window, cx))),
            );
        }
        row = self.scene_selector(row, layout.width, cx);
        row.child(divider(kit))
            .child(
                tool(kit, "Plugins", "puzzle", false, true)
                    .on_click(cx.listener(|this, _, window, cx| this.open_plugins(window, cx))),
            )
            .child(
                tool(
                    kit,
                    "Window",
                    "chevron-down",
                    self.workspace.dock.menu.is_some(),
                    true,
                )
                .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                    this.window_menu(event.position(), window, cx);
                })),
            )
    }

    pub(super) fn tray_tabs(&self, cx: &Context<Self>) -> Div {
        let kit = &self.kit;
        let mut row = div()
            .flex_none()
            .flex()
            .items_center()
            .h(px(TRAY as f32))
            .bg(kit.c("panel"))
            .border_t_1()
            .border_color(kit.c("borderSoft"));
        for (id, title, glyph, active) in [
            ("editor.assets", "Assets", "folder", self.assets.is_some()),
            ("editor.runLog", "Run log", "scroll", self.run_log.is_some()),
            (
                "editor.problems",
                "Problems",
                "triangle-alert",
                self.problems.as_ref().is_some_and(|p| !p.read(cx).git),
            ),
            (
                "editor.profiler",
                "Profiler",
                "gauge",
                self.profiler.is_some(),
            ),
            (
                "editor.versionControl",
                "Git",
                "git-branch",
                self.problems.as_ref().is_some_and(|p| p.read(cx).git),
            ),
        ] {
            let tone = if active { "text" } else { "textDim" };
            row = row.child(
                tab(kit, id, active)
                    .aria_label(title)
                    .child(frame::icon(kit, glyph, 14., tone))
                    .child(title)
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.run_action(id, window, cx)),
                    ),
            );
        }
        if self.has_plugin_panels() {
            row = row.child(div().flex_1()).child(
                tool(
                    kit,
                    "Plugin panels",
                    "puzzle",
                    self.plugin_dock.is_some(),
                    true,
                )
                .on_click(cx.listener(|this, _, window, cx| this.toggle_plugin_dock(window, cx))),
            );
        }
        self.drop_zone(row, Slot::Tray, cx)
    }

    fn view_options(&self, text: bool, cx: &Context<Self>) -> Stateful<Div> {
        tool(
            &self.kit,
            "View options",
            "aperture",
            self.workspace.scene.diagnostics.active(),
            text,
        )
        .on_click(cx.listener(|this, _, _, cx| {
            let d = &mut this.workspace.scene.diagnostics;
            d.open = !d.open;
            cx.notify();
        }))
    }

    fn scene_bar(&self, width: f64, cx: &Context<Self>) -> Div {
        let kit = &self.kit;
        let scene = &self.workspace.scene;
        let three = self.state["project"]["world"]["mode"] == "ThreeD";
        let plugins = three && self.has_scene_plugins();
        let available = width - if plugins { 32. } else { 0. } - if three { 32. } else { 0. };
        let text = available >= if three { 810. } else { 640. };
        let mut bar = div()
            .h(px(36.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(2.))
            .px_1()
            .bg(kit.c("panel"))
            .border_b_1()
            .border_color(kit.c("borderSoft"));
        let button = |label, glyph: &str, active, edit: fn(&mut Scene)| {
            tool(kit, label, glyph, active, text).on_click(cx.listener(move |this, _, _, cx| {
                edit(&mut this.workspace.scene);
                this.apply_scene(cx);
                cx.notify();
            }))
        };
        bar = bar.child(button("Scene", "box", !scene.camera, |s| {
            s.camera = !s.camera
        }));
        let options = self.view_options(available >= 460., cx);
        if scene.camera {
            return bar.child(options).child(
                div()
                    .text_size(px(12.))
                    .text_color(kit.c("textDim"))
                    .child("Game camera"),
            );
        }
        for (kind, label, glyph) in [
            (Tool::Move, "Move", "move"),
            (Tool::Rotate, "Rotate", "rotate-cw"),
            (Tool::Scale, "Scale", "scale"),
        ] {
            bar = bar.child(tool(kit, label, glyph, scene.tool == kind, text).on_click(
                cx.listener(move |this, _, _, cx| {
                    this.workspace.scene.tool = kind;
                    this.apply_scene(cx);
                    cx.notify();
                }),
            ));
        }
        if three {
            bar = bar.child(button("Brush", "pencil", scene.tool == Tool::Brush, |s| {
                s.tool = Tool::Brush
            }));
        }
        if !three || available >= 200. || scene.tool == Tool::Tiles {
            bar = bar.child(button("Tiles", "palette", scene.tool == Tool::Tiles, |s| {
                s.tool = Tool::Tiles
            }));
        }
        if plugins && (available >= 200. || scene.tool != Tool::Tiles) {
            bar = bar.child(
                tool(
                    kit,
                    "Plugin tools",
                    "plug-zap",
                    scene.tool == Tool::Plugin,
                    false,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.workspace.scene.tool = Tool::Plugin;
                    this.apply_scene(cx);
                    cx.notify();
                })),
            );
        }
        if three && available >= 350. {
            bar = bar.child(button("Local", "move-3d", scene.local, |s| {
                s.local = !s.local
            }));
        }
        bar.child(div().flex_1())
            .when(available >= 298., |bar| {
                bar.child(button("Snap", "layout-grid", scene.snap, |s| {
                    s.snap = !s.snap
                }))
            })
            .when(available >= 230., |bar| {
                bar.child(button("Grid", "hash", !scene.hide_grid, |s| {
                    s.hide_grid = !s.hide_grid
                }))
            })
            .child(options)
            .when(available >= 266., |bar| {
                bar.child(
                    tool(kit, "Frame selected", "crosshair", false, false).on_click(
                        cx.listener(|this, _, _, cx| this.request("frame_selected", json!({}), cx)),
                    ),
                )
            })
    }

    fn code_pane(&self, layout: &Panels, cx: &Context<Self>) -> Div {
        let kit = &self.kit;
        let pane = div()
            .w(px(layout.code as f32))
            .h_full()
            .flex_none()
            .overflow_hidden()
            .bg(kit.c("canvas"))
            .relative();
        let Some((_, editor)) = &self.editor else {
            return pane
                .flex()
                .items_center()
                .justify_center()
                .text_color(kit.c("textDim"))
                .child("Select an actor to edit its blocks");
        };
        if layout.palette == 0. {
            return pane.child(editor.read(cx).canvas.clone());
        }
        pane.child(editor.clone()).child(
            div()
                .absolute()
                .left_0()
                .top_0()
                .bottom_0()
                .w(px(layout.palette as f32))
                .child(
                    self.palette_width
                        .handle(
                            layout.palette,
                            layout.palette_limits,
                            kit.c("accent"),
                            |editor| &mut editor.palette_width,
                            cx,
                        )
                        .capture_any_mouse_down(layout::reset_width(cx, |w| &mut w.palette)),
                ),
        )
    }

    fn game_pane(&self, layout: &Panels, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let pane = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden();
        let Some(game) = &self.game else {
            return pane
                .items_center()
                .justify_center()
                .child("Game runtime unavailable");
        };
        let idle = self.state["running"] != true;
        let scene = &self.workspace.scene;
        let plugins =
            idle && scene.tool == Tool::Plugin && !scene.camera && self.has_scene_plugins();
        let controls = div()
            .id("scene-tool-settings")
            .w_full()
            .flex_none()
            .max_h(relative(0.55))
            .list_scroll_y(window, cx)
            .when(scene.diagnostics.open, |bar| {
                bar.child(self.diagnostics_bar(cx))
            })
            .when(plugins, |bar| bar.child(self.plugin_tools_bar(window, cx)))
            .when(idle && self.brush_active(), |bar| {
                bar.child(self.brush_bar(cx))
            })
            .when(idle && self.tiles_active(), |bar| {
                bar.child(self.tiles_bar(layout.game, cx))
            });
        let mut pane = pane
            .child(self.game_toolbar(game.read(cx), layout.game, cx))
            .when(idle, |pane| pane.child(self.scene_bar(layout.game, cx)))
            .child(controls);
        if let Some(hint) = game.read(cx).hint {
            pane = pane.child(
                div()
                    .text_size(px(12.))
                    .text_color(self.kit.c("textDim"))
                    .px_2()
                    .child(hint),
            );
        }
        pane.child(div().flex_1().min_h_0().child(game.clone()))
    }

    pub(super) fn project(
        &mut self,
        layout: &Panels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        self.sync_scene_popup(window, cx);
        let scene = &mut self.workspace.scene;
        if scene.fields_dark != self.kit.dark {
            scene.fields_dark = self.kit.dark;
            scene.fields.clear();
            scene.tiles.fields.clear();
            scene.diagnostics.fields.clear();
        }
        self.sync_brush(window, cx);
        self.sync_tiles(window, cx);
        self.sync_plugin_tools(window, cx);
        self.sync_diagnostics(window, cx);
        if !self.workspace.game_shown() || self.game.is_none() || self.modal.is_some() {
            self.workspace.scene.diagnostics.menu = None;
        }
        let visible = self.workspace.game_shown()
            && self.modal.is_none()
            && self.workspace.scene_popup.is_none()
            && self.workspace.dock.menu.is_none()
            && !(self.workspace.scene.diagnostics.menu.is_some()
                && self
                    .game
                    .as_ref()
                    .is_some_and(|game| game.read(cx).direct()));
        if let Some(game) = &self.game
            && game.read(cx).parked == visible
        {
            game.update(cx, |game, cx| game.park(!visible, cx));
        }
        let body = match self.workspace.tab {
            Tab::Interface => self.interface_view(window, cx),
            Tab::Devices => self.devices_view(window, cx),
            _ => {
                let mut panes = div().size_full().flex();
                if self.workspace.code_shown() {
                    panes = panes.child(self.code_pane(layout, cx));
                    if self.workspace.game_shown() {
                        panes = panes.child(
                            div()
                                .w(px(DIVIDER as f32))
                                .h_full()
                                .relative()
                                .flex_none()
                                .bg(self.kit.c("borderSoft"))
                                .child(
                                    self.workspace
                                        .split_width
                                        .handle(
                                            layout.code,
                                            layout.code_limits,
                                            self.kit.c("accent"),
                                            |editor| &mut editor.workspace.split_width,
                                            cx,
                                        )
                                        .capture_any_mouse_down(layout::reset_width(cx, |w| {
                                            &mut w.split
                                        })),
                                ),
                        );
                    }
                }
                if self.workspace.game_shown() {
                    panes = panes.child(self.game_pane(layout, window, cx));
                }
                panes.into_any_element()
            }
        };
        let mut row = div().flex().flex_1().min_h_0().w_full();
        let flipped = self.workspace.dock.flipped;
        let mut center = Some(
            div()
                .w(px(layout.center as f32))
                .flex_none()
                .h_full()
                .overflow_hidden()
                .child(body),
        );
        for side in [Slot::Left, Slot::Right] {
            if side == Slot::Right {
                row = row.children(center.take());
            }
            let mut zone = div().flex().h_full().flex_none();
            if self.workspace.dock.plugin_slot == side
                && let Some(plugin) = &self.plugin_dock
            {
                zone = zone.child(
                    div()
                        .h_full()
                        .w(px(PLUGIN_WIDTH as f32))
                        .overflow_hidden()
                        .child(plugin.clone()),
                );
            }
            if let Some(panel) = &self.actors {
                if (side == Slot::Left) != flipped {
                    if layout.actors > 0. {
                        zone = zone.child(
                            div()
                                .relative()
                                .h_full()
                                .w(px(layout.actors as f32))
                                .flex_none()
                                .child(panel.clone().cached(StyleRefinement::default().size_full()))
                                .child(if flipped {
                                    div()
                                        .absolute()
                                        .left_0()
                                        .top_0()
                                        .bottom_0()
                                        .w(px(6.))
                                        .child(
                                            self.workspace
                                                .dock
                                                .right_width
                                                .handle(
                                                    -layout.actors,
                                                    (
                                                        -layout.actor_limits.1,
                                                        -layout.actor_limits.0,
                                                    ),
                                                    self.kit.c("textDim"),
                                                    |editor| &mut editor.workspace.dock.right_width,
                                                    cx,
                                                )
                                                .capture_any_mouse_down(layout::reset_width(
                                                    cx,
                                                    |w| &mut w.right,
                                                )),
                                        )
                                } else {
                                    self.actor_width
                                        .handle(
                                            layout.actors,
                                            layout.actor_limits,
                                            self.kit.c("textDim"),
                                            |editor| &mut editor.actor_width,
                                            cx,
                                        )
                                        .capture_any_mouse_down(layout::reset_width(cx, |w| {
                                            &mut w.left
                                        }))
                                }),
                        );
                    }
                } else if layout.inspector {
                    zone = zone.child(panel.read(cx).inspector.clone());
                }
            }
            row = row.child(self.drop_zone(zone, side, cx));
        }
        let mut page = div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .child(self.header(window, cx))
            .child(self.tabs(layout, cx))
            .children(self.error_row(window, cx))
            .child(row)
            .children(self.workspace.dock.menu.clone());
        if let Some(popup) = &self.workspace.scene_popup {
            page = page.child(popup.view());
        }
        if let Some(menu) = &self.workspace.scene.diagnostics.menu {
            page = page.child(menu.clone());
        }
        // Keep servicing the runtime's frame socket while another tab has focus.
        if !self.workspace.game_shown()
            && let Some(game) = &self.game
        {
            page = page.child(
                div()
                    .absolute()
                    .size(px(0.))
                    .overflow_hidden()
                    .child(game.clone()),
            );
        }
        page
    }
}

#[cfg(test)]
mod tests {
    use super::{DIVIDER, Panels, Scene, Tab, Tool, Workspace};
    #[test]
    fn split_keeps_both_panes_usable_and_never_consumes_the_other_tabs() {
        let mut ws = Workspace {
            split: true,
            ..Default::default()
        };
        for tab in [Tab::Code, Tab::Game, Tab::Interface, Tab::Devices] {
            ws.tab = tab;
            for width in [620., 765., 900., 1120., 1440., 2000.] {
                let p = Panels::new(width, &ws, &Default::default(), &Default::default());
                if matches!(tab, Tab::Interface | Tab::Devices) {
                    assert_eq!(p.center, width);
                    assert!(!ws.game_shown() && !ws.code_shown());
                } else {
                    assert!(p.canvas >= 180. && p.game >= 220.);
                    assert_eq!(p.code + DIVIDER + p.game, p.center);
                    assert_eq!(p.canvas + p.palette, p.code);
                }
            }
        }
    }
    #[test]
    fn side_dock_folds_before_it_crowds_the_canvas() {
        use super::{PLUGIN_WIDTH, Slot};
        let mut ws = Workspace {
            split: true,
            ..Default::default()
        };
        for w in [620., 855., 860., 1120., 1440., 1800.] {
            let slot = Slot::Left.fits(w);
            ws.sync_slot(slot);
            let p = Panels::new(w, &ws, &Default::default(), &Default::default());
            assert!(p.canvas >= 180. && p.game >= 220.);
            let side = if slot == Slot::Tray { 0. } else { PLUGIN_WIDTH };
            assert_eq!(
                p.center + p.actors + if p.inspector { 240. } else { 0. } + side,
                w
            );
        }
    }

    #[test]
    fn brush_settings_round_trip_to_the_runtime_and_fall_back_in_2d() {
        use blockloom_core::terrain::sculpt::{Brush, BrushOp, BrushTarget};
        let scene = Scene {
            tool: Tool::Brush,
            brush: Brush {
                op: BrushOp::Paint,
                target: BrushTarget::Grass { layer: 2 },
                radius: 21.,
                strength: 0.3,
                ..Default::default()
            },
            ..Default::default()
        };
        let settings = scene.settings(true);
        let view = &settings["view"];
        assert_eq!(view["tool"], "brush");
        assert_eq!(
            serde_json::from_value::<Brush>(view["brush"].clone()).unwrap(),
            scene.brush
        );
        assert_eq!(scene.settings(false)["view"]["tool"], "move");
        #[cfg(target_os = "linux")]
        {
            let parsed: blockloom_protocol::SceneView =
                serde_json::from_value(view.clone()).unwrap();
            assert_eq!(parsed.tool, blockloom_protocol::SceneTool::Brush);
            assert_eq!(parsed.brush, scene.brush);
        }
    }

    #[test]
    fn scene_tools_send_protocol_settings_in_scene_units() {
        let scene = Scene {
            tool: Tool::Rotate,
            local: true,
            snap: true,
            ..Default::default()
        };
        for three_d in [false, true] {
            let data = scene.settings(three_d);
            assert_eq!(data["view"]["grid"], if three_d { 0.5 } else { 10. });
            assert_eq!(data["view"]["local"], three_d);
            #[cfg(target_os = "linux")]
            {
                let view: blockloom_protocol::SceneView =
                    serde_json::from_value(data["view"].clone()).unwrap();
                assert_eq!(view.tool, blockloom_protocol::SceneTool::Rotate);
                assert!(view.enabled && view.snap && view.show_grid);
            }
        }
    }
}
