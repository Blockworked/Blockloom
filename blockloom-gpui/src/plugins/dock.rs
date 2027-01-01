//! Host independent plugin panels inside any dock leaf or detached window.
use super::*;
use crate::{
    assets::{Assets, references},
    workspace::{PanelId, tool},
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
    pub(super) fn new_plugin_body(
        &self,
        mode: Mode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<Plugins> {
        let body = cx.new(|cx| {
            let mut panel = Plugins::new(self, dialog_width(window) - 44., window, cx);
            panel.mode = mode;
            panel
        });
        cx.subscribe_in(&body, window, |this, body, action: &Action, window, cx| {
            let is_manager = this.plugin_manager.as_ref() == Some(body);
            let is_host = this.plugin_views.values().any(|v| v == body);
            if !is_manager && !is_host {
                return;
            }
            let modal_is_manager = is_manager
                && this
                    .modal
                    .as_ref()
                    .is_some_and(|m| Some(m.view.entity_id()) == body.read(cx).dialog);
            match action {
                Action::Close if modal_is_manager => this.dismiss_dialog(window, cx),
                Action::Close => {}
                Action::FocusPanel(key) => {
                    if modal_is_manager {
                        this.dismiss_dialog(window, cx);
                    }
                    if key.title(&this.state).is_some() {
                        this.reveal_dock_panel(PanelId::plugin(key.clone()), window, cx);
                    }
                }
                Action::DockAt(key, edge) => {
                    if modal_is_manager {
                        this.dismiss_dialog(window, cx);
                    }
                    if key.title(&this.state).is_some() {
                        this.dock_panel_at(PanelId::plugin(key.clone()), *edge, window, cx);
                    }
                }
                Action::Detach(key) => {
                    if key.title(&this.state).is_some() {
                        this.detach_dock_panel(PanelId::plugin(key.clone()), window, cx);
                    }
                }
                Action::Return(key) => {
                    if modal_is_manager {
                        this.dismiss_dialog(window, cx);
                    }
                    this.redock_dock_panel(&PanelId::plugin(key.clone()), window, cx);
                }
                Action::ShowData => body.update(cx, |panel, cx| {
                    panel.load_data(&this.state, cx);
                    if panel.page == Page::Panels {
                        panel.load_panels(&this.state, cx);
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
        let width = dialog_width(window);
        let height = (f64::from(window.viewport_size().height) - 2. * frame::inset(window) - 132.)
            .clamp(200., 530.);
        let body = self.ensure_plugin_manager(window, cx);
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
        let locations = self.plugin_panel_locations();
        body.update(cx, |panel, cx| {
            panel.dialog = Some(id);
            panel.panel_locations = locations;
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
            panel.load_data(&self.state, cx);
            panel.load_panels(&self.state, cx);
            panel.refresh(cx);
        });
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
        if (!self.is_panel_host() && self.page != Page::Data)
            || self.review.is_some()
            // Keep the slider under the pointer while scene edits are in flight.
            || self.pending.values().any(|r| !matches!(r, Request::Panel(call) if call.is_scene()))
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
        // The slider consumes its arrow keys but should leave Undo and Save to Studio.
        self.records.focus.contains_focused(window, cx)
            && !self.records.focus.is_focused(window)
            && !self.scene_slider_focused(window, cx)
    }

    pub(crate) fn sync_dock(&mut self, state: &Value, cx: &mut Context<Self>) {
        if self.panels.playing && (state["running"] == true || state["paused"] == true) {
            return;
        }
        if self.is_panel_host() {
            self.load_data(state, cx);
        }
        self.load_panels(state, cx);
    }

    pub(super) fn resize_forms(&mut self, width: f64, cx: &mut Context<Self>) {
        if (self.records.width - width).abs() < 1. {
            return;
        }
        self.records.width = width;
        for entity in self.records.views().chain(self.panels.views()) {
            entity.update(cx, |view, cx| {
                view.width = if self
                    .panels
                    .solids
                    .values()
                    .any(|slot| slot.form() == Some(entity))
                {
                    super::solids::field_width(width)
                } else {
                    (width - 28.).max(180.)
                };
                cx.notify();
            });
        }
    }

    pub(super) fn retheme(&mut self, editor: &Editor, window: &mut Window, cx: &mut Context<Self>) {
        self.flush_graphs(cx);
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
        self.search = fresh.search;
        self.source = fresh.source;
        self.id = fresh.id;
        self.draft = fresh.draft;
        self.rebind_forms(cx);
        self.panels.graphs.clear();
        self.load_graphs(cx);
    }

    // Property controls subscribe to focus events in the window that first drew them.
    fn rebind_forms(&self, cx: &mut Context<Self>) {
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

    pub(super) fn panel_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let id = window.window_handle().window_id();
        if self.panel_window.replace(id).is_some_and(|old| old != id) {
            self.rebind_forms(cx);
        }
        let width = if self.leaf_width > 0. {
            self.leaf_width
        } else {
            (f64::from(window.viewport_size().width) - 2. * frame::inset(window)).max(240.)
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(self.kit.c("panel"))
            .px_2()
            .py_1()
            .overflow_hidden()
            .child(self.panel_content(width, window, cx))
    }

    fn panel_content(&mut self, width: f64, window: &mut Window, cx: &mut Context<Self>) -> Div {
        if width < 500. {
            self.assets = None;
        }
        let available = self.form_width(width).max(200.);
        let column = paired_width(available, self.panels.definitions.get(self.panels.selected));
        self.resize_forms(column.map_or(available - 16., |w| w + 16.).max(200.), cx);
        self.scene_slider(column.unwrap_or(available), window, cx);
        let kit = &self.kit;
        let mut body = div().w_full().flex().flex_col().gap_1();
        if !self.error.is_empty() {
            body = body.child(div().text_color(kit.c("danger")).child(self.error.clone()));
        }
        if !self.message.is_empty() {
            body = body.child(self.note(self.message.clone(), false));
        }
        if self.only_proposals() {
            body = self.panels_view(body, column, cx);
        } else {
            body = body.child(self.note("Applying plugin changes…", false));
        }
        let scale = self.panels.scroll_scale();
        let scroll = self.panels.scroll();
        if let Some(anchor) = self.panels.take_reveal() {
            anchor.scroll_to(window, cx);
            // The anchor moves on the next frame, which nothing else may ask for.
            window.request_animation_frame();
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
                        .tracked_list_scroll(window, cx, scale, Some(scroll))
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
