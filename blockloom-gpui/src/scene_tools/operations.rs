//! File and height operations act on the saved component, separately from Apply.
use super::model::{Kind::*, Page, Sheet, field};
use crate::backend::Command;
use blockloom_core::terrain::{MAX_LAYERS, TerrainLayer};
use serde_json::{Value, json};

#[derive(Copy, Clone, PartialEq)]
pub(super) enum Operation {
    SaveMaterial,
    CopyFinishes,
    ApplyMaterial,
    RevertField(usize),
    LinkMaterial,
    RevertMaterial,
    UnlinkMaterial,
    ReloadMaterial,
    LinkLighting,
    UnlinkLighting,
    AddLayer,
    Import,
    Hydraulic,
    Thermal,
}

use Operation::*;

impl Operation {
    pub fn label(self) -> &'static str {
        match self {
            CopyFinishes => "Copy finishes only",
            SaveMaterial => "Save as new asset",
            ApplyMaterial => "Apply to asset",
            RevertField(_) => "Revert",
            LinkMaterial => "Use material",
            RevertMaterial => "Revert all overrides",
            UnlinkMaterial => "Unlink",
            ReloadMaterial => "Reimport",
            LinkLighting => "Use lighting",
            UnlinkLighting => "Detach",
            Import => "Replace heights",
            Hydraulic => "Apply hydraulic erosion",
            Thermal => "Apply thermal erosion",
            AddLayer => "Add paint layer",
        }
    }
}

pub(super) fn defaults(data: &mut Value) {
    data["_tool"] =
        json!({"path":"","strength":0.3,"iterations":20,"talus":35.,"height_image":"","bump":4.});
}

pub(super) fn add_pages(target: &str, data: &Value, existing: bool, pages: &mut Vec<Page>) {
    let asset = |label| field(label, "/_tool/path", Path);
    match target {
        "Material" => {
            let path = data["source"]["source"]["path"]
                .as_str()
                .unwrap_or_default();
            let mut buttons = vec![LinkMaterial, CopyFinishes, SaveMaterial];
            let note = if data["source"].is_object() {
                if data["source"]["overrides"]
                    .as_array()
                    .is_some_and(|v| !v.is_empty())
                {
                    buttons.extend([ApplyMaterial, RevertMaterial]);
                }
                buttons.extend([ReloadMaterial, UnlinkMaterial]);
                format!(
                    "Linked to {path}. Revert removes this actor’s overrides. Unlink keeps its current appearance."
                )
            } else {
                "Assign a project .blockmaterial file, or save the current surface as a new file under assets/materials.".into()
            };
            pages.insert(
                1,
                Page::new("Material asset", vec![asset("Existing file")])
                    .hint(note)
                    .actions(buttons),
            );
        }
        "lighting" => {
            let path = data["asset"].as_str().unwrap_or_default();
            let mut buttons = vec![LinkLighting];
            let note = if path.is_empty() {
                "Apply the lighting from a .blocklighting file in this project.".into()
            } else {
                buttons.push(UnlinkLighting);
                format!(
                    "This scene follows {path}. Detach or edit the scene's lighting to keep local settings."
                )
            };
            pages.insert(
                1,
                Page::new("Lighting asset", vec![asset("Existing file")])
                    .hint(note)
                    .actions(buttons),
            );
        }
        "Terrain" if existing => {
            let mut buttons = vec![Import];
            if data["terrain"]["layers"]
                .as_array()
                .is_some_and(|a| a.len() < MAX_LAYERS)
            {
                buttons.push(AddLayer);
            }
            let heights = Page::new("Heightmap", vec![asset("Heightmap")])
                .hint("Choose a project PNG, .r16 or .r32 file. You can undo height changes.")
                .actions(buttons);
            let erosion = Page::new(
                "Erosion",
                vec![
                    field("Hydraulic strength", "/_tool/strength", Number(0., 1.)),
                    field("Thermal passes", "/_tool/iterations", Integer(1, 100)),
                    field("Talus angle (°)", "/_tool/talus", Number(0., 89.9)),
                ],
            )
            .hint("Hydraulic erosion carves channels. Thermal erosion softens steep slopes.")
            .actions(vec![Hydraulic, Thermal]);
            pages.insert(1, heights);
            pages.insert(2, erosion);
        }
        _ => {}
    }
}

