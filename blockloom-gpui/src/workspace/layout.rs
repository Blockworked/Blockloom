//! Local workspace preferences. Never write window state into the game project.
use super::*;
use crate::plugins::PanelKey;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{path::PathBuf, time::Duration};

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Widths {
    pub(super) left: Option<f64>,
    pub(super) right: Option<f64>,
    pub(super) palette: Option<f64>,
    pub(super) split: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
enum Tray {
    Assets,
    Log,
    Profiler,
    Problems,
    Git,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Layout {
    tab: Tab,
    split: bool,
    actors: Option<bool>,
    inspector: Option<bool>,
    palette: Option<bool>,
    flipped: bool,
    widths: Widths,
    tray: Option<Tray>,
    plugins: bool,
    slot: Slot,
    selected: Option<PanelKey>,
    windows: Vec<(DockItem, [f32; 4])>,
}

fn layout_path(project: &str) -> PathBuf {
    let key = Sha256::digest(project.as_bytes());
    blockloom_core::project::data_dir()
        .join("layouts/v1")
        .join(format!("{key:x}.json"))
}

#[derive(Default)]
pub(super) struct Session {
    pub(super) widths: Widths,
    path: Option<PathBuf>,
    last: Layout,
    restore: Vec<(DockItem, [f32; 4])>,
    save: Option<Task<()>>,
}

impl Session {
    fn flush(&mut self) {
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

fn fit(rect: [f32; 4], screen: Bounds<Pixels>, min: f32) -> Option<Bounds<Pixels>> {
    let [x, y, w, h] = rect;
    let (left, top) = (f32::from(screen.origin.x), f32::from(screen.origin.y));
    let (width, height) = (f32::from(screen.size.width), f32::from(screen.size.height));
    if !rect.iter().all(|v| v.is_finite())
        || w <= 0.
        || h <= 0.
        || x < left
        || y < top
        || x >= left + width
        || y >= top + height
        || width < min
        || height < 260.
    {
        return None;
    }
    let w = w.clamp(min, width);
    let h = h.clamp(260., height);
    Some(Bounds::new(
        point(px(x.min(left + width - w)), px(y.min(top + height - h))),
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

// Read the user's preference before responsive layout clamps it to the current viewport.
fn preferred(width: &SidebarWidth, restored: Option<f64>) -> Option<f64> {
    let value = width.width(0., -100000., 100000.);
    if value == 0. { restored } else { Some(value) }
}

// The shared splitter resets its drag preference on double click. Clear the saved fallback too.
pub(super) fn reset_width(
    cx: &Context<Editor>,
    field: fn(&mut Widths) -> &mut Option<f64>,
) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
    cx.listener(move |this, event: &MouseDownEvent, _, _| {
        if event.button == MouseButton::Left && event.click_count == 2 {
            *field(&mut this.workspace.layout.widths) = None;
        }
    })
}

impl Editor {
    pub(crate) fn restore_layout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.workspace.layout.path.is_some() {
            return;
        }
        let Some(project) = self.state["project_path"]
            .as_str()
            .filter(|path| !path.is_empty())
        else {
            return;
        };
        let path = layout_path(project);
        let layout: Layout = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        let ws = &mut self.workspace;
        ws.layout.path = Some(path);
        ws.layout.last = layout.clone();
        ws.layout.restore = layout.windows;
        ws.layout.widths = layout.widths;
        ws.actors = layout.actors;
        ws.inspector = layout.inspector;
        ws.palette = layout.palette;
        ws.dock.flipped = layout.flipped;
        ws.plugin_slot = layout.slot;
        let runtime = self.state["runtime_available"] == true;
        ws.split = layout.split && runtime;
        if (layout.tab != Tab::Code || ws.split) && (layout.tab != Tab::Game || runtime) {
            self.show_tab(layout.tab, window, cx);
        }
        if layout.plugins && self.has_plugin_panels() {
            self.toggle_plugin_dock(window, cx);
            if let (Some(group), Some(key)) = (&self.plugin_dock, layout.selected.as_ref()) {
                group.update(cx, |p, cx| p.select_key(key, cx));
            }
        }
        match layout.tray {
            Some(Tray::Assets) => self.toggle_assets(window, cx),
            Some(Tray::Log) => self.toggle_log(window, cx),
            Some(Tray::Profiler) => self.toggle_profiler(window, cx),
            Some(Tray::Problems) => self.toggle_problems(window, cx),
            Some(Tray::Git) => self.open_problems(true, window, cx),
            None => {}
        }
    }

    pub(crate) fn restore_windows(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let windows = std::mem::take(&mut self.workspace.layout.restore);
        if windows.is_empty() {
            return;
        }
        for (tool, bounds) in windows {
            if let DockItem::Panel(key) = &tool {
                if key.title(&self.state).is_none() {
                    continue;
                }
                self.panel_host(key, window, cx);
            }
            self.open_tool(tool, Some(bounds), cx);
        }
    }

    pub(crate) fn save_layout(&mut self, cx: &mut Context<Self>) {
        let ws = &mut self.workspace;
        if ws.layout.path.is_none() {
            return;
        }
        let widths = ws.layout.widths;
        let mut windows: Vec<_> = ws
            .dock
            .windows
            .iter()
            .map(|(tool, entry)| {
                let b = entry.bounds;
                (
                    tool.clone(),
                    [
                        b.origin.x.into(),
                        b.origin.y.into(),
                        b.size.width.into(),
                        b.size.height.into(),
                    ],
                )
            })
            .collect();
        windows.sort_by(|a, b| a.0.cmp(&b.0));
        let manager = self.modal.as_ref().and_then(|m| m.plugin_manager());
        let layout = Layout {
            tab: ws.tab,
            split: ws.split,
            actors: ws.actors,
            inspector: ws.inspector,
            palette: ws.palette,
            flipped: ws.dock.flipped,
            widths: Widths {
                left: preferred(&self.actor_width, widths.left),
                right: preferred(&ws.dock.right_width, widths.right),
                palette: preferred(&self.palette_width, widths.palette),
                split: preferred(&ws.split_width, widths.split),
            },
            tray: if self.assets.is_some() {
                Some(Tray::Assets)
            } else if self.run_log.is_some() {
                Some(Tray::Log)
            } else if self.problems.as_ref().is_some_and(|p| p.read(cx).git) {
                Some(Tray::Git)
            } else if self.problems.is_some() {
                Some(Tray::Problems)
            } else if self.profiler.is_some() {
                Some(Tray::Profiler)
            } else {
                None
            },
            plugins: self.plugin_dock.is_some() || (manager.is_some() && ws.layout.last.plugins),
            slot: ws.plugin_slot,
            selected: self
                .plugin_dock
                .as_ref()
                .or(manager)
                .and_then(|p| p.read(cx).selected_key()),
            windows,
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

    pub(super) fn reset_layout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reset_dock(cx);
        self.workspace.layout.widths = Default::default();
        self.workspace.layout.restore.clear();
        self.clear_tray();
        if self.plugin_dock.is_some() {
            self.parked_plugins = self.plugin_dock.take();
        }
        self.show_tab(Tab::Code, window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{
        DockItem, Layout, Pane, Panels, SidebarWidth, Slot, Tray, Widths, Workspace, fit, preferred,
    };
    use gpui::{Bounds, point, px, size};
    use serde_json::json;

    #[test]
    fn layout_round_trip_keeps_distinct_plugin_windows_and_auto_sidebar_settings() {
        let layout = Layout {
            flipped: true,
            palette: Some(false),
            widths: Widths {
                right: Some(-297.),
                split: Some(451.),
                ..Default::default()
            },
            tray: Some(Tray::Assets),
            slot: Slot::Right,
            plugins: true,
            windows: vec![
                (DockItem::Group(Pane::Inspector), [125., 20., 320., 550.]),
                (
                    DockItem::Panel(
                        serde_json::from_value(json!({"plugin":"maps","name":"one"})).unwrap(),
                    ),
                    [400., 80., 480., 560.],
                ),
                (
                    DockItem::Panel(
                        serde_json::from_value(json!({"plugin":"maps","name":"two"})).unwrap(),
                    ),
                    [900., 80., 480., 560.],
                ),
            ],
            ..Default::default()
        };
        let stored = serde_json::to_vec(&layout).unwrap();
        let restored: Layout = serde_json::from_slice(&stored).unwrap();
        assert_eq!(restored, layout);
        assert_eq!(restored.actors, None);
        assert_eq!(
            serde_json::from_str::<Layout>("{}").unwrap(),
            Layout::default()
        );
    }

    #[test]
    fn missing_monitors_and_bad_dimensions_fall_back_and_nearby_windows_fit() {
        let screen = Bounds::new(point(px(-1200.), px(50.)), size(px(1200.), px(740.)));
        assert!(fit([10., 100., 400., 350.], screen, 240.).is_none());
        assert!(fit([-100., 100., -2., 300.], screen, 240.).is_none());
        assert!(fit([-100., 100., f32::NAN, 300.], screen, 240.).is_none());
        assert_eq!(
            fit([-50., 700., 100., 9999.], screen, 420.).unwrap(),
            Bounds::new(point(px(-420.), px(50.)), size(px(420.), px(740.)))
        );
    }

    #[test]
    fn restored_widths_can_shrink_and_recover_without_losing_the_preference() {
        let mut ws = Workspace::default();
        ws.layout.widths.left = Some(450.);
        ws.inspector = Some(false);
        ws.actors = Some(true);
        let width = SidebarWidth::default();
        assert_eq!(Panels::new(640., &ws, &width, &width).actors, 270.);
        assert_eq!(Panels::new(1250., &ws, &width, &width).actors, 450.);
        assert_eq!(preferred(&width, ws.layout.widths.left), Some(450.));
    }
}
