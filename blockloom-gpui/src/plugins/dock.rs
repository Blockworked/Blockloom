//! Move the same forms between the plugin manager and the bottom workspace tray.
use super::*;
use crate::{
    assets::{Assets, references},
    run_log,
    workspace::{DockItem, PLUGIN_WIDTH, Pane, Slot, handle, tool},
};
use blockstitch_gpui::list_scroll::ListScroll;

// Reserve room for the tray and panel insets, and the gap between columns.
fn paired_width(width: f64, panel: Option<&Value>) -> Option<f64> {
    let panel = panel?;
    let count = rows(&panel["panel"]["items"])
        .iter()
        .filter(|item| matches!(text(&item["kind"]), "command" | "resource"))
        .count();
    (width >= 820. && count >= 2).then(|| ((width - 44.) / 2.).floor())
}

fn dialog_width(window: &Window) -> f64 {
    (f64::from(window.viewport_size().width) - 2. * frame::inset(window) - 32.).clamp(420., 700.)
}

impl Editor {
    pub(crate) fn has_plugin_panels(&self) -> bool {
        self.plugin_dock.is_some() || !rows(&self.state["plugins"]["panels"]).is_empty()
    }

    fn plugin_body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<Plugins> {
        if let Some(body) = self
            .plugin_dock
            .take()
            .or_else(|| self.parked_plugins.take())
        {
            return body;
        }
        self.new_plugin_body(window, cx)
    }

    pub(super) fn new_plugin_body(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<Plugins> {
        let body = cx.new(|cx| Plugins::new(self, dialog_width(window) - 44., window, cx));
        cx.subscribe_in(&body, window, |this, body, action: &Action, window, cx| {
            let docked = this.plugin_dock.as_ref() == Some(body);
            if !docked
                && !this.plugin_views.values().any(|v| v == body)
                && !this
                    .modal
                    .as_ref()
                    .is_some_and(|m| Some(m.view.entity_id()) == body.read(cx).dialog)
            {
                return;
            }
            match action {
                Action::Close if docked => this.toggle_plugin_dock(window, cx),
                Action::Close => this.dismiss_dialog(window, cx),
                Action::Dock => {
                    this.dismiss_dialog(window, cx);
                    this.mount_plugin_dock(body.clone(), window, cx);
                }
                Action::Move(slot) => this.set_plugin_slot(*slot, cx),
                Action::Detach(key) => {
                    if key.title(&this.state).is_some() {
                        this.panel_host(key, window, cx);
                        this.open_tool(DockItem::Panel(key.clone()), None, cx);
                    }
                }
                Action::Return(key) => {
                    this.dismiss_dialog(window, cx);
                    this.dock_panel(key, cx);
                }
                Action::Select => cx.notify(),
                Action::Undock => this.open_plugins(window, cx),
                Action::ShowData => body.update(cx, |panel, cx| {
                    panel.load_data(&this.state, cx);
                    if panel.page == Page::Panels {
                        panel.load_panels(&this.state, cx);
                        cx.emit(Action::Select);
                    }
                }),
                Action::Request(name, args) => {
                    let Some(token) = args["_plugins"].as_u64() else {
                        return;
                    };
                    match this.panel_args(body, token, args, cx) {
                        Ok(args) => this.request(name, args, cx),
                        Err(error) => {
                            body.update(cx, |panel, cx| panel.receive(token, Err(error), cx))
                        }
                    }
                }
            }
        })
        .detach();
        body
    }

    pub(crate) fn open_plugins(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal.is_some() || self.state["project"].is_null() {
            return;
        }
        self.dock_plugins(cx);
        let width = dialog_width(window);
        let height = (f64::from(window.viewport_size().height) - 2. * frame::inset(window) - 132.)
            .clamp(200., 530.);
        let body = self.plugin_body(window, cx);
        let dialog = Dialog {
            title: "Plugins".into(),
            width,
            show_close: false,
            content_height: height,
            buttons: vec![],
        };
        let view = cx
            .new(|cx| StitchDialog::new(self.kit.clone(), dialog, body.clone().into(), window, cx));
        let id = view.entity_id();
        self.show_dialog(view, Content::Plugins(body.clone()), window, cx);
        body.update(cx, |panel, cx| {
            panel.dialog = Some(id);
            panel.runtime_error.clear();
            let content_width = width - 44.;
            panel.dialog_width = content_width;
            panel.resize_forms(panel.form_width(content_width), cx);
            for (field, inset) in [
                (&panel.search, 110.),
                (&panel.id, 8.),
                (&panel.source, 110.),
                (&panel.draft.name, 8.),
                (&panel.draft.id, 8.),
                (&panel.draft.parent, 110.),
            ] {
                field.update(cx, |field, cx| {
                    field.size = Some((content_width - inset, 34.));
                    cx.notify();
                });
            }
            panel.refresh(cx);
        });
    }

    pub(crate) fn toggle_plugin_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal.is_some() || self.state["project"].is_null() {
            return;
        }
        if let Some(body) = &self.plugin_dock {
            if body.read(cx).applying() {
                return;
            }
            self.dock_plugins(cx);
            self.parked_plugins = self.plugin_dock.take();
            if self.workspace.game_shown()
                && let Some(game) = &self.game
            {
                game.read(cx).focus.clone().focus(window, cx);
            } else {
                self.focus.focus(window, cx);
            }
            cx.notify();
        } else if self.has_plugin_panels() {
            if self.available_panel().is_none() {
                self.open_plugins(window, cx);
                if let Some(manager) = self.modal.as_ref().and_then(|m| m.plugin_manager()) {
                    manager.update(cx, |p, cx| {
                        p.page = Page::Panels;
                        p.load_panels(&self.state, cx);
                    });
                }
                return;
            }
            let body = self.plugin_body(window, cx);
            self.mount_plugin_dock(body, window, cx);
        }
    }

