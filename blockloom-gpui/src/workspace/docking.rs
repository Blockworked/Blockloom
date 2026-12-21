//! Tool windows borrow the live panel from the editor that owns its commands.
use super::*;
use crate::plugins::PanelKey;
use blockstitch_gpui::{
    FONT_FAMILY,
    popups::{MenuEvent, StitchMenu},
};
use blockstitch_view::popups::MenuItem;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Deserialize, Serialize)]
pub(crate) enum Pane {
    Actors,
    Inspector,
    Plugins,
}

impl Pane {
    fn title(self) -> &'static str {
        match self {
            Self::Actors => "Actors",
            Self::Inspector => "Inspector",
            Self::Plugins => "Plugin panels",
        }
    }
}

pub(crate) const PLUGIN_WIDTH: f64 = 388.;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub(crate) enum Slot {
    Left,
    Right,
    #[default]
    Tray,
}

impl Slot {
    pub(crate) fn fits(self, width: f64) -> Self {
        if width >= PLUGIN_WIDTH + 470. {
            self
        } else {
            Self::Tray
        }
    }
}

pub(crate) fn handle(title: Stateful<Div>, pane: Pane, kit: &Rc<Kit>) -> Stateful<Div> {
    let kit = kit.clone();
    title.on_drag(pane, move |pane, _, _, cx| {
        cx.new(|_| Tip(kit.clone(), pane.title()))
    })
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Deserialize, Serialize)]
pub(crate) enum DockItem {
    Group(Pane),
    Panel(PanelKey),
}

impl DockItem {
    fn title<'a>(&self, editor: &'a Editor) -> Option<&'a str> {
        match self {
            Self::Group(pane) => Some(pane.title()),
            Self::Panel(key) => key.title(&editor.state),
        }
    }

    fn view(&self, editor: &Editor, cx: &App) -> Option<AnyView> {
        match self {
            Self::Group(Pane::Actors) => editor.actors.clone().map(Into::into),
            Self::Group(Pane::Inspector) => editor
                .actors
                .as_ref()
                .map(|a| a.read(cx).inspector.clone().into()),
            Self::Group(Pane::Plugins) => editor.plugin_dock.clone().map(Into::into),
            Self::Panel(key) => editor.plugin_views.get(key).cloned().map(Into::into),
        }
    }
}

pub(super) struct Placement {
    request: Rc<()>,
    handle: Option<WindowHandle<Detached>>,
    pub(super) bounds: Bounds<Pixels>,
}

#[derive(Default)]
pub(super) struct Dock {
    pub(super) menu: Option<Entity<StitchMenu>>,
    pub(super) flipped: bool,
    pub(super) right_width: SidebarWidth,
    pub(super) plugin_slot: Slot,
    pub(super) windows: HashMap<DockItem, Placement>,
    returning: Option<PanelKey>,
}

impl Dock {
    pub(super) fn out(&self, pane: Pane) -> bool {
        self.windows.contains_key(&DockItem::Group(pane))
    }
}

struct Detached {
    tool: DockItem,
    editor: WeakEntity<Editor>,
    dock_requested: bool,
}

