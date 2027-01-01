//! Dock chrome, splitters, drag-and-drop docking and pushed-state tool windows.
use super::dock_tree::{
    DockEdge, DockState, DropZone, PanelId, ResolvedDock, ResolvedNode, SPLIT_DIVIDER, SplitAxis,
};
use super::{layout, tab, tool, tool_with_id};
use crate::{Editor, frame};
use blockstitch_gpui::{
    FONT_FAMILY,
    controls::Kit,
    popups::{MenuEvent, StitchMenu},
};
use blockstitch_view::popups::MenuItem;
use gpui::{prelude::*, *};
use std::{collections::HashMap, rc::Rc};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DockDrag {
    pub(crate) panel: PanelId,
    pub(crate) title: String,
}

struct DragTip(Rc<Kit>, String);
impl Render for DragTip {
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
            .child(self.1.clone())
    }
}

pub(crate) fn handle(
    title: Stateful<Div>,
    panel: PanelId,
    label: impl Into<String>,
    kit: &Rc<Kit>,
) -> Stateful<Div> {
    let kit = kit.clone();
    let label = label.into();
    title.on_drag(
        DockDrag {
            panel,
            title: label.clone(),
        },
        move |drag, _, _, cx| cx.new(|_| DragTip(kit.clone(), drag.title.clone())),
    )
}

#[derive(Clone)]
enum DragResize {
    Region {
        edge: DockEdge,
        start_pos: f64,
        start_size: f64,
        limits: (f64, f64),
    },
    Split {
        edge: DockEdge,
        path: Vec<bool>,
        axis: SplitAxis,
        start_pos: f64,
        start_first: f64,
        total_size: f64,
    },
}

pub(super) struct Placement {
    request: Rc<()>,
    handle: Option<WindowHandle<Detached>>,
    view: Option<Entity<Detached>>,
    pub(super) bounds: Bounds<Pixels>,
}

#[derive(Default)]
pub(super) struct Dock {
    pub(super) state: DockState,
    pub(super) last_resolved: ResolvedDock,
    pub(super) menu: Option<Entity<StitchMenu>>,
    pub(super) menu_x: f64,
    pub(super) windows: HashMap<PanelId, Placement>,
    resize: Option<DragResize>,
    closing_all: bool,
}

/// Pushed state for a detached OS window. Detached::render never reads Editor,
/// preventing GPUI from binding Editor's subscribe_in callbacks to this window.
pub(super) struct Detached {
    panel: PanelId,
    title: String,
    kit: Rc<Kit>,
    focus: FocusHandle,
    view: Option<AnyView>,
    block_message: Option<&'static str>,
    main_window: WindowHandle<Editor>,
    dock_requested: bool,
}

impl Render for Detached {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let kit = &self.kit;
        let main = self.main_window;
        let panel = self.panel.clone();
        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(kit.c("panel"))
            .text_color(kit.c("text"))
            .font_family(FONT_FAMILY)
            .track_focus(&self.focus)
            .when(self.block_message.is_some(), |d| {
                d.capture_key_down(|_, _, cx| cx.stop_propagation())
            })
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                let event = event.clone();
                let panel = panel.clone();
                let editing = main
                    .read_with(cx, |editor, cx| editor.panel_is_editing(&panel, window, cx))
                    .unwrap_or(false);
                if editing {
                    return;
                }
                let handled = main
                    .update(cx, |editor, main_window, cx| {
                        editor.handle_detached_shortcut(&event, main_window, cx)
                    })
                    .unwrap_or(false);
                if handled {
                    cx.stop_propagation();
                }
            })
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_between()
                    .px_2()
                    .h(px(34.))
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .border_b_1()
                    .border_color(kit.c("borderSoft"))
                    .child(div().min_w_0().truncate().child(self.title.clone()))
                    .child(
                        tool(kit, "Dock", "panel-left", false, true).on_click(cx.listener(
                            |this, _, window, _| {
                                this.dock_requested = true;
                                window.remove_window();
                            },
                        )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_hidden()
                    .children(self.view.clone()),
            )
            .when_some(self.block_message, |d, message| {
                d.child(
                    div()
                        .id("detached-project-busy")
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .occlude()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(kit.c("panel").opacity(0.8))
                        .child(message),
                )
            })
    }
}

#[derive(Clone)]
enum LeafMenuAction {
    Move(DockEdge),
    Split(DockEdge, SplitAxis),
    Detach,
    Close,
}