    fn mount_plugin_dock(
        &mut self,
        body: Entity<Plugins>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let width = f64::from(window.viewport_size().width) - 2. * frame::inset(window);
        if self.workspace.plugin_slot.fits(width) == Slot::Tray {
            self.clear_tray();
        }
        body.update(cx, |panel, cx| {
            panel.dialog = None;
            panel.page = Page::Panels;
            panel.sync_dock(&self.state, cx);
        });
        self.plugin_dock = Some(body);
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub(crate) fn sync_plugin_tray(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.return_panel(window, cx);
        if self.plugin_dock.is_some() && self.available_panel().is_none() {
            self.dock_plugins(cx);
            self.parked_plugins = self.plugin_dock.take();
        }
        let width = f64::from(window.viewport_size().width) - 2. * frame::inset(window);
        let slot = if self.plugins_detached() || self.plugin_dock.is_none() {
            Slot::Tray
        } else {
            self.workspace.plugin_slot.fits(width)
        };
        self.workspace.sync_slot(slot);
        if let Some(panel) = &self.plugin_dock
            && panel.read(cx).slot != slot
        {
            panel.update(cx, |panel, cx| {
                panel.slot = slot;
                cx.notify();
            });
        }
        // The other trays share this slot. Park drafts and keep reply routing alive.
        if slot == Slot::Tray
            && !self.plugins_detached()
            && self.plugin_dock.is_some()
            && (self.assets.is_some()
                || self.run_log.is_some()
                || self.profiler.is_some()
                || self.problems.is_some())
        {
            if self
                .plugin_dock
                .as_ref()
                .is_some_and(|p| p.read(cx).editing(window, cx))
            {
                self.focus.focus(window, cx);
            }
            self.dock_plugins(cx);
            self.parked_plugins = self.plugin_dock.take();
        }
        if let Some(panel) = self.plugin_dock.as_ref().or(self.parked_plugins.as_ref())
            && panel.read(cx).kit.dark != self.kit.dark
        {
            panel.update(cx, |panel, cx| {
                panel.retheme(self, window, cx);
                panel.sync_dock(&self.state, cx);
            });
        }
        self.sync_panel_hosts(window, cx);
    }
}

fn has_asset(field: &Value) -> bool {
    field["type"] == "asset"
        || ["item", "inner"]
            .iter()
            .any(|key| field.get(key).is_some_and(has_asset))
        || ["fields", "variants"]
            .iter()
            .any(|key| rows(&field[*key]).iter().any(has_asset))
}

impl Plugins {
    pub(super) fn assets_button(&self, cx: &Context<Self>) -> Option<Stateful<Div>> {
        if (self.solo.is_none() && self.page != Page::Data)
            || self.review.is_some()
            || !self.pending.is_empty()
            || (self.assets.is_none()
                && !self
                    .records
                    .views()
                    .chain(self.panels.views())
                    .any(|view| view.read(cx).form.fields.iter().any(has_asset)))
        {
            return None;
        }
        Some(
            tool(&self.kit, "Assets", "folder", self.assets.is_some(), true).on_click(cx.listener(
                |this, _, window, cx| {
                    if this.assets.take().is_none() {
                        this.assets = Some(cx.new(|cx| {
                            Assets::references(this.kit.clone(), this.folder.clone(), window, cx)
                        }));
                    }
                    cx.notify();
                },
            )),
        )
    }

