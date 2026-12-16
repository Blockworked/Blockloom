//! Commands use the desktop project so scene paths, IDs and undo stay consistent.
use super::{Draft, Project};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub(super) enum Edit {
    Open {
        id: String,
    },
    Create {
        name: String,
        mode: Option<super::Mode>,
    },
    Duplicate {
        id: String,
    },
    Rename {
        id: String,
        name: String,
    },
    Delete {
        id: String,
    },
    Default {
        id: String,
    },
}

fn check_name(name: &str) -> Result<(), String> {
    if name.is_empty()
        || name.starts_with('.')
        || name.ends_with('.')
        || name.encode_utf16().count() > 100
        || name
            .chars()
            .any(|c| c.is_control() || "/\\:*?\"<>|".contains(c))
    {
        return Err("Invalid scene name: use up to 100 characters without file separators".into());
    }
    Ok(())
}

impl Draft {
    pub(super) fn change_scene(&mut self, edit: Edit) -> Result<(), String> {
        let project = &mut self.project;
        if matches!(edit, Edit::Create { .. } | Edit::Duplicate { .. })
            && project.scenes.len() >= 16
        {
            return Err("Scene limit reached: remove a scene before adding another".into());
        }
        let before = project.active_scene.clone();
        match edit {
            Edit::Open { id } => project.set_active_scene(&id)?,
            Edit::Default { id } => project.set_default_scene(&id)?,
            Edit::Create { name, mode } => {
                check_name(name.trim())?;
                let mode = mode.unwrap_or(project.world.mode);
                project.add_scene(name.trim(), Some(mode));
                // A browser scene always has an actor for the block canvas.
                let mut starter = Project::starter("", mode);
                project.actors = std::mem::take(&mut starter.actors);
            }
            Edit::Duplicate { id } => {
                let copy = project.duplicate_scene(&id)?;
                for actor in &mut project.actors {
                    super::panels::refresh_ids(actor);
                }
                let name = project.active_scene().name.clone();
                check_name(&name).map_err(|_| {
                    "Name too long: shorten the scene name before duplicating it".to_owned()
                })?;
                project.rename_scene(&copy, &name)?;
            }
            Edit::Rename { id, name } => {
                check_name(name.trim())?;
                project.rename_scene(&id, &name)?;
            }
            Edit::Delete { id } => {
                project.remove_scene(&id)?;
                // Duplicate scenes share coverage until one of them is painted.
                let used: std::collections::HashSet<_> = project
                    .scenes
                    .iter()
                    .flat_map(|s| s.world.cloud_layers.iter())
                    .map(|layer| &layer.coverage_texture)
                    .collect();
                project.plugin_resources.retain_mut(|r| {
                    if r.plugin == "com.blockworked.loom"
                        && r.type_id == "CloudCoverage"
                        && let Some(images) = r.payload.as_object_mut()
                    {
                        images.retain(|id, _| used.contains(id));
                        return !images.is_empty();
                    }
                    true
                });
            }
        }
        // The scene switch block compares names without ASCII case distinctions.
        for (index, scene) in project.scenes.iter().enumerate() {
            if project.scenes[..index]
                .iter()
                .any(|s| s.name.eq_ignore_ascii_case(&scene.name))
            {
                return Err("Scene name in use: choose a different name".into());
            }
        }
        if project.active_scene != before {
            self.selected_actor = project
                .actors
                .first()
                .ok_or("Missing actor: open a scene with an actor")?
                .id
                .clone();
        }
        Ok(())
    }
}