impl Render for Detached {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(editor) = self.editor.upgrade() else {
            window.remove_window();
            return div();
        };
        let editor = editor.read(cx);
        let kit = editor.kit.clone();
        let view = self.tool.view(editor, cx);
        let title = self.tool.title(editor).unwrap_or_default().to_owned();
        let Some(view) = view else {
            window.remove_window();
            return div();
        };
        if self.tool == DockItem::Group(Pane::Actors)
            && let Some(actors) = editor.actors.clone()
        {
            actors.update(cx, |a, cx| {
                a.set_width(f64::from(window.viewport_size().width), cx)
            });
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(kit.c("panel"))
            .text_color(kit.c("text"))
            .font_family(FONT_FAMILY)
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
                    .child(div().min_w_0().truncate().child(title))
                    .child(
                        tool(&kit, "Dock", "panel-left", false, true).on_click(cx.listener(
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
                    .justify_center()
                    .when(matches!(self.tool, DockItem::Panel(_)), |d| {
                        d.flex_col().px_2()
                    })
                    .child(view),
            )
    }
}

#[derive(Clone, Copy)]
enum Action {
    Show(Pane),
    Return(usize),
    Detach(Pane),
    Swap,
    Reset,
    Command(&'static str),
}

impl Editor {
    pub(crate) fn set_plugin_slot(&mut self, slot: Slot, cx: &mut Context<Self>) {
        if self.plugin_dock.is_none() {
            return;
        }
        self.workspace.plugin_slot = slot;
        if slot == Slot::Tray {
            self.clear_tray();
        }
        cx.notify();
    }

    pub(crate) fn clear_tray(&mut self) {
        self.close_problems();
        self.run_log = None;
        self.assets = None;
        self.profiler = None;
    }

    pub(super) fn drop_zone(&self, zone: Div, slot: Slot, cx: &Context<Self>) -> Div {
        let marker = self.kit.c("textDim");
        zone.drag_over::<Pane>(move |s, _, _, _| s.border_2().border_color(marker))
            .on_drop(cx.listener(move |this, pane: &Pane, _, cx| {
                if this.workspace.dock.out(*pane) {
                    return;
                }
                match pane {
                    Pane::Plugins => this.set_plugin_slot(slot, cx),
                    _ if slot != Slot::Tray => {
                        this.workspace.dock.flipped =
                            (*pane == Pane::Actors) == (slot == Slot::Right);
                        cx.notify();
                    }
                    _ => {}
                }
            }))
    }

    pub(crate) fn plugins_detached(&self) -> bool {
        self.workspace.dock.out(Pane::Plugins)
    }

    pub(crate) fn docked_plugins(&self) -> Option<Entity<crate::plugins::Plugins>> {
        self.plugin_dock
            .clone()
            .filter(|_| !self.plugins_detached() && self.workspace.dock.plugin_slot == Slot::Tray)
    }

    pub(crate) fn dock_plugins(&mut self, cx: &mut Context<Self>) {
        self.redock(Pane::Plugins, cx);
    }

    fn reveal_dock(&mut self, pane: Pane) {
        match pane {
            Pane::Actors => self.workspace.actors = Some(true),
            Pane::Inspector => self.workspace.inspector = Some(true),
            Pane::Plugins if self.workspace.plugin_slot == Slot::Tray => self.clear_tray(),
            Pane::Plugins => {}
        }
    }

    fn redock(&mut self, pane: Pane, cx: &mut Context<Self>) {
        self.close_tool(&DockItem::Group(pane), cx);
    }

    pub(crate) fn floating_panels(&self) -> Vec<PanelKey> {
        self.workspace
            .dock
            .windows
            .keys()
            .filter_map(|tool| match tool {
                DockItem::Panel(key) => Some(key.clone()),
                _ => None,
            })
            .collect()
    }

    fn set_detached(&self, tool: &DockItem, detached: bool, cx: &mut Context<Self>) {
        let panel = match tool {
            DockItem::Panel(key) => self.plugin_views.get(key),
            DockItem::Group(Pane::Plugins) => self.plugin_dock.as_ref(),
            _ => None,
        };
        if let Some(panel) = panel {
            panel.update(cx, |p, cx| {
                p.set_detached(detached);
                cx.notify();
            });
        }
    }

    pub(crate) fn close_tool(&mut self, tool: &DockItem, cx: &mut Context<Self>) {
        if let Some(entry) = self.workspace.dock.windows.remove(tool) {
            if let Some(handle) = entry.handle {
                let _ = handle.update(cx, |_, window, _| window.remove_window());
            }
            self.set_detached(tool, false, cx);
            cx.notify();
        }
    }

    pub(crate) fn dock_panel(&mut self, key: &PanelKey, cx: &mut Context<Self>) {
        self.close_tool(&DockItem::Panel(key.clone()), cx);
        self.workspace.dock.returning = Some(key.clone());
        cx.notify();
    }

    pub(crate) fn return_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal.is_some() {
            return;
        }
        let Some(key) = self.workspace.dock.returning.take() else {
            return;
        };
        if key.title(&self.state).is_none() {
            return;
        }
        if self.plugin_dock.is_none() {
            self.toggle_plugin_dock(window, cx);
        }
        if let Some(group) = &self.plugin_dock {
            group.update(cx, |p, cx| p.select_key(&key, cx));
        }
    }

    fn detach(&mut self, pane: Pane, cx: &mut Context<Self>) {
        if self.workspace.dock.out(pane) {
            self.reveal_dock(pane);
            self.redock(pane, cx);
        } else {
            self.open_tool(DockItem::Group(pane), None, cx);
        }
    }

    pub(crate) fn open_tool(
        &mut self,
        tool: DockItem,
        saved: Option<[f32; 4]>,
        cx: &mut Context<Self>,
    ) {
        if self.workspace.dock.windows.contains_key(&tool) || tool.view(self, cx).is_none() {
            return;
        }
        let Some(title) = tool.title(self).map(String::from) else {
            return;
        };
        let (width, min_width) = match tool {
            DockItem::Group(Pane::Actors) => (300., 240.),
            DockItem::Group(Pane::Inspector) => (sidebar::Inspector::WIDTH as f32, 240.),
            _ => (640., 420.),
        };
        let bounds = layout::window_bounds(saved, width, min_width, cx);
        let options = WindowOptions {
            titlebar: Some(TitlebarOptions {
                title: Some(format!("{title} - Blockloom").into()),
                ..Default::default()
            }),
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(min_width), px(260.))),
            ..Default::default()
        };
        // Reserve the slot while the OS opens the window. Reset can cancel it.
        let request = Rc::new(());
        self.workspace.dock.windows.insert(
            tool.clone(),
            Placement {
                request: request.clone(),
                handle: None,
                bounds,
            },
        );
        self.set_detached(&tool, true, cx);
        cx.notify();
        let owner = cx.weak_entity();
        let target = tool.clone();
        let ticket = request.clone();
        let task = cx.open_window(options, move |window, cx| {
            let handle = window.window_handle().downcast::<Detached>().unwrap();
            let view = cx.new(|cx| {
                cx.observe_window_bounds(window, |this: &mut Detached, window, cx| {
                    let bounds = window.window_bounds().get_bounds();
                    let _ = this.editor.update(cx, |editor, cx| {
                        if let Some(entry) = editor.workspace.dock.windows.get_mut(&this.tool)
                            && entry.handle == window.window_handle().downcast::<Detached>()
                            && entry.bounds != bounds
                        {
                            entry.bounds = bounds;
                            cx.notify();
                        }
                    });
                })
                .detach();
                Detached {
                    tool: target.clone(),
                    editor: owner.clone(),
                    dock_requested: false,
                }
            });
            let mounted = owner
                .update(cx, |editor, cx| {
                    let Some(entry) = editor.workspace.dock.windows.get_mut(&target) else {
                        return false;
                    };
                    if !Rc::ptr_eq(&entry.request, &ticket) {
                        return false;
                    }
                    entry.handle = Some(handle);
                    cx.observe_release(&view, move |editor, view, cx| {
                        if editor
                            .workspace
                            .dock
                            .windows
                            .get(&target)
                            .and_then(|e| e.handle)
                            != Some(handle)
                        {
                            return;
                        }
                        editor.workspace.dock.windows.remove(&target);
                        editor.set_detached(&target, false, cx);
                        match &target {
                            DockItem::Group(pane) if view.dock_requested => {
                                editor.reveal_dock(*pane)
                            }
                            DockItem::Panel(key)
                                if view.dock_requested || editor.plugin_dock.is_some() =>
                            {
                                editor.workspace.dock.returning = Some(key.clone());
                            }
                            _ => {}
                        }
                        cx.notify();
                    })
                    .detach();
                    cx.notify();
                    true
                })
                .unwrap_or(false);
            if mounted && let Some(editor) = owner.upgrade() {
                window
                    .observe_release(&editor, cx, |_, window, _| window.remove_window())
                    .detach();
                view.update(cx, |_, cx| {
                    cx.observe(&editor, |_, _, cx| cx.notify()).detach()
                });
            } else {
                window.remove_window();
            }
            view
        });
        cx.spawn(async move |owner, cx| {
            if let Err(err) = task.await {
                let _ = owner.update(cx, |editor, cx| {
                    if editor
                        .workspace
                        .dock
                        .windows
                        .get(&tool)
                        .is_some_and(|e| Rc::ptr_eq(&e.request, &request))
                    {
                        editor.close_tool(&tool, cx);
                        editor.error = Some(format!("Could not open {title}: {err}"));
                    }
                });
            }
        })
        .detach();
    }