    pub(super) fn form_width(&self, full: f64) -> f64 {
        if self.assets.is_some() {
            full - references::WIDTH - 8.
        } else {
            full
        }
    }

    pub(super) fn with_assets(&self, content: Stateful<Div>) -> Div {
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .gap(px(8.))
            .children(self.assets.clone())
            .child(content.min_w_0().h_full())
    }

    pub(crate) fn editing(&self, window: &Window, cx: &App) -> bool {
        (self.records.focus.contains_focused(window, cx) && !self.records.focus.is_focused(window))
            || self
                .active_view
                .as_ref()
                .is_some_and(|view| view.read(cx).editing(window, cx))
    }

    pub(crate) fn sync_dock(&mut self, state: &Value, cx: &mut Context<Self>) {
        if self.panels.playing && (state["running"] == true || state["paused"] == true) {
            return;
        }
        if self.solo.is_some() {
            self.load_data(state, cx);
        }
        self.load_panels(state, cx);
    }

    pub(super) fn resize_forms(&mut self, width: f64, cx: &mut Context<Self>) {
        if self.records.width == width {
            return;
        }
        self.records.width = width;
        for entity in self.records.views().chain(self.panels.views()) {
            entity.update(cx, |view, cx| {
                view.width = width - 28.;
                cx.notify();
            });
        }
    }

    pub(super) fn retheme(&mut self, editor: &Editor, window: &mut Window, cx: &mut Context<Self>) {
        let mut fresh = Self::new(editor, dialog_width(window) - 44., window, cx);
        for (old, new) in [
            (&self.search, &fresh.search),
            (&self.source, &fresh.source),
            (&self.id, &fresh.id),
            (&self.draft.name, &fresh.draft.name),
            (&self.draft.id, &fresh.draft.id),
            (&self.draft.parent, &fresh.draft.parent),
        ] {
            let value = old.read(cx).text().unwrap_or_default();
            new.update(cx, |field, cx| field.set_text(&value, cx));
        }
        fresh.draft.template = self.draft.template;
        self.kit = fresh.kit;
        self.picker = fresh.picker;
        self.assets = None;
        self.source = fresh.source;
        self.id = fresh.id;
        self.draft = fresh.draft;
        for entity in self.records.views().chain(self.panels.views()) {
            entity.update(cx, |view, cx| {
                *view = picker::form(
                    &self.picker,
                    self.kit.clone(),
                    view.form.clone(),
                    view.width,
                );
                cx.notify();
            });
        }
    }

