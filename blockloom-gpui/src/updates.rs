//! Apply ordered frontend messages. Move large scripts
//! into place, leaving every untouched actor in the existing snapshot.
use serde::Deserialize;
use serde_json::{Map, Value};
use std::collections::HashMap;

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Message {
    Full(Value),
    Patch(Patch),
    Log(Log),
    Status(Value),
    Blocks(Value),
}

#[derive(Deserialize)]
pub struct Log {
    total: u64,
    lines: Vec<Value>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Patch {
    set: Map<String, Value>,
    project: ProjectDelta,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ProjectDelta {
    set: Map<String, Value>,
    actors: Actors,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Actors {
    set: HashMap<String, Value>,
    order: Option<Vec<String>>,
    remove: Vec<String>,
}

#[derive(Default)]
pub struct Dirty {
    pub canvas: bool,
    pub choices: bool,
    pub actors: bool,
    pub selection: bool,
    pub game: bool,
    pub log: bool,
    pub status: bool,
    pub blocks: bool,
}

impl Dirty {
    pub fn all() -> Self {
        Self {
            canvas: true,
            choices: true,
            actors: true,
            selection: true,
            game: true,
            log: true,
            status: true,
            blocks: true,
        }
    }

    pub fn apply(&mut self, state: &mut Value, message: Message) {
        let patch = match message {
            Message::Full(full) => {
                *state = full;
                *self = Self::all();
                return;
            }
            Message::Status(status) => {
                state["status"] = status;
                self.status = true;
                return;
            }
            Message::Blocks(run) => {
                state["block_run"] = run;
                self.blocks = true;
                return;
            }
            Message::Log(log) => {
                state["log"] = Value::Array(log.lines);
                state["log_total"] = log.total.into();
                self.log = true;
                return;
            }
            Message::Patch(patch) => patch,
        };
        for (key, value) in patch.set {
            match key.as_str() {
                "project" => *self = Self::all(),
                "selected_actor" => {
                    self.canvas = true;
                    self.selection = true;
                }
                "plugins" if state["plugins"]["blocks"] != value["blocks"] => self.canvas = true,
                "portal_revision" => self.selection = true,
                "log" => self.log = true,
                "status" => self.status = true,
                "running" => {
                    self.game = true;
                    // The inspector hides authoring controls during playback.
                    self.actors |= state["running"] != value;
                }
                "preview_port" | "pointer_locked" => self.game = true,
                _ => {}
            }
            state[key] = value;
        }
        for (key, value) in patch.project.set {
            self.choices |= matches!(
                key.as_str(),
                "scenes" | "world" | "localization" | "settings"
            );
            match key.as_str() {
                "globals" | "global_lists" | "global_dicts" => self.canvas = true,
                "active_scene" => self.actors = true,
                "checkpoint" if state["project"]["checkpoint"]["scenario"] != value["scenario"] => {
                    *self = Self::all();
                }
                "world" => {
                    if state["project"]["world"]["mode"] != value["mode"] {
                        *self = Self::all();
                    }
                }
                _ => {}
            }
            state["project"][key] = value;
        }
        let Actors {
            mut set,
            order,
            remove,
        } = patch.project.actors;
        if set.is_empty() && order.is_none() && remove.is_empty() {
            return;
        }
        self.choices = true;
        let selected = state["selected_actor"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let Some(actors) = state["project"]["actors"].as_array_mut() else {
            return;
        };
        if let Some(order) = order {
            let mut by_id: HashMap<_, _> = actors
                .drain(..)
                .map(|actor| (actor["id"].as_str().unwrap_or_default().to_owned(), actor))
                .collect();
            self.actors = true;
            self.canvas |= set.contains_key(&selected) || remove.contains(&selected);
            by_id.extend(set);
            for id in remove {
                by_id.remove(&id);
            }
            actors.extend(order.into_iter().filter_map(|id| by_id.remove(&id)));
            return;
        }
        if !remove.is_empty() {
            self.actors = true;
            self.canvas |= remove.contains(&selected);
            actors.retain(|a| !remove.iter().any(|id| a["id"] == *id));
        }
        for actor in actors {
            if set.is_empty() {
                break;
            }
            let Some(id) = actor["id"].as_str() else {
                continue;
            };
            if let Some(next) = set.remove(id) {
                self.actors |=
                    actor["name"] != next["name"] || actor["components"] != next["components"];
                if id == selected {
                    self.canvas |= [
                        "name",
                        "strands",
                        "comments",
                        "floating_values",
                        "block_defs",
                        "variables",
                        "lists",
                        "dicts",
                    ]
                    .iter()
                    .any(|k| actor[*k] != next[*k]);
                }
                *actor = next;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn checkpoint_profile_refreshes_authoring_even_without_a_selected_actor() {
        let mut state = json!({"project":{"actors":[]}});
        for (spec, refresh) in [
            (json!({"scenario":"Scene","archive":true}), true),
            (json!({"scenario":"Scene","archive":false}), false),
            (Value::Null, true),
        ] {
            let mut dirty = Dirty::default();
            let patch = json!({"patch":{"project":{"set":{"checkpoint":spec}}}});
            dirty.apply(&mut state, serde_json::from_value(patch).unwrap());
            assert_eq!(dirty.actors, refresh);
            assert_eq!(dirty.canvas, refresh);
            assert_eq!(dirty.game, refresh);
            assert_eq!(state["project"]["checkpoint"], spec);
        }
    }

    #[test]
    fn start_and_stop_refresh_the_inspector_without_rebuilding_the_canvas() {
        let mut state = json!({"running":false});
        for (running, refresh) in [(true, true), (true, false), (false, true)] {
            let mut dirty = Dirty::default();
            let patch = json!({"patch":{"set":{"running":running}}});
            dirty.apply(&mut state, serde_json::from_value(patch).unwrap());
            assert_eq!(dirty.actors, refresh);
            assert!(dirty.game && !dirty.canvas);
        }
    }

    #[test]
    fn live_log_and_clear_do_not_interrupt_the_editor_or_game() {
        let mut state = json!({"log":[],"log_total":0});
        let mut dirty = Dirty::default();
        let live = serde_json::from_value(json!({"total":2,"lines":[{"id":1,"count":2}]})).unwrap();
        dirty.apply(&mut state, Message::Log(live));
        assert_eq!(state["log"][0]["count"], 2);
        assert!(dirty.log && !dirty.canvas && !dirty.actors && !dirty.game);
        dirty.log = false;
        let clear = serde_json::from_value(json!({"patch":{"set":{"log":[]}}})).unwrap();
        dirty.apply(&mut state, clear);
        assert_eq!(state["log"], json!([]));
        assert_eq!(state["log_total"], 2);
        assert!(dirty.log && !dirty.canvas && !dirty.actors && !dirty.game);
    }

    #[test]
    fn plugin_block_changes_refresh_the_editor_but_status_changes_do_not() {
        let mut state = json!({"plugins":{"blocks":[{"id":"jump"}]}});
        let mut dirty = Dirty::default();
        for (blocks, refresh) in [(json!([{"id":"jump"}]), false), (json!([]), true)] {
            let patch = json!({"patch":{"set":{"plugins":{"blocks":blocks,"ready":true}}}});
            dirty.apply(&mut state, serde_json::from_value(patch).unwrap());
            assert_eq!(dirty.canvas, refresh);
            assert!(!dirty.game && !dirty.actors);
        }
    }

    #[test]
    fn runtime_samples_only_refresh_the_profiler() {
        let mut state = json!({"project":{"actors":[]}});
        let mut dirty = Dirty::default();
        dirty.apply(&mut state, Message::Status(json!({"fps":60})));
        assert_eq!(state["status"]["fps"], 60);
        assert!(dirty.status && !dirty.log && !dirty.canvas && !dirty.game && !dirty.actors);
        dirty.status = false;
        let patch = json!({"patch":{"set":{"status":null}}});
        dirty.apply(&mut state, serde_json::from_value(patch).unwrap());
        assert!(dirty.status && state["status"].is_null());
    }

    #[test]
    fn only_canvas_inputs_interrupt_an_edit() {
        let mut state = json!({"selected_actor":"a","project":{"actors":[{"id":"a","strands":[1]},{"id":"b"}]}});
        let ptr = state["project"]["actors"][0]["strands"]
            .as_array()
            .unwrap()
            .as_ptr();
        let mut dirty = Dirty::default();
        let patch = |patch| serde_json::from_value(json!({"patch": patch})).unwrap();
        dirty.apply(
            &mut state,
            patch(json!({
                "set": {"can_undo":true},
                "project": {"actors":{"set":{"b":{"id":"b","strands":[3]}}}}
            })),
        );
        assert!(!dirty.canvas && !dirty.actors);
        assert_eq!(
            state["project"]["actors"][0]["strands"]
                .as_array()
                .unwrap()
                .as_ptr(),
            ptr
        );
        dirty.apply(
            &mut state,
            patch(json!({
                "project": {"actors":{"set":{"a":{"id":"a","strands":[1],"components":[1]}}}}
            })),
        );
        assert!(dirty.actors && !dirty.canvas);
        dirty.apply(
            &mut state,
            serde_json::from_value(json!({"patch":{"project":{"set":{"global_lists":[1]}}}}))
                .unwrap(),
        );
        assert!(dirty.canvas);
    }
}
