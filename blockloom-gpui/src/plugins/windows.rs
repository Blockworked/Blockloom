//! One live host per declared plugin panel. Its forms, picker and requests travel together.
use super::*;
use crate::workspace::PanelId;

#[derive(
    Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub(crate) struct PanelKey {
    plugin: String,
    name: String,
}

impl PanelKey {
    pub(crate) fn of(def: &Value) -> Self {
        Self {
            plugin: text(&def["plugin"]).into(),
            name: text(&def["panel"]["name"]).into(),
        }
    }

    pub(crate) fn declared(state: &Value) -> Vec<Self> {
        rows(&state["plugins"]["panels"])
            .iter()
            .map(Self::of)
            .collect()
    }

    pub(crate) fn matches(&self, def: &Value) -> bool {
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
    pub(crate) fn awaiting(&self, token: u64) -> bool {
        self.pending.contains_key(&token)
    }
}

impl Editor {
    // Flush graphs across all hosts and check sibling panels in deterministic key order.
    pub(super) fn panel_args(
        &mut self,
        source: &Entity<Plugins>,
        token: u64,
        args: &Value,
        cx: &mut Context<Self>,
    ) -> Result<Value, String> {
        let mut keys: Vec<PanelKey> = self.plugin_views.keys().cloned().collect();
        keys.sort();
        for key in &keys {
            if let Some(host) = self.plugin_views.get(key) {
                host.update(cx, |panel, cx| panel.flush_graphs(cx));
            }
        }
        if let Some(manager) = &self.plugin_manager {
            manager.update(cx, |panel, cx| panel.flush_graphs(cx));
        }

        let mut args = args.clone();
        let Some(request) = source.read(cx).pending.get(&token) else {
            return Err("Plugin request expired: try again.".into());
        };
        if !request.current(&self.state) {
            return Err("Plugin data changed: refresh and try again.".into());
        }
        if let Request::Panel(call) = request {
            let name = call.name();
            let Some((plugin, _)) = name.split_once('/') else {
                return Ok(args);
            };
            let mut siblings: Vec<(String, Entity<Plugins>)> = Vec::new();
            for key in &keys {
                if let Some(host) = self.plugin_views.get(key)
                    && host != source
                {
                    let label = key
                        .title(&self.state)
                        .map(str::to_owned)
                        .unwrap_or_else(|| format!("{}/{}", key.plugin, key.name));
                    siblings.push((label, host.clone()));
                }
            }
            if let Some(manager) = &self.plugin_manager
                && manager != source
            {
                siblings.push(("Plugins > Project data".into(), manager.clone()));
            }
            let mut matched_draft: Option<(String, String)> = None;
            for (label, other) in siblings {
                let panel = other.read(cx);
                if let Some(record) = panel.records.unsaved_record(plugin, cx) {
                    return Err(format!(
                        "Unsaved edits to {record} in {label}: save or revert before running this command."
                    ));
                }
                if call.inherits_draft()
                    && args["args"]["text"] == ""
                    && let Some(draft) = panel.panels.draft_of(plugin, &name)
                {
                    if let Some((prev_label, prev_draft)) = &matched_draft {
                        if *prev_draft != draft {
                            return Err(format!(
                                "Unsaved drafts exist in both {prev_label} and {label}: save or discard one draft before running this command."
                            ));
                        }
                    } else {
                        matched_draft = Some((label, draft));
                    }
                }
            }
            if let Some((_, draft)) = matched_draft {
                args["args"]["text"] = draft.into();
            }
        }
        Ok(args)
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
        let view = self.new_plugin_body(Mode::Panel(key.clone()), window, cx);
        view.update(cx, |panel, cx| {
            panel.page = Page::Panels;
            panel.sync_dock(&self.state, cx);
        });
        self.plugin_views.insert(key.clone(), view.clone());
        view
    }

    pub(crate) fn ensure_plugin_manager(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<Plugins> {
        if let Some(manager) = &self.plugin_manager {
            return manager.clone();
        }
        let manager = self.new_plugin_body(Mode::Manager, window, cx);
        self.plugin_manager = Some(manager.clone());
        manager
    }

    pub(crate) fn refresh_plugin_views(&mut self, cx: &mut Context<Self>) {
        let removed: Vec<PanelKey> = self
            .plugin_views
            .keys()
            .filter(|k| k.title(&self.state).is_none())
            .cloned()
            .collect();
        for key in removed {
            self.close_detached_window(&PanelId::plugin(key.clone()), cx);
            let keep_dormant = self
                .plugin_views
                .get(&key)
                .is_some_and(|view| view.read(cx).has_unsaved_or_pending(cx));
            if !keep_dormant {
                self.plugin_views.remove(&key);
            }
        }
        for (key, panel) in &self.plugin_views {
            // Preserve unsaved record cards and drafts in dormant hosts while their plugin is absent.
            if key.title(&self.state).is_some() {
                panel.update(cx, |p, cx| p.sync_dock(&self.state, cx));
            }
        }
        if let Some(manager) = &self.plugin_manager {
            let locations = self.plugin_panel_locations();
            manager.update(cx, |p, cx| {
                p.panel_locations = locations;
                p.load_data(&self.state, cx);
                p.load_panels(&self.state, cx);
            });
        }
    }

    pub(super) fn plugin_panel_locations(
        &self,
    ) -> HashMap<PanelKey, crate::workspace::PanelLocation> {
        PanelKey::declared(&self.state)
            .into_iter()
            .map(|key| {
                let loc = self
                    .workspace
                    .dock_state()
                    .location(&PanelId::plugin(key.clone()));
                (key, loc)
            })
            .collect()
    }

    pub(crate) fn sync_panel_hosts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let hosts: Vec<Entity<Plugins>> = self.plugin_views.values().cloned().collect();
        for panel in hosts {
            if panel.read(cx).kit.dark != self.kit.dark {
                panel.update(cx, |p, cx| {
                    p.retheme(self, window, cx);
                    p.sync_dock(&self.state, cx);
                });
            }
        }
        if let Some(manager) = self.plugin_manager.clone() {
            if manager.read(cx).kit.dark != self.kit.dark {
                manager.update(cx, |p, cx| {
                    p.retheme(self, window, cx);
                    p.load_data(&self.state, cx);
                    p.load_panels(&self.state, cx);
                });
            }
            let locations = self.plugin_panel_locations();
            if manager.read(cx).panel_locations != locations {
                manager.update(cx, |p, cx| {
                    p.panel_locations = locations;
                    cx.notify();
                });
            }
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
        assert_eq!(PanelKey::declared(&state).len(), 3);
        state["plugins"]["panels"].as_array_mut().unwrap().pop();
        assert_eq!(key.title(&state), None);
    }
}
