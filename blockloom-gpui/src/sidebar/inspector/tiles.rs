//! Tile settings travel as one changed field. Resolve the map on the worker
//! after queued paint strokes, never from the inspector's earlier snapshot.
mod entries;

use super::{Command, Inspector, icon};
use blockloom_app::Backend;
use blockloom_core::{assets, material::Tilemap};
use blockstitch_gpui::property_form::{PropertyEvent, StitchPropertyForm};
use blockstitch_view::property_form::PropertyForm;
use gpui::{prelude::*, *};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::Path;

fn selected(state: &Value) -> Option<(&Value, Value)> {
    if state["running"] == true {
        return None;
    }
    let actor = state["selected_actor"].as_str()?;
    let project = &state["project"];
    let owner = project["actors"]
        .as_array()?
        .iter()
        .find(|a| a["id"] == actor)?;
    let look = owner["components"]
        .as_array()?
        .iter()
        .find(|c| c["component"] == "Look")?;
    let visual = &look["visual"];
    (visual["shape"] == "Tilemap").then(|| {
        (
            &visual["tilemap"],
            json!({"actorId":actor,"folder":state["project_path"],"scene":project["active_scene"]}),
        )
    })
}

fn command(scope: &Value, field: &str, value: &Value) -> Command {
    (
        "_gpui_tile_settings",
        json!({"scope":scope,"field":field,"value":value}),
    )
}

fn image_path(value: &Value) -> Result<&str, String> {
    let path = value.as_str().ok_or("Choose a tileset image.")?.trim();
    if !path.is_empty()
        && (assets::normalize(path).as_deref() != Some(path)
            || assets::kind_of(path) != assets::AssetKind::Image)
    {
        return Err("Choose a project-relative image path.".into());
    }
    Ok(path)
}

fn passable(value: &Value, count: u64) -> Result<Vec<i32>, String> {
    let mut tiles = value
        .as_str()
        .ok_or("Enter sheet tile numbers.")?
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|s| !s.is_empty())
        .map(|s| {
            s.parse::<i32>()
                .ok()
                .filter(|&n| n >= 0 && (n as u64) < count)
                .ok_or_else(|| {
                    format!(
                        "Passable tiles must be numbered from 0 to {}.",
                        count.saturating_sub(1)
                    )
                })
        })
        .collect::<Result<Vec<_>, _>>()?;
    tiles.sort_unstable();
    tiles.dedup();
    Ok(tiles)
}

