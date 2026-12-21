//! One live host per opened panel. Its forms, picker and requests travel together.
use super::*;
use crate::workspace::DockItem;

#[derive(
    Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub(crate) struct PanelKey {
    plugin: String,
    name: String,
}

impl PanelKey {
    pub(super) fn of(def: &Value) -> Self {
        Self {
            plugin: text(&def["plugin"]).into(),
            name: text(&def["panel"]["name"]).into(),
        }
    }

    pub(super) fn matches(&self, def: &Value) -> bool {
        def["plugin"] == self.plugin && def["panel"]["name"] == self.name
    }

    pub(super) fn uses_resource(&self, state: &Value, name: &str) -> bool {
        let Some((owner, resource)) = name.split_once('/') else {
            return false;
        };
        self.plugin == owner
            && rows(&state["plugins"]["panels"])
                .iter()
                .find(|p| self.matches(p))
                .is_some_and(|def| {
                    rows(&def["panel"]["items"])
                        .iter()
                        .any(|item| item["resource"] == resource)
                })
    }

    pub(crate) fn title<'a>(&self, state: &'a Value) -> Option<&'a str> {
        let def = rows(&state["plugins"]["panels"])
            .iter()
            .find(|p| self.matches(p))?;
        def["panel"]["title"].as_str()
    }
}

impl Plugins {
    pub(crate) fn set_detached(&mut self, detached: bool) {
        self.detached = detached;
        self.embedded_width = None;
    }

    pub(crate) fn awaiting(&self, token: u64) -> bool {
        self.pending.contains_key(&token)
    }

    pub(crate) fn selected_key(&self) -> Option<PanelKey> {
        self.panels
            .definitions
            .get(self.panels.selected)
            .map(PanelKey::of)
    }

    pub(crate) fn select_key(&mut self, key: &PanelKey, cx: &mut Context<Self>) {
        if let Some(index) = self.panels.definitions.iter().position(|p| key.matches(p)) {
            self.panels.selected = index;
            cx.notify();
        }
    }
}

impl Editor {
    // Check sibling panels too. A command sees only saved project resources.
    pub(super) fn panel_args(
        &self,
        source: &Entity<Plugins>,
        token: u64,
        args: &Value,
        cx: &App,
    ) -> Result<Value, String> {
        let mut args = args.clone();
        let Some(request) = source.read(cx).pending.get(&token) else {
            return Err("Plugin request expired. Try again.".into());
        };
        if !request.current(&self.state) {
            return Err("Plugin data changed. Refresh and try again.".into());
        }
        if let Request::Panel(call) = request {
            let name = call.name();
            let Some((plugin, _)) = name.split_once('/') else {
                return Ok(args);
            };
            for other in self
                .plugin_views
                .values()
                .chain(self.plugin_dock.iter())
                .chain(self.parked_plugins.iter())
                .chain(self.modal.as_ref().and_then(|m| m.plugin_manager()))
                .filter(|panel| *panel != source)
            {
                let panel = other.read(cx);
                if let Some(record) = panel.records.unsaved_record(plugin, cx) {
                    return Err(format!("Save {record} before running this command."));
                }
                if !call.is_edit()
                    && args["args"]["text"] == ""
                    && let Some(draft) = panel.panels.draft_of(plugin, &name)
                {
                    args["args"]["text"] = draft.into();
                }
            }
        }
        Ok(args)
    }

    pub(crate) fn available_panel(&self) -> Option<&Value> {
        let out = self.floating_panels();
        rows(&self.state["plugins"]["panels"])
            .iter()
            .find(|def| !out.iter().any(|k| k.matches(def)))
    }

    pub(crate) fn panel_host(
        &mut self,
        key: &PanelKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<Plugins> {
        if let Some(view) = self.plugin_views.get(key) {
            return view.clone();
        }
        let view = self.new_plugin_body(window, cx);
        view.update(cx, |panel, cx| {
            panel.page = Page::Panels;
            panel.solo = Some(key.clone());
            panel.sync_dock(&self.state, cx);
        });
        self.plugin_views.insert(key.clone(), view.clone());
        view
    }

    pub(crate) fn refresh_plugin_views(&mut self, cx: &mut Context<Self>) {
        for key in self
            .plugin_views
            .keys()
            .filter(|k| k.title(&self.state).is_none())
            .cloned()
            .collect::<Vec<_>>()
        {
            self.close_tool(&DockItem::Panel(key.clone()), cx);
            self.plugin_views.remove(&key);
        }
        for panel in self.plugin_dock.iter().chain(self.plugin_views.values()) {
            panel.update(cx, |p, cx| p.sync_dock(&self.state, cx));
        }
    }

    pub(super) fn sync_panel_hosts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for panel in self.plugin_views.values() {
            if panel.read(cx).kit.dark != self.kit.dark {
                panel.update(cx, |p, cx| {
                    p.retheme(self, window, cx);
                    p.sync_dock(&self.state, cx);
                });
            }
        }
        let Some(group) = self.plugin_dock.clone().or_else(|| {
            self.modal
                .as_ref()
                .and_then(|m| m.plugin_manager())
                .filter(|p| p.read(cx).page == Page::Panels)
                .cloned()
        }) else {
            return;
        };
        let panel = group.read(cx);
        let floating = self.floating_panels();
        let available = |p: &&Value| !floating.iter().any(|k| k.matches(p));
        let defs = &panel.panels.definitions;
        let key = defs
            .get(panel.panels.selected)
            .filter(available)
            .or_else(|| defs.iter().find(available))
            .map(PanelKey::of);
        let embedded = panel.dialog.map(|_| panel.dialog_width - 28.);
        let slot = panel.slot;
        let detached = panel.detached;
        let active = key.as_ref().map(|k| self.panel_host(k, window, cx));
        if let Some(view) = &active
            && (view.read(cx).slot != slot
                || view.read(cx).detached != detached
                || view.read(cx).embedded_width != embedded)
        {
            view.update(cx, |p, cx| {
                p.embedded_width = embedded;
                p.slot = slot;
                p.detached = detached;
                cx.notify();
            });
        }
        let panel = group.read(cx);
        if panel.floating != floating
            || panel.active_view != active
            || (key.is_some() && panel.selected_key() != key)
        {
            group.update(cx, |p, cx| {
                if let Some(key) = &key {
                    p.select_key(key, cx);
                }
                p.floating = floating;
                p.active_view = active;
                cx.notify();
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::PanelKey;
    use serde_json::json;

    #[test]
    fn saved_panel_survives_label_and_order_changes_but_never_changes_owner() {
        let key = PanelKey::of(&json!({"plugin":"maps","panel":{"name":"tools","title":"Tools"}}));
        let mut state = json!({"plugins":{"panels":[
            {"plugin":"audio","panel":{"name":"tools","title":"Tools"}},
            {"plugin":"maps","panel":{"name":"create","title":"Tools"}},
            {"plugin":"maps","panel":{"name":"tools","title":"Map tools"}}
        ]}});
        assert_eq!(key.title(&state), Some("Map tools"));
        state["plugins"]["panels"].as_array_mut().unwrap().pop();
        assert_eq!(key.title(&state), None);
    }
}