    pub(crate) fn reset_dock(&mut self, cx: &mut Context<Self>) {
        for tool in self
            .workspace
            .dock
            .windows
            .keys()
            .cloned()
            .collect::<Vec<_>>()
        {
            self.close_tool(&tool, cx);
        }
        self.workspace.dock = Default::default();
        self.workspace.plugin_slot = Slot::Tray;
        self.workspace.actors = None;
        self.workspace.inspector = None;
        self.workspace.palette = None;
        self.workspace.split = false;
        self.workspace.split_width = Default::default();
        self.actor_width = Default::default();
        self.palette_width = Default::default();
        cx.notify();
    }

    pub(super) fn window_menu(
        &mut self,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let layout = Panels::new(
            f64::from(window.viewport_size().width) - 2. * frame::inset(window),
            &self.workspace,
            &self.actor_width,
            &self.palette_width,
        );
        let mut actions = vec![];
        let mut items = vec![];
        let mut add = |action, text: String, icon: &str| {
            let shortcut_text = if let Action::Command(id) = action {
                self.shortcuts.keys(id).first().cloned().unwrap_or_default()
            } else {
                String::new()
            };
            actions.push(action);
            items.push(MenuItem {
                text,
                icon_name: icon.into(),
                enabled: match action {
                    Action::Command(id) => {
                        crate::commands::enabled(id, &self.state, self.game.is_some())
                    }
                    _ => true,
                },
                shortcut_text,
                ..Default::default()
            });
        };
        let floating = self.floating_panels();
        for (pane, visible, icon) in [
            (Pane::Actors, layout.actors > 0., "panel-left"),
            (Pane::Inspector, layout.inspector, "sliders-horizontal"),
            (Pane::Plugins, self.plugin_dock.is_some(), "puzzle"),
        ] {
            if pane == Pane::Plugins && self.available_panel().is_none() {
                continue;
            }
            let out = self.workspace.dock.out(pane);
            if !out {
                add(
                    Action::Show(pane),
                    format!("{} {}", if visible { "Hide" } else { "Show" }, pane.title()),
                    icon,
                );
            }
            add(
                Action::Detach(pane),
                format!("{} {}", if out { "Dock" } else { "Detach" }, pane.title()),
                if out { "panel-left" } else { "external-link" },
            );
        }
        for (i, key) in floating.iter().enumerate() {
            if let Some(title) = key.title(&self.state) {
                add(Action::Return(i), format!("Dock {title}"), "panel-left");
            }
        }
        add(Action::Swap, "Swap sidebars".into(), "arrow-right");
        add(
            Action::Command("editor.plugins"),
            "Plugins".into(),
            "puzzle",
        );
        add(Action::Command("editor.lighting"), "Lighting".into(), "sun");
        add(
            Action::Command("editor.terrain"),
            "Terrain".into(),
            "layers",
        );
        add(Action::Reset, "Reset layout".into(), "rotate-ccw");
        let previous = window.focused(cx);
        let menu = cx.new(|cx| {
            let mut menu = StitchMenu::new(self.kit.clone(), items, at, window, cx);
            menu.width = 262.;
            menu.accessible_name = Some("Window".into());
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
                if let Some(focus) = &previous {
                    focus.focus(window, cx);
                }
                if let MenuEvent::Triggered(i) = event
                    && let Some(action) = actions.get(*i)
                {
                    match *action {
                        Action::Show(Pane::Plugins) => this.toggle_plugin_dock(window, cx),
                        Action::Show(pane) => {
                            if !this.workspace.editor_shown() {
                                this.show_tab(Tab::Code, window, cx);
                            }
                            if this.workspace.split && layout.width < 710. {
                                this.workspace.split = false;
                            }
                            if pane == Pane::Actors {
                                this.workspace.actors = Some(layout.actors == 0.);
                                if layout.actors == 0.
                                    && layout.inspector
                                    && layout.center
                                        < if this.workspace.split { 678. } else { 578. }
                                {
                                    this.workspace.inspector = Some(false);
                                }
                            } else {
                                this.workspace.inspector = Some(!layout.inspector);
                            }
                        }
                        Action::Detach(pane) => {
                            if pane == Pane::Plugins && this.plugin_dock.is_none() {
                                this.toggle_plugin_dock(window, cx);
                            }
                            this.detach(pane, cx);
                        }
                        Action::Return(i) => this.dock_panel(&floating[i], cx),
                        Action::Swap => this.workspace.dock.flipped = !this.workspace.dock.flipped,
                        Action::Reset => this.reset_layout(window, cx),
                        Action::Command(id) => this.run_action(id, window, cx),
                    }
                }
                cx.notify();
            },
        )
        .detach();
        self.workspace.dock.menu = Some(menu);
        cx.notify();
    }
}