impl Sheet {
    pub fn operation(&self, page: usize, op: Operation, data: Value) -> Result<Command, String> {
        let section = &self.pages[page];
        let required = if matches!(op, RevertField(_)) {
            RevertMaterial
        } else {
            op
        };
        if !section.actions.contains(&required) {
            return Err("Reopen this section and try again.".into());
        }
        if data != self.source {
            return Err("Apply your other edits before using this action.".into());
        }
        let mut params = self.prepared();
        for (field, draft) in section.fields.iter().zip(&self.drafts[page]) {
            // An unfinished path must not prevent detaching an asset or adding a layer.
            let relevant = match op {
                LinkLighting | CopyFinishes | LinkMaterial | Import => field.path == "/_tool/path",
                Hydraulic => field.path == "/_tool/strength",
                Thermal => matches!(field.path.as_str(), "/_tool/iterations" | "/_tool/talus"),
                _ => false,
            };
            if !relevant {
                continue;
            }
            let slot = params
                .pointer_mut(&field.path)
                .ok_or("Reopen the tool to refresh the options.")?;
            *slot = field.parse(draft, slot)?;
        }
        let options = &params["_tool"];
        let path = options["path"].as_str().unwrap_or_default();
        if matches!(op, Import | CopyFinishes | LinkMaterial | LinkLighting) && path.is_empty() {
            return Err("Choose a file inside this project.".into());
        }
        let actor = &self.actor;
        let target = json!({"actorId":actor});
        Ok(match op {
            CopyFinishes => {
                let root =
                    std::path::Path::new(self.project_path.as_str().ok_or("Reopen this project.")?);
                crate::assets::thumbnails::source(root, path)
                    .map_err(|_| "Choose a readable project material.")?;
                let file = blockloom_core::material_asset::read(root, path)?;
                if file.finishes.is_empty() {
                    return Err("This material has no finishes: choose another asset.".into());
                }
                let mut next = data;
                next["material"]["finishes"] = json!(file.finishes);
                self.write_command(next)
            }
            SaveMaterial => ("create_material_asset", target),
            LinkMaterial => ("assign_material", json!({"actorId":actor,"path":path})),
            ReloadMaterial | ApplyMaterial | RevertField(_) | RevertMaterial => {
                let key = if let RevertField(i) = op {
                    Some(
                        data["source"]["overrides"][i]
                            .as_str()
                            .filter(|p| !p.is_empty())
                            .ok_or("Reopen Material to refresh the overrides.")?,
                    )
                } else {
                    None
                };
                (
                    super::linked::COMMAND,
                    json!({
                        "actorId":actor, "scene":self.scene, "project":self.project_path,
                        "before":data,"reload":op==ReloadMaterial, "apply":op == ApplyMaterial, "path":key
                    }),
                )
            }
            UnlinkMaterial => ("unlink_material", target),
            LinkLighting | UnlinkLighting => (
                "set_scene_lighting_asset",
                json!({"sceneId":self.scene,"path":if op==LinkLighting{path}else{""}}),
            ),
            AddLayer => {
                let mut next = data;
                let layers = next["terrain"]["layers"]
                    .as_array_mut()
                    .ok_or("Reopen the terrain to load its paint layers.")?;
                if layers.len() >= MAX_LAYERS {
                    return Err("The terrain already has four paint layers.".into());
                }
                layers.push(json!(TerrainLayer {
                    name: format!("Layer {}", layers.len() + 1),
                    ..Default::default()
                }));
                self.command(next)
                    .ok_or("Reopen Terrain to refresh the layer list.")?
            }
            Import => (
                "import_terrain_heightmap",
                json!({"actorId":actor,"path":path}),
            ),
            Thermal => (
                "erode_terrain",
                json!({"actorId":actor,"erosion":{"kind":"thermal","iterations":options["iterations"],"talus":options["talus"]}}),
            ),
            Hydraulic => (
                "erode_terrain",
                json!({"actorId":actor,"erosion":{"kind":"hydraulic","erosion":options["strength"],"droplets":0,"seed":7,"deposition":0.3,"inertia":0.05}}),
            ),
        })
    }
}