impl Editor {
    fn detached_block_message(&self) -> Option<&'static str> {
        if self.checkout_pending.is_some() {
            Some("Checking and loading the project…")
        } else if self
            .modal
            .as_ref()
            .and_then(crate::dialogs::Modal::layout)
            .is_some()
        {
            Some("Finish the room layout in the main window.")
        } else if self
            .modal
            .as_ref()
            .and_then(crate::dialogs::Modal::creature_kit)
            .is_some()
        {
            Some("Finish the creature in the main window.")
        } else {
            None
        }
    }

    pub(crate) fn panel_available(&self, panel: &PanelId) -> bool {
        if !self.state["project"]["checkpoint"].is_null() {
            return matches!(panel, PanelId::RunLog | PanelId::Problems | PanelId::Git)
                || (crate::sidebar::checkpoint_scene(&self.state)
                    && matches!(panel, PanelId::Actors | PanelId::Inspector));
        }
        match panel {
            PanelId::Plugin { key } => key.title(&self.state).is_some(),
            _ => !self.state["project"].is_null(),
        }
    }

    pub(crate) fn ensure_panel_entity(
        &mut self,
        panel: &PanelId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match panel {
            PanelId::Actors | PanelId::Inspector => {}
            PanelId::Assets => {
                self.ensure_assets(window, cx);
            }
            PanelId::RunLog => {
                let log = self.ensure_log(window, cx);
                log.update(cx, |log, cx| log.sync(&self.state, cx));
            }
            PanelId::Profiler => {
                let profiler = self.ensure_profiler(window, cx);
                profiler.update(cx, |p, cx| p.sync(&self.state, cx));
            }
            PanelId::Cutscenes => {
                self.ensure_cutscenes(cx);
            }
            PanelId::Living => {
                self.ensure_living(cx);
            }
            PanelId::Machines => {
                self.ensure_machines(cx);
            }
            PanelId::Planets => {
                self.ensure_planets(cx);
            }
            PanelId::Systems => {
                self.ensure_systems(cx);
            }
            PanelId::Captures => {
                self.ensure_captures(cx);
            }
            PanelId::Creatures => {
                self.ensure_creatures(cx);
            }
            PanelId::Problems => {
                let existed = self.problems.is_some();
                self.ensure_problems(window, cx);
                if existed {
                    self.refresh_problems(cx);
                }
            }
            PanelId::Git => {
                let existed = self.git.is_some();
                self.ensure_git(window, cx);
                if existed {
                    self.refresh_git(cx);
                }
            }
            PanelId::Plugin { key } => {
                if key.title(&self.state).is_some() {
                    self.panel_host(key, window, cx);
                }
            }
        }
    }

    pub(crate) fn panel_view(&self, panel: &PanelId) -> Option<AnyView> {
        match panel {
            PanelId::Actors => self.actors.clone().map(Into::into),
            PanelId::Inspector => self.inspector.clone().map(Into::into),
            PanelId::Assets => self.assets.clone().map(Into::into),
            PanelId::RunLog => self.run_log.clone().map(Into::into),
            PanelId::Problems => self.problems.clone().map(Into::into),
            PanelId::Profiler => self.profiler.clone().map(Into::into),
            PanelId::Git => self.git.clone().map(Into::into),
            PanelId::Cutscenes => self.cutscenes.clone().map(Into::into),
            PanelId::Living => self.living.clone().map(Into::into),
            PanelId::Machines => self.machines.clone().map(Into::into),
            PanelId::Planets => self.planets.clone().map(Into::into),
            PanelId::Systems => self.systems.clone().map(Into::into),
            PanelId::Captures => self.captures.clone().map(Into::into),
            PanelId::Creatures => self.creatures.clone().map(Into::into),
            PanelId::Plugin { key } => self.plugin_views.get(key).cloned().map(Into::into),
        }
    }

    pub(crate) fn set_panel_leaf_width(&self, panel: &PanelId, width: f64, cx: &mut Context<Self>) {
        match panel {
            PanelId::Actors => {
                if let Some(view) = &self.actors {
                    view.update(cx, |a, cx| a.set_width(width, cx));
                }
            }
            PanelId::Inspector => {
                if let Some(view) = &self.inspector {
                    view.update(cx, |i, cx| i.set_width(width, cx));
                }
            }
            PanelId::Assets => {
                if let Some(view) = &self.assets {
                    view.update(cx, |a, cx| a.set_width(width, cx));
                }
            }
            PanelId::RunLog => {
                if let Some(view) = &self.run_log {
                    view.update(cx, |l, cx| l.set_width(width, cx));
                }
            }
            PanelId::Problems => {
                if let Some(view) = &self.problems {
                    view.update(cx, |p, cx| p.set_width(width, cx));
                }
            }
            PanelId::Git => {
                if let Some(view) = &self.git {
                    view.update(cx, |g, cx| g.set_width(width, cx));
                }
            }
            PanelId::Cutscenes => {
                if let Some(view) = &self.cutscenes {
                    view.update(cx, |c, cx| c.set_width(width, cx));
                }
            }
            PanelId::Living => {
                if let Some(view) = &self.living {
                    view.update(cx, |l, cx| l.set_width(width, cx));
                }
            }
            PanelId::Systems => {
                if let Some(view) = &self.systems {
                    view.update(cx, |s, cx| s.set_width(width, cx));
                }
            }
            PanelId::Planets => {
                if let Some(view) = &self.planets {
                    view.update(cx, |p, cx| p.set_width(width, cx));
                }
            }
            PanelId::Machines => {
                if let Some(view) = &self.machines {
                    view.update(cx, |m, cx| m.set_width(width, cx));
                }
            }
            PanelId::Captures => {
                if let Some(view) = &self.captures {
                    view.update(cx, |c, cx| c.set_width(width, cx));
                }
            }
            PanelId::Creatures => {
                if let Some(view) = &self.creatures {
                    view.update(cx, |c, cx| c.set_width(width, cx));
                }
            }
            PanelId::Profiler => {}
            PanelId::Plugin { key } => {
                if let Some(view) = self.plugin_views.get(key) {
                    view.update(cx, |p, cx| p.set_leaf_width(width, cx));
                }
            }
        }
    }

    pub(crate) fn panel_is_editing(&self, panel: &PanelId, window: &Window, cx: &App) -> bool {
        match panel {
            PanelId::Actors => self
                .actors
                .as_ref()
                .is_some_and(|a| a.read(cx).editing(window, cx)),
            PanelId::Inspector => self
                .inspector
                .as_ref()
                .is_some_and(|i| i.read(cx).editing(window, cx)),
            PanelId::Assets => self
                .assets
                .as_ref()
                .is_some_and(|a| a.read(cx).editing(window, cx)),
            PanelId::RunLog => self
                .run_log
                .as_ref()
                .is_some_and(|l| l.read(cx).editing(window, cx)),
            PanelId::Problems => self
                .problems
                .as_ref()
                .is_some_and(|p| p.read(cx).editing(window, cx)),
            PanelId::Profiler => self
                .profiler
                .as_ref()
                .is_some_and(|p| p.read(cx).editing(window, cx)),
            PanelId::Git => self
                .git
                .as_ref()
                .is_some_and(|g| g.read(cx).editing(window, cx)),
            PanelId::Cutscenes => self
                .cutscenes
                .as_ref()
                .is_some_and(|c| c.read(cx).editing(window, cx)),
            PanelId::Living => self
                .living
                .as_ref()
                .is_some_and(|l| l.read(cx).editing(window, cx)),
            PanelId::Systems => self
                .systems
                .as_ref()
                .is_some_and(|s| s.read(cx).editing(window, cx)),
            PanelId::Planets => self
                .planets
                .as_ref()
                .is_some_and(|p| p.read(cx).editing(window, cx)),
            PanelId::Machines => self
                .machines
                .as_ref()
                .is_some_and(|m| m.read(cx).editing(window, cx)),
            PanelId::Captures => self
                .captures
                .as_ref()
                .is_some_and(|c| c.read(cx).editing(window, cx)),
            PanelId::Creatures => self
                .creatures
                .as_ref()
                .is_some_and(|c| c.read(cx).editing(window, cx)),
            PanelId::Plugin { key } => self
                .plugin_views
                .get(key)
                .is_some_and(|p| p.read(cx).editing(window, cx)),
        }
    }

    pub(crate) fn any_panel_editing(&self, window: &Window, cx: &App) -> bool {
        self.workspace
            .dock
            .last_resolved
            .mounted_panels()
            .iter()
            .any(|(panel, _, _)| self.panel_is_editing(panel, window, cx))
    }

    pub(crate) fn panel_visible_anywhere(&self, panel: &PanelId) -> bool {
        self.workspace.dock.windows.contains_key(panel)
            || self.workspace.dock.last_resolved.is_mounted(panel)
    }

    pub(crate) fn sync_resolved_dock(
        &mut self,
        resolved: &ResolvedDock,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let prev = std::mem::replace(&mut self.workspace.dock.last_resolved, resolved.clone());
        for (panel, _, _) in prev.mounted_panels() {
            if !resolved.is_mounted(&panel) && !self.workspace.dock.windows.contains_key(&panel) {
                self.on_panel_hidden(&panel, window, cx);
            }
        }
        for (panel, width, _) in resolved.mounted_panels() {
            if !prev.is_mounted(&panel) || self.panel_view(&panel).is_none() {
                self.ensure_panel_entity(&panel, window, cx);
            }
            self.set_panel_leaf_width(&panel, width, cx);
        }
    }

    fn on_panel_hidden(&mut self, panel: &PanelId, window: &mut Window, cx: &mut Context<Self>) {
        if *panel == PanelId::Assets
            && let Some(assets) = &self.assets
        {
            assets.update(cx, |a, _| a.stop_audio());
        }
        if self.panel_is_editing(panel, window, cx) {
            self.focus.focus(window, cx);
        }
    }

    pub(crate) fn toggle_dock_panel(
        &mut self,
        panel: PanelId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.workspace.dock.windows.contains_key(&panel) {
            self.redock_dock_panel(&panel, window, cx);
            return;
        }
        if self.workspace.dock.state.is_floating(&panel) {
            if self.panel_available(&panel) {
                let saved = self.workspace.dock.state.floating_bounds(&panel);
                self.ensure_panel_entity(&panel, window, cx);
                self.open_detached_window(panel, saved, true, cx);
            }
            return;
        }
        if self.panel_visible_anywhere(&panel) {
            self.hide_panel(&panel, window, cx);
        } else {
            self.reveal_dock_panel(panel, window, cx);
        }
    }

    pub(crate) fn reveal_dock_panel(
        &mut self,
        panel: PanelId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(entry) = self.workspace.dock.windows.get(&panel)
            && let Some(handle) = entry.handle
        {
            let _ = handle.update(cx, |_, win, _| win.activate_window());
            return;
        }
        if self.workspace.dock.state.is_floating(&panel) {
            if self.panel_available(&panel) {
                let saved = self.workspace.dock.state.floating_bounds(&panel);
                self.ensure_panel_entity(&panel, window, cx);
                self.open_detached_window(panel, saved, true, cx);
            }
            return;
        }
        if panel.is_editor_only() && !self.workspace.editor_shown() {
            self.show_tab(super::Tab::Code, window, cx);
        }
        self.workspace.dock.state.reveal_panel(panel.clone());
        if self.workspace.split
            && self.workspace.editor_shown()
            && let super::PanelLocation::Docked { edge, .. } =
                self.workspace.dock.state.location(&panel)
            && edge != DockEdge::Bottom
            && f64::from(window.viewport_size().width) - 2. * frame::inset(window)
                < 470. + edge.limits().1
        {
            self.workspace.split = false;
        }
        self.ensure_panel_entity(&panel, window, cx);
        cx.notify();
    }

    pub(crate) fn hide_panel(
        &mut self,
        panel: &PanelId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.workspace.dock.windows.contains_key(panel) {
            self.close_detached_window(panel, cx);
        }
        self.workspace.dock.state.hide_panel(panel);
        self.on_panel_hidden(panel, window, cx);
        cx.notify();
    }

    pub(crate) fn dock_panel_at(
        &mut self,
        panel: PanelId,
        edge: DockEdge,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.workspace.dock.windows.contains_key(&panel) {
            self.close_detached_window(&panel, cx);
        }
        self.workspace.dock.state.dock_panel(panel.clone(), edge);
        self.ensure_panel_entity(&panel, window, cx);
        cx.notify();
    }

    pub(crate) fn drop_panel_on_target(
        &mut self,
        panel: PanelId,
        edge: DockEdge,
        anchor: &PanelId,
        zone: DropZone,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.workspace.dock.windows.contains_key(&panel) {
            self.close_detached_window(&panel, cx);
        }
        self.workspace
            .dock
            .state
            .drop_on_panel(panel.clone(), edge, anchor, zone);
        self.ensure_panel_entity(&panel, window, cx);
        cx.notify();
    }

    pub(crate) fn detach_dock_panel(
        &mut self,
        panel: PanelId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.panel_available(&panel) {
            return;
        }
        if let Some(entry) = self.workspace.dock.windows.get(&panel)
            && let Some(handle) = entry.handle
        {
            let _ = handle.update(cx, |_, win, _| win.activate_window());
            return;
        }
        self.ensure_panel_entity(&panel, window, cx);
        let saved = self.workspace.dock.state.floating_bounds(&panel);
        let (width, min_width) = panel.window_defaults();
        let bounds = layout::window_bounds(saved, width, min_width, cx);
        let rect = [
            f32::from(bounds.origin.x),
            f32::from(bounds.origin.y),
            f32::from(bounds.size.width),
            f32::from(bounds.size.height),
        ];
        self.workspace.dock.state.detach_panel(panel.clone(), rect);
        self.open_detached_window(panel, Some(rect), true, cx);
        cx.notify();
    }

    pub(crate) fn redock_dock_panel(
        &mut self,
        panel: &PanelId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_detached_window(panel, cx);
        self.workspace.dock.state.redock_panel(panel);
        self.ensure_panel_entity(panel, window, cx);
        cx.notify();
    }

    pub(crate) fn close_detached_window(&mut self, panel: &PanelId, cx: &mut Context<Self>) {
        if let Some(entry) = self.workspace.dock.windows.remove(panel) {
            // Drop the mounted view immediately so the entity cannot mount twice even for one frame.
            if let Some(detached) = entry.view {
                detached.update(cx, |d, cx| {
                    d.view = None;
                    cx.notify();
                });
            }
            // Defer remove_window so closing a detached window from its own key handler succeeds.
            if let Some(handle) = entry.handle {
                cx.defer(move |cx| {
                    let _ = handle.update(cx, |_, window, _| window.remove_window());
                });
            }
            cx.notify();
        }
    }

    pub(crate) fn open_detached_window(
        &mut self,
        panel: PanelId,
        saved: Option<[f32; 4]>,
        focus: bool,
        cx: &mut Context<Self>,
    ) {
        if self.workspace.dock.windows.contains_key(&panel) {
            return;
        }
        let Some(view) = self.panel_view(&panel) else {
            return;
        };
        let Some(title) = panel.title(&self.state).map(String::from) else {
            return;
        };
        let (width, min_width) = panel.window_defaults();
        let bounds = layout::window_bounds(saved, width, min_width, cx);
        let rect = [
            f32::from(bounds.origin.x),
            f32::from(bounds.origin.y),
            f32::from(bounds.size.width),
            f32::from(bounds.size.height),
        ];
        self.workspace.dock.state.set_floating_bounds(&panel, rect);
        self.set_panel_leaf_width(&panel, f64::from(bounds.size.width), cx);

        let options = WindowOptions {
            app_id: Some("com.blockworked.Blockloom".into()),
            titlebar: Some(TitlebarOptions {
                title: Some(format!("{title} - Blockloom").into()),
                ..Default::default()
            }),
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(min_width), px(260.))),
            focus,
            ..Default::default()
        };
        let request = Rc::new(());
        self.workspace.dock.windows.insert(
            panel.clone(),
            Placement {
                request: request.clone(),
                handle: None,
                view: None,
                bounds,
            },
        );
        cx.notify();

        let main = self.main_window;
        let target = panel.clone();
        let ticket = request.clone();
        let kit = self.kit.clone();
        let block_message = self.detached_block_message();
        let window_title = title.clone();
        let task = cx.open_window(options, move |window, cx| {
            let handle = window.window_handle().downcast::<Detached>().unwrap();
            let detached = cx.new(|cx| {
                cx.observe_window_bounds(window, |this: &mut Detached, window, cx| {
                    let bounds = window.window_bounds().get_bounds();
                    let panel = this.panel.clone();
                    let main = this.main_window;
                    let width = f64::from(window.viewport_size().width);
                    let _ = main.update(cx, |editor, _, cx| {
                        if let Some(entry) = editor.workspace.dock.windows.get_mut(&panel)
                            && entry.handle == window.window_handle().downcast::<Detached>()
                        {
                            entry.bounds = bounds;
                            let rect = [
                                f32::from(bounds.origin.x),
                                f32::from(bounds.origin.y),
                                f32::from(bounds.size.width),
                                f32::from(bounds.size.height),
                            ];
                            editor
                                .workspace
                                .dock
                                .state
                                .set_floating_bounds(&panel, rect);
                            editor.set_panel_leaf_width(&panel, width, cx);
                            editor.save_layout(cx);
                            cx.notify();
                        }
                    });
                })
                .detach();
                Detached {
                    panel: target.clone(),
                    title: window_title.clone(),
                    kit: kit.clone(),
                    focus: cx.focus_handle(),
                    view: Some(view.clone()),
                    block_message,
                    main_window: main,
                    dock_requested: false,
                }
            });

            let mounted = main
                .update(cx, |editor, _, cx| {
                    let Some(entry) = editor.workspace.dock.windows.get_mut(&target) else {
                        return false;
                    };
                    if !Rc::ptr_eq(&entry.request, &ticket) {
                        return false;
                    }
                    entry.handle = Some(handle);
                    entry.view = Some(detached.clone());
                    let target_for_release = target.clone();
                    cx.observe_release(&detached, move |editor, view, cx| {
                        if editor
                            .workspace
                            .dock
                            .windows
                            .get(&target_for_release)
                            .and_then(|e| e.handle)
                            != Some(handle)
                        {
                            return;
                        }
                        editor.workspace.dock.windows.remove(&target_for_release);
                        if editor.workspace.dock.closing_all {
                            return;
                        }
                        if view.dock_requested {
                            editor
                                .workspace
                                .dock
                                .state
                                .redock_panel(&target_for_release);
                        } else {
                            editor.workspace.dock.state.hide_panel(&target_for_release);
                            if target_for_release == PanelId::Assets
                                && let Some(assets) = &editor.assets
                            {
                                assets.update(cx, |a, _| a.stop_audio());
                            }
                        }
                        editor.save_layout(cx);
                        cx.notify();
                    })
                    .detach();
                    cx.notify();
                    true
                })
                .unwrap_or(false);

            if !mounted {
                window.remove_window();
            }
            detached
        });

        cx.spawn(async move |owner, cx| {
            if let Err(err) = task.await {
                let _ = owner.update(cx, |editor, cx| {
                    if editor
                        .workspace
                        .dock
                        .windows
                        .get(&panel)
                        .is_some_and(|e| Rc::ptr_eq(&e.request, &request))
                    {
                        editor.close_detached_window(&panel, cx);
                        editor.workspace.dock.state.redock_panel(&panel);
                        editor.error = Some(format!("Could not open {title}: {err}"));
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    pub(crate) fn sync_detached_windows(&mut self, cx: &mut Context<Self>) {
        let keys: Vec<PanelId> = self.workspace.dock.windows.keys().cloned().collect();
        let blocked = self.detached_block_message();
        for panel in keys {
            let view = self.panel_view(&panel);
            let title = panel.title(&self.state).map(str::to_owned);
            let (Some(view), Some(title)) = (view, title) else {
                self.close_detached_window(&panel, cx);
                continue;
            };
            let kit = self.kit.clone();
            let entry_info = self
                .workspace
                .dock
                .windows
                .get(&panel)
                .map(|p| (p.handle, p.view.clone(), p.bounds));
            if let Some((handle, Some(detached), bounds)) = entry_info {
                let (needs_update, view_replaced, newly_blocked) = {
                    let d = detached.read(cx);
                    let view_replaced = d.view.as_ref() != Some(&view);
                    let newly_blocked = blocked.is_some() && d.block_message.is_none();
                    let needs_update = d.title != title
                        || d.kit.dark != kit.dark
                        || d.block_message != blocked
                        || view_replaced;
                    (needs_update, view_replaced, newly_blocked)
                };
                if view_replaced {
                    self.set_panel_leaf_width(&panel, f64::from(bounds.size.width), cx);
                }
                if needs_update {
                    detached.update(cx, |d, cx| {
                        d.title = title;
                        d.kit = kit;
                        d.block_message = blocked;
                        d.view = Some(view);
                        cx.notify();
                    });
                }
                if newly_blocked && let Some(handle) = handle {
                    let inspector = (panel == PanelId::Inspector
                        && self.checkout_pending.is_none())
                    .then(|| self.inspector.clone())
                    .flatten();
                    cx.defer(move |cx| {
                        let _ = handle.update(cx, |d, win, cx| {
                            if let Some(inspector) = inspector {
                                inspector.update(cx, |panel, cx| panel.finish_transform(win, cx));
                            }
                            d.focus.focus(win, cx);
                        });
                    });
                }
            }
        }
    }

    pub(crate) fn close_all_detached_windows(&mut self, cx: &mut Context<Self>) {
        self.flush_layout();
        self.workspace.dock.closing_all = true;
        let keys: Vec<PanelId> = self.workspace.dock.windows.keys().cloned().collect();
        for panel in keys {
            self.close_detached_window(&panel, cx);
        }
        self.workspace.dock.closing_all = false;
    }

    pub(crate) fn close_all_detached_windows_app(&mut self, cx: &mut App) {
        self.flush_layout();
        self.workspace.dock.closing_all = true;
        let entries: Vec<Placement> = self
            .workspace
            .dock
            .windows
            .drain()
            .map(|(_, v)| v)
            .collect();
        for entry in entries {
            if let Some(handle) = entry.handle {
                let _ = handle.update(cx, |_, window, _| window.remove_window());
            }
        }
        self.workspace.dock.closing_all = false;
    }

    pub(crate) fn reset_dock(&mut self, cx: &mut Context<Self>) {
        self.close_all_detached_windows(cx);
        self.workspace.dock = Default::default();
        self.workspace.palette = None;
        self.workspace.split = false;
        self.workspace.split_width = Default::default();
        self.palette_width = Default::default();
        cx.notify();
    }

    pub(super) fn region_splitter(
        &self,
        edge: DockEdge,
        size: f64,
        limits: (f64, f64),
        cx: &Context<Self>,
    ) -> Div {
        let accent = self.kit.c("accent");
        let active = matches!(
            self.workspace.dock.resize,
            Some(DragResize::Region { edge: e, .. }) if e == edge
        );
        let horizontal = matches!(edge, DockEdge::Left | DockEdge::Right);
        let owner = cx.entity();
        div()
            .flex_none()
            .when(horizontal, |d| {
                d.w(px(SPLIT_DIVIDER as f32))
                    .h_full()
                    .cursor(CursorStyle::ResizeLeftRight)
            })
            .when(!horizontal, |d| {
                d.h(px(SPLIT_DIVIDER as f32))
                    .w_full()
                    .cursor(CursorStyle::ResizeUpDown)
            })
            .bg(if active {
                accent.opacity(0.5)
            } else {
                self.kit.c("borderSoft")
            })
            .hover(move |s| s.bg(accent.opacity(0.45)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    if event.click_count == 2 {
                        this.workspace.dock.state.set_region_size(edge, None);
                        this.workspace.dock.resize = None;
                    } else {
                        let start_pos = if horizontal {
                            f64::from(event.position.x)
                        } else {
                            f64::from(event.position.y)
                        };
                        this.workspace.dock.resize = Some(DragResize::Region {
                            edge,
                            start_pos,
                            start_size: size,
                            limits,
                        });
                    }
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .when(active, |d| d.child(Self::resize_capture_canvas(owner)))
    }

    fn split_splitter(
        &self,
        edge: DockEdge,
        path: Vec<bool>,
        axis: SplitAxis,
        first_size: f64,
        total_size: f64,
        cx: &Context<Self>,
    ) -> Div {
        let accent = self.kit.c("accent");
        let active = matches!(
            &self.workspace.dock.resize,
            Some(DragResize::Split { edge: e, path: p, .. }) if *e == edge && *p == path
        );
        let row = axis == SplitAxis::Row;
        let owner = cx.entity();
        div()
            .flex_none()
            .when(row, |d| {
                d.w(px(SPLIT_DIVIDER as f32))
                    .h_full()
                    .cursor(CursorStyle::ResizeLeftRight)
            })
            .when(!row, |d| {
                d.h(px(SPLIT_DIVIDER as f32))
                    .w_full()
                    .cursor(CursorStyle::ResizeUpDown)
            })
            .bg(if active {
                accent.opacity(0.5)
            } else {
                self.kit.c("borderSoft")
            })
            .hover(move |s| s.bg(accent.opacity(0.45)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    if event.click_count == 2 {
                        this.workspace.dock.state.set_split_ratio(edge, &path, 0.5);
                        this.workspace.dock.resize = None;
                    } else {
                        let start_pos = if row {
                            f64::from(event.position.x)
                        } else {
                            f64::from(event.position.y)
                        };
                        this.workspace.dock.resize = Some(DragResize::Split {
                            edge,
                            path: path.clone(),
                            axis,
                            start_pos,
                            start_first: first_size,
                            total_size,
                        });
                    }
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .when(active, |d| d.child(Self::resize_capture_canvas(owner)))
    }

    fn resize_capture_canvas(owner: Entity<Self>) -> AnyElement {
        canvas(
            |_, _, _| (),
            move |_, _, window: &mut Window, _| {
                let moving = owner.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    moving.update(cx, |this, cx| {
                        let Some(drag) = this.workspace.dock.resize.clone() else {
                            return;
                        };
                        if event.pressed_button != Some(MouseButton::Left)
                            || !window.is_window_active()
                        {
                            this.workspace.dock.resize = None;
                            cx.notify();
                            return;
                        }
                        cx.stop_propagation();
                        this.apply_resize_drag(&drag, event.position, cx);
                    });
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                        owner.update(cx, |this, cx| {
                            if let Some(drag) = this.workspace.dock.resize.take() {
                                this.apply_resize_drag(&drag, event.position, cx);
                                cx.notify();
                            }
                        });
                    }
                });
            },
        )
        .size_full()
        .into_any_element()
    }

    fn apply_resize_drag(&mut self, drag: &DragResize, pos: Point<Pixels>, cx: &mut Context<Self>) {
        match drag {
            DragResize::Region {
                edge,
                start_pos,
                start_size,
                limits,
            } => {
                let delta = match edge {
                    DockEdge::Left => f64::from(pos.x) - start_pos,
                    DockEdge::Right => start_pos - f64::from(pos.x),
                    DockEdge::Bottom => start_pos - f64::from(pos.y),
                };
                let next = (start_size + delta).round().clamp(limits.0, limits.1);
                if self.workspace.dock.state.region(*edge).size != Some(next) {
                    self.workspace.dock.state.set_region_size(*edge, Some(next));
                    cx.notify();
                }
            }
            DragResize::Split {
                edge,
                path,
                axis,
                start_pos,
                start_first,
                total_size,
            } => {
                let delta = if *axis == SplitAxis::Row {
                    f64::from(pos.x) - start_pos
                } else {
                    f64::from(pos.y) - start_pos
                };
                let ratio = ((start_first + delta) / total_size.max(1.)) as f32;
                if self
                    .workspace
                    .dock
                    .state
                    .set_split_ratio(*edge, path, ratio)
                {
                    cx.notify();
                }
            }
        }
    }

    pub(super) fn edge_drop_target(
        &self,
        container: Div,
        edge: DockEdge,
        cx: &Context<Self>,
    ) -> Div {
        let accent = self.kit.c("accent");
        container
            .drag_over::<DockDrag>(move |s, _, _, _| s.border_2().border_color(accent))
            .on_drop(cx.listener(move |this, drag: &DockDrag, window, cx| {
                this.dock_panel_at(drag.panel.clone(), edge, window, cx);
            }))
    }

    pub(super) fn render_dock_node(
        &self,
        edge: DockEdge,
        node: &ResolvedNode,
        cx: &Context<Self>,
    ) -> AnyElement {
        match node {
            ResolvedNode::Tabs {
                leaf_id,
                panels,
                active,
                width,
                height,
            } => self
                .render_tab_leaf(edge, leaf_id, panels, active, *width, *height, cx)
                .into_any_element(),
            ResolvedNode::Split {
                axis,
                path,
                first_size,
                second_size,
                total_size,
                a,
                b,
                ..
            } => {
                let row = *axis == SplitAxis::Row;
                let mut container = div().size_full().flex().overflow_hidden();
                if !row {
                    container = container.flex_col();
                }
                let first = div()
                    .flex_none()
                    .overflow_hidden()
                    .when(row, |d| d.w(px(*first_size as f32)).h_full())
                    .when(!row, |d| d.h(px(*first_size as f32)).w_full())
                    .child(self.render_dock_node(edge, a, cx));
                let second = div()
                    .flex_none()
                    .overflow_hidden()
                    .when(row, |d| d.w(px(*second_size as f32)).h_full())
                    .when(!row, |d| d.h(px(*second_size as f32)).w_full())
                    .child(self.render_dock_node(edge, b, cx));
                container
                    .child(first)
                    .child(self.split_splitter(
                        edge,
                        path.clone(),
                        *axis,
                        *first_size,
                        *total_size,
                        cx,
                    ))
                    .child(second)
                    .into_any_element()
            }
        }
    }

    fn render_tab_leaf(
        &self,
        edge: DockEdge,
        leaf_id: &str,
        panels: &[PanelId],
        active: &PanelId,
        width: f64,
        _height: f64,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let kit = &self.kit;
        let accent = kit.c("accent");
        let active_anchor = active.clone();
        let mut strip = div()
            .id(SharedString::from(format!("dock-tabs-{leaf_id}")))
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .items_center()
            .overflow_x_scroll()
            .drag_over::<DockDrag>(move |s, _, _, _| s.border_b_2().border_color(accent))
            .on_drop(cx.listener(move |this, drag: &DockDrag, window, cx| {
                this.drop_panel_on_target(
                    drag.panel.clone(),
                    edge,
                    &active_anchor,
                    DropZone::Center,
                    window,
                    cx,
                );
            }));

        for (i, panel) in panels.iter().enumerate() {
            let title = panel.title(&self.state).unwrap_or("Panel").to_owned();
            let is_active = panel == active;
            let select_id = panel.clone();
            let target_id = panel.clone();
            let tab_btn = handle(
                tab(
                    kit,
                    SharedString::from(format!("dock-tab-{leaf_id}-{i}")),
                    is_active,
                ),
                panel.clone(),
                title.clone(),
                kit,
            )
            .px_2()
            .aria_label(title.clone())
            .child(frame::icon(
                kit,
                panel.icon(),
                13.,
                if is_active { "accent" } else { "textDim" },
            ))
            .child(div().truncate().max_w(px(160.)).child(title))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.workspace.dock.state.select_panel(&select_id);
                this.ensure_panel_entity(&select_id, window, cx);
                cx.notify();
            }))
            .on_drop(cx.listener(move |this, drag: &DockDrag, window, cx| {
                this.drop_panel_on_target(
                    drag.panel.clone(),
                    edge,
                    &target_id,
                    DropZone::Center,
                    window,
                    cx,
                );
            }));
            strip = strip.child(tab_btn);
        }

        let menu_panel = active.clone();
        let detach_panel = active.clone();
        let close_panel = active.clone();
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(32.))
            .bg(kit.c("panel"))
            .border_b_1()
            .border_color(kit.c("borderSoft"))
            .pr_1()
            .child(strip)
            .child(
                tool_with_id(
                    kit,
                    SharedString::from(format!("dock-menu-{leaf_id}")),
                    "Panel layout options",
                    "ellipsis",
                    false,
                    false,
                )
                .on_click(cx.listener(
                    move |this, event: &ClickEvent, window, cx| {
                        this.panel_leaf_menu(
                            menu_panel.clone(),
                            edge,
                            event.position(),
                            window,
                            cx,
                        );
                    },
                )),
            )
            .when(width >= 220., |bar| {
                bar.child(
                    tool_with_id(
                        kit,
                        SharedString::from(format!("dock-detach-{leaf_id}")),
                        "Detach panel",
                        "external-link",
                        false,
                        false,
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.detach_dock_panel(detach_panel.clone(), window, cx);
                    })),
                )
            })
            .child(
                tool_with_id(
                    kit,
                    SharedString::from(format!("dock-close-{leaf_id}")),
                    "Close panel",
                    "x",
                    false,
                    false,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.hide_panel(&close_panel, window, cx);
                })),
            );

        let body_anchor = active.clone();
        let mut content = div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .children(self.panel_view(active));

        if cx.has_active_drag() {
            let zone_div = |zone: DropZone| {
                let anchor = body_anchor.clone();
                let mut z = div()
                    .absolute()
                    .drag_over::<DockDrag>(move |s, _, _, _| {
                        s.bg(accent.opacity(0.16)).border_2().border_color(accent)
                    })
                    .on_drop(cx.listener(move |this, drag: &DockDrag, window, cx| {
                        this.drop_panel_on_target(
                            drag.panel.clone(),
                            edge,
                            &anchor,
                            zone,
                            window,
                            cx,
                        );
                    }));
                z = match zone {
                    DropZone::Left => z.top_0().bottom_0().left_0().w(relative(0.24)),
                    DropZone::Right => z.top_0().bottom_0().right_0().w(relative(0.24)),
                    DropZone::Top => z.left_0().right_0().top_0().h(relative(0.24)),
                    DropZone::Bottom => z.left_0().right_0().bottom_0().h(relative(0.24)),
                    DropZone::Center => z
                        .left(relative(0.24))
                        .right(relative(0.24))
                        .top(relative(0.24))
                        .bottom(relative(0.24)),
                };
                z
            };
            content = content
                .child(zone_div(DropZone::Center))
                .child(zone_div(DropZone::Left))
                .child(zone_div(DropZone::Right))
                .child(zone_div(DropZone::Top))
                .child(zone_div(DropZone::Bottom));
        }

        div()
            .id(SharedString::from(format!("dock-leaf-{leaf_id}")))
            .size_full()
            .flex()
            .flex_col()
            .bg(kit.c("panel"))
            .overflow_hidden()
            .child(header)
            .child(content)
    }

    fn panel_leaf_menu(
        &mut self,
        panel: PanelId,
        current_edge: DockEdge,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut actions = Vec::new();
        let mut items = Vec::new();
        let mut add = |action: LeafMenuAction, text: String, icon: &str| {
            actions.push(action);
            items.push(MenuItem {
                text,
                icon_name: icon.into(),
                enabled: true,
                ..Default::default()
            });
        };
        for edge in DockEdge::ALL {
            if edge != current_edge {
                let icon = match edge {
                    DockEdge::Left => "arrow-left",
                    DockEdge::Right => "arrow-right",
                    DockEdge::Bottom => "chevron-down",
                };
                add(
                    LeafMenuAction::Move(edge),
                    format!("Move to {}", edge.label()),
                    icon,
                );
            }
        }
        add(
            LeafMenuAction::Split(current_edge, SplitAxis::Row),
            format!("Split side by side in {}", current_edge.label()),
            "columns-2",
        );
        add(
            LeafMenuAction::Split(current_edge, SplitAxis::Column),
            format!("Split top and bottom in {}", current_edge.label()),
            "rows-2",
        );
        add(
            LeafMenuAction::Detach,
            "Detach to separate window".into(),
            "external-link",
        );
        add(LeafMenuAction::Close, "Close panel".into(), "x");

        let previous = window.focused(cx);
        let menu = cx.new(|cx| {
            let mut menu = StitchMenu::new(self.kit.clone(), items, at, window, cx);
            menu.width = 250.;
            menu.accessible_name = Some("Panel layout".into());
            menu
        });
        cx.subscribe_in(
            &menu,
            window,
            move |this, source, event: &MenuEvent, window, cx| {
                if this.workspace.dock.menu.as_ref() != Some(source) {
                    return;
                }
                this.workspace.dock.menu = None;
                if let MenuEvent::Triggered(i) = event
                    && let Some(action) = actions.get(*i)
                {
                    this.focus.focus(window, cx);
                    match action {
                        LeafMenuAction::Move(edge) => {
                            this.dock_panel_at(panel.clone(), *edge, window, cx);
                        }
                        LeafMenuAction::Split(edge, axis) => {
                            this.workspace
                                .dock
                                .state
                                .split_panel(panel.clone(), *edge, *axis);
                            this.ensure_panel_entity(&panel, window, cx);
                        }
                        LeafMenuAction::Detach => {
                            this.detach_dock_panel(panel.clone(), window, cx);
                        }
                        LeafMenuAction::Close => {
                            this.hide_panel(&panel, window, cx);
                        }
                    }
                } else if let Some(focus) = &previous {
                    focus.focus(window, cx);
                }
                cx.notify();
            },
        )
        .detach();
        self.workspace.dock.menu_x = f64::from(at.x);
        self.workspace.dock.menu = Some(menu);
        cx.notify();
    }
}
