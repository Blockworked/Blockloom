//! Local workspace preferences. Never write window state into the game project.
use super::{
    DockEdge, DockNode, DockState, FloatingWindow, Home, PanelId, SplitAxis, Tab,
    dock_tree::LEGACY_PLUGIN_WIDTH,
};
use crate::{Editor, plugins::PanelKey};
use blockstitch_gpui::resize::SidebarWidth;
use gpui::{App, Bounds, MouseButton, MouseDownEvent, Pixels, Window, point, px, size};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{path::PathBuf, time::Duration};

const LAYOUT_VERSION: u32 = 2;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct CenterWidths {
    pub(super) palette: Option<f64>,
    pub(super) split: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct LayoutV2 {
    version: u32,
    pub(super) tab: Tab,
    pub(super) split: bool,
    pub(super) palette: Option<bool>,
    pub(super) widths: CenterWidths,
    pub(super) dock: DockState,
}

impl Default for LayoutV2 {
    fn default() -> Self {
        Self {
            version: LAYOUT_VERSION,
            tab: Tab::Code,
            split: false,
            palette: None,
            widths: CenterWidths::default(),
            dock: DockState::default(),
        }
    }
}

// Legacy v1 layout shapes kept read-only for backward-compatible migration.
mod v1 {
    use super::*;

    #[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
    #[serde(default)]
    pub(super) struct Widths {
        pub(super) left: Option<f64>,
        pub(super) right: Option<f64>,
        pub(super) palette: Option<f64>,
        pub(super) split: Option<f64>,
    }

    #[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
    pub(super) enum Tray {
        Assets,
        Log,
        Profiler,
        Problems,
        Git,
    }

    #[derive(Clone, Copy, Default, Debug, PartialEq, Deserialize)]
    pub(super) enum Slot {
        Left,
        Right,
        #[default]
        Tray,
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
    pub(super) enum Pane {
        Actors,
        Inspector,
        Plugins,
    }

    #[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
    pub(super) enum DockItem {
        Group(Pane),
        Panel(PanelKey),
    }

    #[derive(Clone, Debug, Default, Deserialize)]
    #[serde(default)]
    pub(super) struct Layout {
        pub(super) tab: Tab,
        pub(super) split: bool,
        pub(super) actors: Option<bool>,
        pub(super) inspector: Option<bool>,
        pub(super) palette: Option<bool>,
        pub(super) flipped: bool,
        pub(super) widths: Widths,
        pub(super) tray: Option<Tray>,
        pub(super) plugins: bool,
        pub(super) slot: Slot,
        pub(super) selected: Option<PanelKey>,
        pub(super) windows: Vec<(DockItem, [f32; 4])>,
    }

    pub(super) fn migrate(old: Layout, declared_plugins: &[PanelKey]) -> LayoutV2 {
        let mut dock = DockState {
            left: Default::default(),
            right: Default::default(),
            bottom: Default::default(),
            floating: vec![],
            hidden: vec![],
            auto_actors: old.actors.is_none(),
            auto_inspector: old.inspector.is_none(),
            prefer_left: false,
        };
        let actors_edge = if old.flipped {
            DockEdge::Right
        } else {
            DockEdge::Left
        };
        let inspector_edge = if old.flipped {
            DockEdge::Left
        } else {
            DockEdge::Right
        };
        if let Some(left) = old.widths.left.filter(|v| v.is_finite() && *v > 0.) {
            dock.set_region_size(DockEdge::Left, Some(left));
        }
        if old.flipped
            && let Some(right) = old.widths.right.filter(|v| v.is_finite() && *v != 0.)
        {
            dock.set_region_size(DockEdge::Right, Some(right.abs()));
        }

        let mut detached_actors = false;
        let mut detached_inspector = false;
        for (item, bounds) in old.windows {
            match item {
                DockItem::Group(Pane::Actors) => {
                    detached_actors = true;
                    dock.floating.push(FloatingWindow {
                        panel: PanelId::Actors,
                        bounds,
                        home: Home::edge(actors_edge),
                    });
                }
                DockItem::Group(Pane::Inspector) => {
                    detached_inspector = true;
                    dock.floating.push(FloatingWindow {
                        panel: PanelId::Inspector,
                        bounds,
                        home: Home::edge(inspector_edge),
                    });
                }
                DockItem::Panel(key) => {
                    let home_edge = match old.slot {
                        Slot::Left => DockEdge::Left,
                        Slot::Right => DockEdge::Right,
                        Slot::Tray => DockEdge::Bottom,
                    };
                    dock.floating.push(FloatingWindow {
                        panel: PanelId::plugin(key),
                        bounds,
                        home: Home::edge(home_edge),
                    });
                }
                DockItem::Group(Pane::Plugins) => {
                    let target = old
                        .selected
                        .clone()
                        .or_else(|| declared_plugins.first().cloned());
                    if let Some(key) = target {
                        dock.floating.push(FloatingWindow {
                            panel: PanelId::plugin(key),
                            bounds,
                            home: Home::edge(DockEdge::Bottom),
                        });
                    }
                }
            }
        }

        if !detached_actors {
            if old.actors == Some(false) {
                dock.hidden.push((PanelId::Actors, Home::edge(actors_edge)));
            } else {
                dock.region_mut(actors_edge).tree =
                    Some(DockNode::tabs(vec![PanelId::Actors], PanelId::Actors));
                dock.region_mut(actors_edge).open = true;
            }
        }
        if !detached_inspector {
            if old.inspector == Some(false) {
                dock.hidden
                    .push((PanelId::Inspector, Home::edge(inspector_edge)));
            } else {
                dock.region_mut(inspector_edge).tree =
                    Some(DockNode::tabs(vec![PanelId::Inspector], PanelId::Inspector));
                dock.region_mut(inspector_edge).open = true;
            }
        }

        if let Some(tray) = old.tray {
            let panel = match tray {
                Tray::Assets => PanelId::Assets,
                Tray::Log => PanelId::RunLog,
                Tray::Profiler => PanelId::Profiler,
                Tray::Problems => PanelId::Problems,
                Tray::Git => PanelId::Git,
            };
            dock.bottom.tree = Some(DockNode::tabs(vec![panel.clone()], panel));
            dock.bottom.open = true;
        }

        let plugin_edge = match old.slot {
            Slot::Left => DockEdge::Left,
            Slot::Right => DockEdge::Right,
            Slot::Tray => DockEdge::Bottom,
        };
        let mut remaining: Vec<PanelId> = declared_plugins
            .iter()
            .map(|k| PanelId::plugin(k.clone()))
            .filter(|id| !dock.is_floating(id))
            .collect();
        if remaining.is_empty()
            && let Some(selected) = old.selected.clone()
        {
            let id = PanelId::plugin(selected);
            if !dock.is_floating(&id) {
                remaining.push(id);
            }
        }
        if old.plugins && !remaining.is_empty() {
            let active = old
                .selected
                .map(PanelId::plugin)
                .filter(|id| remaining.contains(id))
                .unwrap_or_else(|| remaining[0].clone());
            let group = DockNode::tabs(remaining, active);
            let region = dock.region_mut(plugin_edge);
            match region.tree.take() {
                None => region.tree = Some(group),
                Some(existing) => {
                    let axis = match plugin_edge {
                        DockEdge::Bottom => SplitAxis::Row,
                        DockEdge::Left | DockEdge::Right => SplitAxis::Column,
                    };
                    let sibling_w = region.size.unwrap_or(plugin_edge.limits().0);
                    if plugin_edge != DockEdge::Bottom {
                        let ratio =
                            (LEGACY_PLUGIN_WIDTH / (LEGACY_PLUGIN_WIDTH + sibling_w)) as f32;
                        region.tree = Some(DockNode::split(axis, ratio, group, existing));
                    } else {
                        region.tree = Some(DockNode::split(axis, 0.5, existing, group));
                    }
                }
            }
            region.open = true;
        } else if !old.plugins {
            for id in remaining {
                dock.hidden.push((id, Home::edge(plugin_edge)));
            }
        }

        dock.normalize();
        LayoutV2 {
            version: LAYOUT_VERSION,
            tab: old.tab,
            split: old.split,
            palette: old.palette,
            widths: CenterWidths {
                palette: old.widths.palette,
                split: old.widths.split,
            },
            dock,
        }
    }
}

fn layout_path(version: &str, project: &str) -> PathBuf {
    let key = Sha256::digest(project.as_bytes());
    blockloom_core::project::data_dir()
        .join("layouts")
        .join(version)
        .join(format!("{key:x}.json"))
}

fn read_layout(project: &str, declared_plugins: &[PanelKey]) -> LayoutV2 {
    let v2 = layout_path("v2", project);
    if let Ok(bytes) = std::fs::read(&v2)
        && let Ok(mut parsed) = serde_json::from_slice::<LayoutV2>(&bytes)
    {
        parsed.version = LAYOUT_VERSION;
        parsed.dock.normalize();
        return parsed;
    }
    let v1 = layout_path("v1", project);
    if let Ok(bytes) = std::fs::read(&v1)
        && let Ok(parsed) = serde_json::from_slice::<v1::Layout>(&bytes)
    {
        return v1::migrate(parsed, declared_plugins);
    }
    LayoutV2::default()
}

#[derive(Default)]
pub(super) struct Session {
    pub(super) widths: CenterWidths,
    path: Option<PathBuf>,
    last: LayoutV2,
    restore: Vec<(PanelId, [f32; 4])>,
    save: Option<gpui::Task<()>>,
}

impl Session {
    pub(crate) fn flush(&mut self) {
        if self.save.take().is_some()
            && let Some(path) = &self.path
            && let Ok(text) = serde_json::to_string_pretty(&self.last)
            && let Err(error) = blockloom_core::hub::write_file_atomic(path, &text)
        {
            eprintln!("Could not save editor layout: {error}");
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.flush();
    }
}

/// Accept windows whose title bar meaningfully intersects an attached display,
/// tolerating slightly negative OS border offsets (such as Windows DWM frames).
fn fit(rect: [f32; 4], screen: Bounds<Pixels>, min: f32) -> Option<Bounds<Pixels>> {
    let [x, y, w, h] = rect;
    let (left, top) = (f32::from(screen.origin.x), f32::from(screen.origin.y));
    let (width, height) = (f32::from(screen.size.width), f32::from(screen.size.height));
    if !rect.iter().all(|v| v.is_finite()) || w <= 0. || h <= 0. || width < min || height < 260. {
        return None;
    }
    let title_h = h.min(36.);
    let overlap_x = (x + w).min(left + width) - x.max(left);
    let overlap_y = (y + title_h).min(top + height) - y.max(top);
    if overlap_x < 80. || overlap_y < 16. {
        return None;
    }
    let w = w.clamp(min, width);
    let h = h.clamp(260., height);
    let clamped_x = x.clamp(left, left + width - w);
    let clamped_y = y.clamp(top, top + height - h);
    Some(Bounds::new(
        point(px(clamped_x), px(clamped_y)),
        size(px(w), px(h)),
    ))
}

pub(super) fn window_bounds(
    saved: Option<[f32; 4]>,
    width: f32,
    min: f32,
    cx: &App,
) -> Bounds<Pixels> {
    saved
        .and_then(|r| {
            cx.displays()
                .iter()
                .find_map(|display| fit(r, display.bounds(), min))
        })
        .unwrap_or_else(|| Bounds::centered(None, size(px(width), px(580.)), cx))
}

fn preferred(width: &SidebarWidth, restored: Option<f64>) -> Option<f64> {
    let value = width.width(0., -100000., 100000.);
    if value == 0. { restored } else { Some(value) }
}

pub(super) fn reset_width(
    cx: &gpui::Context<Editor>,
    field: fn(&mut CenterWidths) -> &mut Option<f64>,
) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
    cx.listener(move |this, event: &MouseDownEvent, _, _| {
        if event.button == MouseButton::Left && event.click_count == 2 {
            *field(&mut this.workspace.layout.widths) = None;
        }
    })
}

impl Editor {
    pub(crate) fn flush_layout(&mut self) {
        self.workspace.layout.flush();
    }

    pub(crate) fn restore_layout(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        if self.workspace.layout.path.is_some() {
            return;
        }
        let Some(project) = self.state["project_path"]
            .as_str()
            .filter(|path| !path.is_empty())
        else {
            return;
        };
        let declared = PanelKey::declared(&self.state);
        let layout = read_layout(project, &declared);
        let path = layout_path("v2", project);
        let ws = &mut self.workspace;
        ws.layout.path = Some(path);
        ws.layout.last = layout.clone();
        ws.layout.widths = layout.widths;
        ws.palette = layout.palette;
        ws.dock.state = layout.dock;
        ws.layout.restore = ws
            .dock
            .state
            .floating
            .iter()
            .map(|win| (win.panel.clone(), win.bounds))
            .collect();
        let runtime = self.state["runtime_available"] == true;
        ws.split = layout.split && runtime;
        if (layout.tab != Tab::Code || ws.split) && (layout.tab != Tab::Game || runtime) {
            self.show_tab(layout.tab, window, cx);
        }
        // Ensure mounted docked built-in and plugin panels exist without stealing focus.
        let docked = self.workspace.dock.state.clone();
        for edge in DockEdge::ALL {
            if let Some(tree) = &docked.region(edge).tree
                && docked.region(edge).open
            {
                self.ensure_panels_in_node(tree, window, cx);
            }
        }
    }

    fn ensure_panels_in_node(
        &mut self,
        node: &DockNode,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        match node {
            DockNode::Tabs { active, .. } => {
                self.ensure_panel_entity(active, window, cx);
            }
            DockNode::Split { a, b, .. } => {
                self.ensure_panels_in_node(a, window, cx);
                self.ensure_panels_in_node(b, window, cx);
            }
        }
    }

    pub(crate) fn restore_windows(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        let windows = std::mem::take(&mut self.workspace.layout.restore);
        if windows.is_empty() {
            return;
        }
        for (panel, bounds) in windows {
            if !self.panel_available(&panel) {
                continue;
            }
            self.ensure_panel_entity(&panel, window, cx);
            self.open_detached_window(panel, Some(bounds), false, cx);
        }
    }

    pub(crate) fn save_layout(&mut self, cx: &mut gpui::Context<Self>) {
        let ws = &mut self.workspace;
        if ws.layout.path.is_none() {
            return;
        }
        let widths = ws.layout.widths;
        let layout = LayoutV2 {
            version: LAYOUT_VERSION,
            tab: ws.tab,
            split: ws.split,
            palette: ws.palette,
            widths: CenterWidths {
                palette: preferred(&self.palette_width, widths.palette),
                split: preferred(&ws.split_width, widths.split),
            },
            dock: ws.dock.state.clone(),
        };
        if ws.layout.last == layout {
            return;
        }
        ws.layout.last = layout;
        ws.layout.save = Some(cx.spawn(async move |editor, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(300))
                .await;
            let _ = editor.update(cx, |this, _| this.workspace.layout.flush());
        }));
    }

    pub(crate) fn reset_layout(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        self.reset_dock(cx);
        self.workspace.layout.widths = Default::default();
        self.workspace.layout.restore.clear();
        self.show_tab(Tab::Code, window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CenterWidths, DockEdge, DockState, FloatingWindow, Home, LayoutV2, PanelId, fit, v1,
    };
    use crate::plugins::PanelKey;
    use gpui::{Bounds, point, px, size};
    use serde_json::json;

    fn key(plugin: &str, name: &str) -> PanelKey {
        serde_json::from_value(json!({"plugin": plugin, "name": name})).unwrap()
    }

    #[test]
    fn layout_v2_round_trip_keeps_splits_independent_plugin_panels_and_detached_windows() {
        let mut dock = DockState::default();
        let p1 = PanelId::plugin(key("maps", "one"));
        let p2 = PanelId::plugin(key("maps", "two"));
        dock.drop_on_panel(
            p1.clone(),
            DockEdge::Left,
            &PanelId::Actors,
            super::super::dock_tree::DropZone::Bottom,
        );
        dock.dock_panel(PanelId::Assets, DockEdge::Bottom);
        dock.drop_on_panel(
            PanelId::Git,
            DockEdge::Bottom,
            &PanelId::Assets,
            super::super::dock_tree::DropZone::Right,
        );
        dock.detach_panel(p2.clone(), [400., 80., 480., 560.]);
        dock.set_region_size(DockEdge::Right, Some(320.));
        dock.set_region_size(DockEdge::Bottom, Some(260.));

        let layout = LayoutV2 {
            split: true,
            palette: Some(false),
            widths: CenterWidths {
                palette: Some(250.),
                split: Some(451.),
            },
            dock,
            ..Default::default()
        };
        let stored = serde_json::to_vec(&layout).unwrap();
        let restored: LayoutV2 = serde_json::from_slice(&stored).unwrap();
        assert_eq!(restored, layout);
        assert_eq!(
            serde_json::from_str::<LayoutV2>("{}").unwrap(),
            LayoutV2::default()
        );
    }

    #[test]
    fn v1_migration_preserves_flipped_sidebars_widths_trays_plugins_and_windows() {
        let p1 = key("maps", "one");
        let p2 = key("maps", "two");
        let legacy: v1::Layout = serde_json::from_value(json!({
            "flipped": true,
            "palette": false,
            "widths": {"left": 280.0, "right": -310.0, "split": 451.0},
            "tray": "Assets",
            "slot": "Right",
            "plugins": true,
            "selected": {"plugin": "maps", "name": "one"},
            "windows": [
                [{"Group": "Inspector"}, [125.0, 20.0, 320.0, 550.0]],
                [{"Panel": {"plugin": "maps", "name": "two"}}, [900.0, 80.0, 480.0, 560.0]]
            ]
        }))
        .unwrap();
        let migrated = v1::migrate(legacy, &[p1.clone(), p2.clone()]);
        assert_eq!(migrated.palette, Some(false));
        assert_eq!(migrated.widths.split, Some(451.));
        assert_eq!(migrated.dock.left.size, Some(280.));
        assert_eq!(migrated.dock.right.size, Some(310.));
        assert!(migrated.dock.is_floating(&PanelId::Inspector));
        assert!(migrated.dock.is_floating(&PanelId::plugin(p2)));
        assert_eq!(
            migrated.dock.location(&PanelId::Actors),
            super::super::PanelLocation::Docked {
                edge: DockEdge::Right,
                open: true,
                active: true,
            }
        );
        assert_eq!(
            migrated.dock.location(&PanelId::plugin(p1)),
            super::super::PanelLocation::Docked {
                edge: DockEdge::Right,
                open: true,
                active: true,
            }
        );
        assert_eq!(
            migrated.dock.location(&PanelId::Assets),
            super::super::PanelLocation::Docked {
                edge: DockEdge::Bottom,
                open: true,
                active: true,
            }
        );
    }

    #[test]
    fn missing_monitors_and_bad_dimensions_fall_back_while_dwm_borders_and_nearby_windows_fit() {
        let screen = Bounds::new(point(px(-1200.), px(50.)), size(px(1200.), px(740.)));
        assert!(fit([10., 100., 400., 350.], screen, 240.).is_none());
        assert!(fit([-100., 100., -2., 300.], screen, 240.).is_none());
        assert!(fit([-100., 100., f32::NAN, 300.], screen, 240.).is_none());
        // Slightly negative Windows DWM border offset still fits cleanly onto the screen.
        let dwm = Bounds::new(point(px(0.), px(0.)), size(px(1920.), px(1080.)));
        assert_eq!(
            fit([-7., 0., 500., 420.], dwm, 240.).unwrap(),
            Bounds::new(point(px(0.), px(0.)), size(px(500.), px(420.)))
        );
        assert_eq!(
            fit([-120., 700., 100., 9999.], screen, 420.).unwrap(),
            Bounds::new(point(px(-420.), px(50.)), size(px(420.), px(740.)))
        );
    }

    #[test]
    fn restored_dock_sizes_can_shrink_and_recover_without_losing_the_preference() {
        let mut dock = DockState::default();
        dock.set_region_size(DockEdge::Left, Some(450.));
        dock.hide_panel(&PanelId::Inspector);
        let narrow = dock.resolve(640., 600., true, false, &|_| true);
        assert_eq!(narrow.left_w, 270.);
        let wide = dock.resolve(1250., 600., true, false, &|_| true);
        assert_eq!(wide.left_w, 450.);
        assert_eq!(dock.left.size, Some(450.));
        // Ensure FloatingWindow default stays constructible.
        assert_eq!(FloatingWindow::default().home, Home::edge(DockEdge::Bottom));
    }
}