    pub(super) fn dock_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let full = f64::from(window.viewport_size().width) - 2. * frame::inset(window);
        let side = !self.detached && self.slot != Slot::Tray;
        let width = if side { PLUGIN_WIDTH } else { full };
        if self.solo.is_some() {
            return self.panel_content(self.embedded_width.unwrap_or(width), window, cx);
        }
        let kit = &self.kit;
        let mut tabs = div()
            .id("plugin-tabs")
            .flex_1()
            .min_w_0()
            .flex()
            .gap_1()
            .overflow_x_scroll();
        for (i, panel) in self.panels.definitions.iter().enumerate() {
            if self.floating.iter().any(|key| key.matches(panel)) {
                continue;
            }
            let title = text(&panel["panel"]["title"]).to_owned();
            let owner = text(&panel["plugin"]).to_owned();
            tabs = tabs.child(
                handle(
                    crate::workspace::tab(kit, ("plugin-tab", i), i == self.panels.selected),
                    Pane::Plugins,
                    kit,
                )
                .aria_label(format!("{title}, {owner}"))
                .h(px(32.))
                .child(title)
                .when(width >= 600., |s| {
                    s.child(
                        div()
                            .font_weight(FontWeight::NORMAL)
                            .text_color(kit.c("textDim"))
                            .child(owner),
                    )
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.panels.selected = i;
                    cx.emit(Action::Select);
                    this.error.clear();
                    this.message.clear();
                    cx.notify();
                })),
            );
        }
        let bar = div()
            .flex()
            .items_center()
            .h(px(36.))
            .flex_none()
            .gap_1()
            .child(tabs)
            .when_some(
                self.selected_key().filter(|_| self.active_view.is_some()),
                |bar, key| {
                    bar.child(
                        tool(kit, "Detach selected panel", "external-link", false, false).on_click(
                            cx.listener(move |_, _, _, cx| cx.emit(Action::Detach(key.clone()))),
                        ),
                    )
                },
            )
            .when(
                !self.detached && Slot::Left.fits(full) != Slot::Tray,
                |mut bar| {
                    for (slot, title, icon) in [
                        (Slot::Left, "Move to left sidebar", "arrow-left"),
                        (Slot::Tray, "Move to bottom tray", "chevron-down"),
                        (Slot::Right, "Move to right sidebar", "arrow-right"),
                    ] {
                        if self.slot != slot {
                            bar = bar.child(tool(kit, title, icon, false, false).on_click(
                                cx.listener(move |_, _, _, cx| cx.emit(Action::Move(slot))),
                            ));
                        }
                    }
                    bar
                },
            )
            .child(
                tool(kit, "Manage plugins", "puzzle", false, false)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Action::Undock))),
            )
            .child(
                tool(kit, "Close plugin panels", "x", false, false)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Action::Close))),
            );
        div()
            .relative()
            .when(self.detached || side, |s| s.h_full())
            .when(!self.detached && !side, |s| {
                s.h(px(run_log::height(window) as f32))
            })
            .w_full()
            .flex_none()
            .bg(kit.c("panel"))
            .border_t_1()
            .border_color(kit.c("border"))
            .flex()
            .flex_col()
            .px_2()
            .pb_1()
            .text_size(px(13.))
            .overflow_hidden()
            .child(bar)
            .children(self.active_view.clone())
    }

    fn panel_content(&mut self, width: f64, window: &mut Window, cx: &mut Context<Self>) -> Div {
        if width < 500. {
            self.assets = None;
        }
        let available = self.form_width(width);
        let column = paired_width(available, self.panels.definitions.get(self.panels.selected));
        self.resize_forms(column.map_or(available - 16., |w| w + 16.).max(240.), cx);
        let kit = &self.kit;
        let mut body = div().w_full().flex().flex_col().gap_1();
        if !self.error.is_empty() {
            body = body.child(div().text_color(kit.c("danger")).child(self.error.clone()));
        }
        if !self.message.is_empty() {
            body = body.child(self.note(self.message.clone(), false));
        }
        if self.pending.is_empty() {
            body = self.panels_view(body, column, cx);
        } else {
            body = body.child(self.note("Applying plugin changes…", false));
        }
        div()
            .relative()
            .track_focus(&self.records.focus)
            .w_full()
            .min_h_0()
            .flex_1()
            .flex()
            .flex_col()
            .overflow_hidden()
            .text_size(px(13.))
            .when(width >= 500., |d| d.children(self.assets_button(cx)))
            .child(
                self.with_assets(
                    div()
                        .id(("docked-panel", self.panels.selected))
                        .min_h_0()
                        .flex_1()
                        .list_scroll_y(window, cx)
                        .child(body),
                ),
            )
            .child(self.picker.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::{has_asset, paired_width};
    use serde_json::json;

    #[test]
    fn asset_browser_finds_references_inside_nested_form_types() {
        let field = json!({"type":"enum","variants":[{"name":"Plain"},{"name":"List",
            "inner":{"type":"list","item":{"type":"struct","fields":[
                {"type":"optional","inner":{"type":"asset","kind":"image"}}
            ]}}
        }]});
        assert!(has_asset(&field));
        assert!(!has_asset(&json!({"type":"choice","options":["asset"]})));
        assert!(!has_asset(
            &json!({"type":"text","default":{"type":"asset"}})
        ));
    }

    #[test]
    fn dock_pairs_controls_only_when_both_fit_and_keeps_text_full_width() {
        let mut panel = json!({"panel":{"items":[{"kind":"text"},{"kind":"resource"}]}});
        assert_eq!(paired_width(1280., Some(&panel)), None);
        panel["panel"]["items"]
            .as_array_mut()
            .unwrap()
            .push(json!({"kind":"command"}));
        assert_eq!(paired_width(740., Some(&panel)), None);
        for width in [820., 1120., 1275.5, 2000.] {
            let w = paired_width(width, Some(&panel)).unwrap();
            assert!(w >= 380.);
            assert!(2. * w + 40. <= width);
        }
        assert_eq!(paired_width(1450., None), None);
    }
}