fn committed(key: &str, value: &Value, values: &Value) -> Option<Value> {
    match key {
        "tileset" => Some(json!(image_path(value).ok()?)),
        "passable" => {
            let cells = values["sheet_columns"].as_u64()? * values["sheet_rows"].as_u64()?;
            let tiles = passable(value, cells).ok()?;
            Some(json!(
                tiles
                    .iter()
                    .map(i32::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            ))
        }
        "tile_width" | "tile_height" if !(value.as_f64()? as f32).is_finite() => None,
        _ => Some(value.clone()),
    }
}

fn patch(map: &mut Tilemap, field: &str, value: &Value) -> Result<(), String> {
    let integer = |limit| {
        value
            .as_u64()
            .filter(|n| (1..=limit).contains(n))
            .map(|n| n as u32)
            .ok_or_else(|| format!("Enter a whole number from 1 to {limit}."))
    };
    match field {
        "tileset" => map.tileset = image_path(value)?.into(),
        "width" => map.resize(integer(256)?, map.height),
        "height" => map.resize(map.width, integer(256)?),
        "tile_width" | "tile_height" => {
            let size = value.as_f64().ok_or("Enter a tile size.")? as f32;
            if !size.is_finite() || size < 1. {
                return Err("Tile size must be at least 1.".into());
            }
            map.tile_size[usize::from(field == "tile_height")] = size;
        }
        "sheet_columns" => map.sheet_columns = integer(32767)?,
        "sheet_rows" => map.sheet_rows = integer(32767)?,
        "solid" => map.solid = value.as_bool().ok_or("Choose whether the map is solid.")?,
        "passable" => {
            map.passable = passable(
                value,
                u64::from(map.sheet_columns) * u64::from(map.sheet_rows),
            )?;
        }
        "tile_entry" => entries::patch(map, value)?,
        "remove_set" => map
            .autotiles
            .retain(|s| value.as_str() != Some(s.name.as_str())),
        _ => return Err("Unknown tilemap field.".into()),
    }
    if map
        .sheet_columns
        .checked_mul(map.sheet_rows)
        .is_none_or(|n| n > i32::MAX as u32)
    {
        return Err("The tile sheet is too large.".into());
    }
    map.normalize();
    Ok(())
}

impl Inspector {
    pub(crate) fn edit_tiles(backend: &Backend, args: Value) -> Result<(), String> {
        let state = backend.dispatch("get_state", json!({}))?;
        let (raw, scope) = selected(&state)
            .filter(|(_, scope)| *scope == args["scope"])
            .ok_or("Select this tilemap and stop playback before editing it.")?;
        let actor = &scope["actorId"];
        let value = &args["value"];
        let field = args["field"].as_str().unwrap_or_default();
        match field {
            "import" => {
                let path = value.as_str().ok_or("Choose a Tiled tileset.")?;
                if !matches!(
                    path.rsplit('.')
                        .next()
                        .map(str::to_ascii_lowercase)
                        .as_deref(),
                    Some("json" | "tsj")
                ) {
                    return Err("Choose a Tiled .tsj or .json tileset.".into());
                }
                let root = Path::new(scope["folder"].as_str().ok_or("Open a project.")?);
                let bytes = crate::assets::thumbnails::source(root, path)
                    .map_err(|_| "Choose a readable Tiled file inside the project.")?;
                let doc: Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
                let columns = doc["columns"].as_u64().unwrap_or_default();
                let count = doc["tilecount"].as_u64().unwrap_or(columns);
                // The importer enumerates every cell for collision overrides.
                // Limit that allocation even for a tiny, malformed JSON file.
                if !(1..=32767).contains(&columns)
                    || count.div_ceil(columns) > 32767
                    || count > 1_048_576
                {
                    return Err(
                        "Choose a tileset with up to 32767 rows and columns and 1048576 tiles."
                            .into(),
                    );
                }
                let skipped =
                    backend.dispatch("import_tileset", json!({"actorId":actor,"path":path}))?;
                if let Some(skipped) = skipped.as_array().filter(|s| !s.is_empty()) {
                    let items = skipped
                        .iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(", ");
                    backend.dispatch(
                        "push_log",
                        json!({"kind":"warning","text":format!("Tileset import skipped {items}")}),
                    )?;
                }
            }
            "add_set" => {
                let mode = if value["mode"] == "Blob (47)" {
                    "Blob"
                } else {
                    "Edge"
                };
                let first = value["first"]
                    .as_u64()
                    .filter(|n| *n <= i32::MAX as u64 - 47)
                    .ok_or("Choose a first tile inside the sheet.")?;
                backend.dispatch(
                    "add_autotile",
                    json!({"actorId":actor,"name":value["name"],"mode":mode,"first":first}),
                )?;
            }
            _ => {
                let mut map = Tilemap::deserialize(raw).map_err(|e| e.to_string())?;
                patch(&mut map, field, value)?;
                let component =
                    json!({"component":"Look","visual":{"shape":"Tilemap","tilemap":map}});
                backend.dispatch(
                    "set_actor_component",
                    json!({"name":"Look","actorId":actor,"component":component,"separateUndo":true}),
                )?;
            }
        }
        Ok(())
    }
}

pub(super) struct Panel {
    scope: Value,
    values: Value,
    sets: Vec<String>,
    entries: entries::Catalog,
    expanded: bool,
    form: Entity<StitchPropertyForm>,
    _edited: Subscription,
}

impl Panel {
    pub(super) fn set_width(&self, width: f64, cx: &mut Context<Inspector>) {
        self.form.update(cx, |f, cx| {
            f.width = width;
            cx.notify();
        });
    }
}

fn properties(map: &Value) -> Value {
    let passable = map["passable"]
        .as_array()
        .into_iter()
        .flatten()
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    json!({
        "tileset": map["tileset"], "sheet_columns":map["sheet_columns"], "sheet_rows":map["sheet_rows"],
        "width":map["width"], "height":map["height"], "tile_width":map["tile_size"][0],"tile_height":map["tile_size"][1],
        "solid":map["solid"], "passable":passable
    })
}

fn fields(mut values: Value) -> PropertyForm {
    let mut fields = vec![json!({"type":"string","name":"tileset","ui":{"label":"Tileset"}})];
    for (name, label, max) in [
        ("sheet_columns", "Sheet columns", 32767),
        ("sheet_rows", "Sheet rows", 32767),
        ("width", "Map width", 256),
        ("height", "Map height", 256),
    ] {
        fields.push(json!({"type":"int","name":name,"min":1,"max":max,"ui":{"label":label}}));
    }
    for (name, label) in [("tile_width", "Tile width"), ("tile_height", "Tile height")] {
        fields.push(json!({"type":"number","name":name,"min":1,"ui":{"label":label}}));
    }
    fields.push(json!({"type":"bool","name":"solid","ui":{"label":"Solid"}}));
    if values["solid"] == true {
        fields.push(json!({"type":"string","name":"passable","ui":{"label":"Passable"}}));
    }
    values["name"] = "".into();
    values["first"] = 0.into();
    values["mode"] = "Edge (16)".into();
    fields.extend([
        json!({"type":"string","name":"name","ui":{"label":"Set name","group":"Autotile strip"}}),
        json!({"type":"choice","name":"mode","options":["Edge (16)","Blob (47)"],"ui":{"label":"Rules","group":"Autotile strip"}}),
        json!({"type":"int","name":"first","min":0,"max":i32::MAX-47,"ui":{"label":"First tile","group":"Autotile strip"}}),
    ]);
    let mut form = PropertyForm::new(fields, values);
    form.label_width = 94.;
    form
}

impl Inspector {
    pub(super) fn sync_tilemap(&mut self, state: &Value, cx: &mut Context<Self>) {
        let Some((map, scope)) = selected(state) else {
            if self.tiles.take().is_some() {
                cx.notify();
            }
            return;
        };
        // Exclude tile pixels. A stroke has no effect on the form or its focus.
        let values = properties(map);
        let sets: Vec<_> = map["autotiles"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|s| s["name"].as_str().map(str::to_owned))
            .collect();
        if let Some(panel) = self.tiles.as_mut().filter(|p| p.scope == scope) {
            if panel.entries.sync(map, &panel.values) {
                cx.notify();
            }
            if panel.values != values {
                panel.values = values.clone();
                let mut next = fields(values);
                panel.form.update(cx, |view, cx| {
                    for key in ["name", "first", "mode"] {
                        next.value[key] = view.form.value[key].clone();
                    }
                    view.form.fields = next.fields;
                    view.form.value = next.value;
                    cx.notify();
                });
                cx.notify();
            }
            if sets != panel.sets {
                panel.sets = sets;
                cx.notify();
            }
            return;
        }
        let form_width = (self.width - 24.).max(176.);
        let form = cx
            .new(|_| StitchPropertyForm::new(self.kit.clone(), fields(values.clone()), form_width));
        let edited = cx.subscribe(&form, |this, form, event: &PropertyEvent, cx| {
            let Some(panel) = this.tiles.as_ref().filter(|p| p.form == form) else {
                return;
            };
            let PropertyEvent::Changed(next) = event;
            let Some((key, value)) = next.as_object().and_then(|entries| {
                entries
                    .iter()
                    .find(|(k, v)| form.read(cx).form.value[*k] != **v)
            }) else {
                return;
            };
            // Enter repaints from form.value before the next backend snapshot.
            // Publish the committed text now so blur cannot submit the old value.
            if let Some(display) = committed(key, value, next) {
                form.update(cx, |view, cx| {
                    view.form.value[key] = display;
                    cx.notify();
                });
            }
            if !matches!(key.as_str(), "name" | "first" | "mode") {
                cx.emit(command(&panel.scope, key, value));
            }
        });
        self.tiles = Some(Panel {
            scope,
            values,
            sets,
            entries: entries::Catalog::new(map),
            expanded: true,
            form,
            _edited: edited,
        });
        cx.notify();
    }

    fn choose_tiles(&self, import: bool, cx: &mut Context<Self>) {
        let Some(panel) = &self.tiles else {
            return;
        };
        let scope = panel.scope.clone();
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(
                if import {
                    "Import Tiled tileset"
                } else {
                    "Choose tileset image"
                }
                .into(),
            ),
        });
        cx.spawn(async move |inspector, cx| {
            let result = picker
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r.map_err(|e| e.to_string()));
            let _ = inspector.update(cx, |this, cx| {
                if this.tiles.as_ref().is_none_or(|p| p.scope != scope) {
                    return;
                }
                let chosen = match result {
                    Ok(Some(mut paths)) => paths.pop(),
                    Ok(None) => None,
                    Err(message) => {
                        cx.emit(("push_log", json!({"kind":"error","text":message})));
                        return;
                    }
                };
                let Some(path) = chosen else {
                    return;
                };
                let relative = path
                    .strip_prefix(scope["folder"].as_str().unwrap_or_default())
                    .ok()
                    .and_then(Path::to_str)
                    .map(|p| p.replace('\\', "/"));
                // A missing relative path is rejected by the worker, which surfaces the
                // error in the same place as a malformed tileset.
                cx.emit(command(
                    &scope,
                    if import { "import" } else { "tileset" },
                    &json!(relative),
                ));
            });
        })
        .detach();
    }

    pub(super) fn tilemap_controls(
        &self,
        mut body: Stateful<Div>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let Some(panel) = &self.tiles else {
            return body;
        };
        let kit = &self.kit;
        let hover = kit.c("hover");
        let button = |label| {
            crate::frame::button(kit, label, false)
                .h(px(28.))
                .px_2()
                .text_size(px(12.))
        };
        body = body.child(
            div()
                .id("tilemap-settings")
                .role(Role::Button)
                .aria_label("Tilemap settings")
                .tab_index(0)
                .flex_none()
                .flex()
                .items_center()
                .h(px(27.))
                .gap_1()
                .rounded(px(5.))
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
                .child(icon(
                    kit,
                    if panel.expanded {
                        "chevron-down"
                    } else {
                        "chevron-right"
                    },
                ))
                .child(div().font_weight(FontWeight::SEMIBOLD).child("Tilemap"))
                .child(div().text_color(kit.c("textDim")).child(format!(
                    "{} × {}",
                    panel.values["width"], panel.values["height"]
                )))
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(p) = &mut this.tiles {
                        p.expanded = !p.expanded;
                        cx.notify();
                    }
                })),
        );
        if !panel.expanded {
            return body;
        }
        body = body
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .child(
                        button("Image")
                            .on_click(cx.listener(|this, _, _, cx| this.choose_tiles(false, cx))),
                    )
                    .child(
                        button("Import Tiled")
                            .on_click(cx.listener(|this, _, _, cx| this.choose_tiles(true, cx))),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .text_color(kit.c("textDim"))
                    .child("Choose a project image or a Tiled .tsj or .json file."),
            )
            .child(div().flex_none().child(panel.form.clone()));
        let title = if panel.sets.is_empty() {
            "Add autotile set"
        } else {
            "Add or replace set"
        };
        body = body.child(button(title).on_click(cx.listener(|this, _, _, cx| {
            if let Some(panel) = &this.tiles {
                let values = &panel.form.read(cx).form.value;
                cx.emit(command(&panel.scope, "add_set", values));
            }
        })));
        for (i, name) in panel.sets.iter().enumerate() {
            let remove = command(&panel.scope, "remove_set", &json!(name));
            body = body.child(
                div()
                    .id(("tile-set", i))
                    .flex()
                    .items_center()
                    .flex_none()
                    .child(div().flex_1().min_w_0().truncate().child(name.clone()))
                    .child(
                        crate::workspace::tool(kit, "Remove autotile set", "trash-2", false, false)
                            .on_click(cx.listener(move |_, _, _, cx| cx.emit(remove.clone()))),
                    ),
            );
        }
        self.tile_entries(body, panel, window, cx).child(
            div()
                .flex_none()
                .border_t_1()
                .border_color(kit.c("borderSoft")),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Backend, Path, Tilemap, Value, command, committed, json, patch, properties, selected,
    };
    use serde::Deserialize;

    #[test]
    fn resize_preserves_overlap_and_does_not_rebuild_for_paint() {
        let mut map = Tilemap::default();
        let before = properties(&json!(map));
        assert_eq!(committed("width", &json!(12), &before), Some(json!(12)));
        assert_eq!(
            committed("passable", &json!("6 3, 6"), &before),
            Some(json!("3, 6"))
        );
        assert_eq!(committed("passable", &json!("nope"), &before), None);
        map.set_tile(1, 2, 6);
        assert_eq!(properties(&json!(map)), before);
        patch(&mut map, "width", &json!(3)).unwrap();
        patch(&mut map, "height", &json!(15)).unwrap();
        assert_eq!(map.tiles.len(), 45);
        assert_eq!(map.tile_at(1, 2), Some(6));
        assert_eq!(map.tile_at(1, 14), Some(-1));
        patch(&mut map, "solid", &json!(true)).unwrap();
        patch(&mut map, "passable", &json!("6 3, 6")).unwrap();
        assert_eq!(map.passable, vec![3, 6]);
        for (field, value) in [
            ("passable", json!("0, nope")),
            ("passable", json!("16")),
            ("height", json!(257)),
            ("tile_height", json!(0)),
            ("sheet_columns", json!(0)),
            ("tileset", json!("../outside.png")),
            ("tileset", json!("/frame.png")),
            ("tileset", json!("assets/source.rs")),
        ] {
            assert!(patch(&mut map, field, &value).is_err());
        }
        assert_eq!(map.passable, vec![3, 6]);
    }

    #[test]
    fn queued_strokes_import_and_autotile_sets_survive_edits() {
        const CHILD: &str = "BLOCKLOOM_TEST_TILEMAP_SETTINGS";
        let Some(root) = std::env::var_os(CHILD) else {
            let tmp = tempfile::tempdir().unwrap();
            assert!(
                std::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", std::thread::current().name().unwrap()])
                    .env(CHILD, tmp.path())
                    .env("HOME", tmp.path())
                    .env("BLOCKLOOM_DATA_DIR", tmp.path())
                    .status()
                    .unwrap()
                    .success()
            );
            return;
        };
        let root = Path::new(&root);
        let backend = Backend::start(blockloom_app::AppHandle::new(|_| {}));
        let run = |cmd: &str, args: Value| backend.dispatch(cmd, args).unwrap();
        run(
            "create_project",
            json!({"name":"Tiles","mode":"TwoD","location":root}),
        );
        run("add_actor", json!({"shape":"Tilemap","name":"Floor"}));
        let state = || run("get_state", json!({}));
        let start = state();
        let (_, scope) = selected(&start).unwrap();
        let settings = |key, value| {
            let (name, args) = command(&scope, key, &value);
            crate::backend::dispatch(&backend, &mut None, name, args)
        };
        let current = || Tilemap::deserialize(selected(&state()).unwrap().0).unwrap();
        run(
            "paint_tiles",
            json!({"actorId":scope["actorId"], "brush":{"tiles":[5]},"segments":[[1,2,1,2]]}),
        );
        settings("width", json!(12)).unwrap();
        assert_eq!(current().tile_at(1, 2), Some(5));
        run("undo", json!({}));
        assert_eq!(current().width, 8);
        assert_eq!(current().tile_at(1, 2), Some(5));
        run("redo", json!({}));
        let folder = Path::new(scope["folder"].as_str().unwrap());
        let path = folder.join("assets/test.tsj");
        std::fs::write(&path,r#"{"image":"terrain.png","tilewidth":12,"tileheight":24,"columns":8,"tilecount":64,"tiles":[{"id":0,"animation":[{"tileid":1,"duration":100}]}]}"#).unwrap();
        settings("import", json!("assets/test.tsj")).unwrap();
        let map = current();
        assert_eq!(map.tileset, "assets/terrain.png");
        assert_eq!(map.tile_size, [12., 24.]);
        assert_eq!((map.sheet_columns, map.sheet_rows), (8, 8));
        assert_eq!(map.animations.len(), 1);
        assert_eq!(map.tile_at(1, 2), Some(5));
        settings(
            "add_set",
            json!({"name":"Cliff","mode":"Blob (47)","first":2}),
        )
        .unwrap();
        assert_eq!(current().autotiles[0].rules.len(), 47);
        settings("tile_width", json!(15)).unwrap();
        assert_eq!(current().tile_size, [15., 24.]);
        assert_eq!(current().autotiles.len(), 1);
        // Replace an imported animation and mark its base as a region. Each
        // Apply and deletion must stay a separate step on the same Look.
        let edit = |before: &Value, after: &Value| {
            settings("tile_entry", json!({"before":before,"after":after}))
        };
        let imported = json!({"Animation":map.animations[0]});
        let clip = json!({"Animation":{"tile":5,"frames":[5,1,1,7],"fps":2.5}});
        let region = json!({"Region":{"tile":5,"kind":"Water"}});
        let ladder = json!({"Region":{"tile":0,"kind":"Ladder"}});
        edit(&imported, &clip).unwrap();
        assert_eq!(current().animation_base(7), 5);
        assert_eq!(current().shown_tile(5, 1.21), 7);
        edit(&Value::Null, &region).unwrap();
        assert_eq!(current().region_of(5).unwrap().name(), "Water");
        edit(&region, &ladder).unwrap();
        assert_eq!(current().region_of(0).unwrap().name(), "Ladder");
        assert!(current().region_of(5).is_none());
        edit(&ladder, &Value::Null).unwrap();
        edit(&clip, &Value::Null).unwrap();
        assert!(current().animations.is_empty() && current().regions.is_empty());
        run("undo", json!({}));
        assert_eq!(current().animations[0].frames, [5, 1, 1, 7]);
        assert!(current().regions.is_empty());
        run("undo", json!({}));
        assert_eq!(current().region_of(0).unwrap().name(), "Ladder");
        run("redo", json!({}));
        assert!(current().regions.is_empty());
        assert_eq!(current().tile_at(1, 2), Some(5));
        assert_eq!(current().autotiles.len(), 1);
        settings("remove_set", json!("Cliff")).unwrap();
        assert!(current().autotiles.is_empty());
        run("add_actor", json!({"shape":"Tilemap","name":"Wall"}));
        assert!(settings("width", json!(15)).is_err());
        assert_eq!(current().width, 8);
        run("close_project", json!({}));
        backend.shutdown();
    }
}
