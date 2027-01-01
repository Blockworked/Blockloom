//! Per-player variable values that survive one run of a project.
//!
//! A save belongs to the project's stable id, not its name or build folder.
//! Only variables a `save variable` block names are written. Loading ignores
//! slots the current project no longer declares, so old save data is harmless.

use crate::project::Project;
use crate::value::Evaluated;
use crate::vm::{VariableSnapshot, Variables};
use blockloom_schema_derive::Schema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, Schema)]
#[cfg_attr(not(target_arch = "wasm32"), serde(deny_unknown_fields))]
pub struct SaveData {
    #[serde(default)]
    pub globals: HashMap<String, Evaluated>,
    #[serde(default)]
    pub actors: HashMap<String, HashMap<String, Evaluated>>,
    /// Persisted `OncePerSavedWorld` Encounter Zone claims.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[schema(skip)]
    pub encounter_claims: BTreeMap<String, crate::encounter::AdmissionReceipt>,
    /// Persisted Encounter Zone salvage credits per owner actor.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[schema(skip)]
    pub encounter_credits: BTreeMap<String, i64>,
    /// Persisted desired door states set by `OncePerSavedWorld` zones so doors
    /// stay open (or shut) after loading a saved world.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[schema(skip)]
    pub encounter_gates: BTreeMap<String, bool>,
    /// Persisted light colors set by `OncePerSavedWorld` zones.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[schema(skip)]
    pub encounter_light_colors: BTreeMap<String, String>,
    /// How each machine that saves itself was left, by its actor's id.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[schema(skip)]
    pub machines: BTreeMap<String, crate::machine::run::Saved>,
    /// What was dug and raised on each planet, by its body id.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[schema(skip)]
    pub planets: BTreeMap<String, crate::planet::Edits>,
    /// Where the star system had got to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(skip)]
    pub celestial: Option<Box<crate::celestial::Kept>>,
    /// The one before its author changed it, kept in case.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(skip)]
    pub celestial_before: Option<Box<crate::celestial::Kept>>,
    /// How many times it began from the start, which keeps what one run told
    /// the living world apart from another's.
    #[serde(default, skip_serializing_if = "is_zero")]
    #[schema(skip)]
    pub celestial_runs: u64,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

impl SaveData {
    /// Overlays saved values onto the freshly initialized run. Values for
    /// variables that were renamed or removed are left in the file but not
    /// introduced into the running project.
    pub fn apply(&self, project: &Project, variables: &Variables) {
        for variable in &project.globals {
            if let Some(value) = self.globals.get(&variable.name) {
                variables.write("", &variable.name, value.clone());
            }
        }
        for actor in &project.actors {
            for variable in &actor.graph.variables {
                if let Some(value) = self
                    .actors
                    .get(&actor.id)
                    .and_then(|values| values.get(&variable.name))
                {
                    variables.write(&actor.id, &variable.name, value.clone());
                }
            }
        }
    }

    /// Captures the named slot from a run. Actor variables shadow globals,
    /// exactly as a normal variable read does.
    pub fn capture(
        &mut self,
        project: &Project,
        variables: &VariableSnapshot,
        declared_actor: &str,
        live_actor: &str,
        name: &str,
    ) -> bool {
        if project
            .actor(declared_actor)
            .is_some_and(|owner| owner.graph.variables.iter().any(|v| v.name == name))
        {
            let Some(value) = variables
                .actors
                .get(live_actor)
                .and_then(|values| values.get(name))
            else {
                return false;
            };
            self.actors
                .entry(declared_actor.to_string())
                .or_default()
                .insert(name.to_string(), value.clone());
            return true;
        }
        let Some(value) = variables.globals.get(name) else {
            return false;
        };
        self.globals.insert(name.to_string(), value.clone());
        true
    }

    pub fn clear(&mut self, project: &Project, actor: &str, name: &str) -> bool {
        if project
            .actor(actor)
            .is_some_and(|owner| owner.graph.variables.iter().any(|v| v.name == name))
        {
            return self
                .actors
                .get_mut(actor)
                .is_some_and(|values| values.remove(name).is_some());
        }
        self.globals.remove(name).is_some()
    }
}

pub fn path(project_id: &str) -> PathBuf {
    crate::project::data_dir()
        .join("saves")
        .join(format!("{project_id}.json"))
}

/// The save slot a fresh run opens: the legacy single save file above, so
/// an old project re-saves byte for byte until a block names another slot.
pub const DEFAULT_SLOT: &str = "default";

/// A slot name as the blocks spell it into the file key it names. Empty
/// reads as the default slot; anything else is lowercased with runs of
/// non-plain characters folded to one hyphen, so "Slot 1" and "slot:1"
/// are the same file and nothing can escape the saves dir.
pub fn normalize_slot(name: &str) -> String {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return DEFAULT_SLOT.to_string();
    }
    let mut key = String::with_capacity(trimmed.len());
    let mut dash = false;
    for ch in trimmed.chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            key.push(ch.to_ascii_lowercase());
            dash = false;
        } else if !dash {
            key.push('-');
            dash = true;
        }
    }
    let key = key.trim_matches('-').to_string();
    let mut key = key;
    key.truncate(32);
    let key = key.trim_matches('-').to_string();
    if key.is_empty() {
        DEFAULT_SLOT.to_string()
    } else {
        key
    }
}

/// Normalizes a local variation branch id for save isolation. Returns `None`
/// for the original authored branch (`""` or `"author"`), keeping legacy save
/// paths byte-identical. Lowercases for cross-platform case-insensitive file
/// systems and rejects invalid characters or Windows reserved device names.
pub fn normalize_branch(branch: &str) -> Result<Option<String>, String> {
    let trimmed = branch.trim().to_ascii_lowercase();
    if trimmed.is_empty() || trimmed == "author" {
        return Ok(None);
    }
    if trimmed.len() > 64
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
    {
        return Err(
            "Invalid save branch id: use 1 to 64 ASCII letters, digits, hyphens or underscores"
                .into(),
        );
    }
    if is_reserved_branch_name(&trimmed) {
        return Err(format!(
            "Reserved save branch id \"{trimmed}\": choose another branch name"
        ));
    }
    Ok(Some(trimmed))
}

fn is_reserved_branch_name(lower: &str) -> bool {
    matches!(
        lower,
        "con"
            | "prn"
            | "aux"
            | "nul"
            | "com1"
            | "com2"
            | "com3"
            | "com4"
            | "com5"
            | "com6"
            | "com7"
            | "com8"
            | "com9"
            | "lpt1"
            | "lpt2"
            | "lpt3"
            | "lpt4"
            | "lpt5"
            | "lpt6"
            | "lpt7"
            | "lpt8"
            | "lpt9"
    )
}

fn saves_root(project_id: &str, branch: Option<&str>) -> Result<PathBuf, String> {
    let base = crate::project::data_dir().join("saves");
    match branch.map(normalize_branch).transpose()?.flatten() {
        Some(branch) => Ok(base.join("branches").join(project_id).join(branch)),
        None => Ok(base),
    }
}

/// Where one named slot of a project lives inside `branch` (`None` = original).
pub fn slot_path_in(project_id: &str, branch: Option<&str>, slot: &str) -> Result<PathBuf, String> {
    let dir = saves_root(project_id, branch)?;
    let slot = normalize_slot(slot);
    Ok(if slot == DEFAULT_SLOT {
        dir.join(format!("{project_id}.json"))
    } else {
        dir.join(format!("{project_id}__{slot}.json"))
    })
}

/// Where plugin save blobs live for `project_id` and `branch` (`None` = original).
pub fn plugin_save_dir_in(project_id: &str, branch: Option<&str>) -> Result<PathBuf, String> {
    Ok(saves_root(project_id, branch)?.join(format!("{project_id}.plugins")))
}

/// Where one named slot of a project lives. The default slot is the legacy
/// path above; the rest sit beside it as `{id}__{slot}.json`.
pub fn slot_path(project_id: &str, slot: &str) -> PathBuf {
    slot_path_in(project_id, None, slot).expect("author branch is always valid")
}

/// Every slot with a file on disk inside `branch`, default first then alphabetical.
pub fn list_slots_in(project_id: &str, branch: Option<&str>) -> Result<Vec<String>, String> {
    let dir = saves_root(project_id, branch)?;
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Ok(Vec::new());
    };
    let mut slots = Vec::new();
    let plain = format!("{project_id}.json");
    // A slot may hold a living world and no variables.
    let living = format!("{project_id}.living");
    let prefix = format!("{project_id}__");
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name == plain || name == living {
            slots.push(DEFAULT_SLOT.to_string());
        } else if let Some(rest) = name.strip_prefix(&prefix)
            && let Some(slot) = rest
                .strip_suffix(".json")
                .or_else(|| rest.strip_suffix(".living"))
            && !slot.is_empty()
            && slot == normalize_slot(slot)
        {
            slots.push(slot.to_string());
        }
    }
    slots.sort();
    slots.dedup();
    if let Some(at) = slots.iter().position(|s| s == DEFAULT_SLOT) {
        let default = slots.remove(at);
        slots.insert(0, default);
    }
    Ok(slots)
}

/// Every slot with a file on disk, default first then alphabetical. A
/// missing saves dir reads as none rather than failing the run.
pub fn list_slots(project_id: &str) -> Vec<String> {
    list_slots_in(project_id, None).unwrap_or_default()
}

/// Deletes one named slot's file in `branch`. Answers whether a file was there.
pub fn delete_slot_in(project_id: &str, branch: Option<&str>, slot: &str) -> Result<bool, String> {
    let file = slot_path_in(project_id, branch, slot)?;
    // Refuse an unreadable slot before removing its living world.
    let had_file = read_existing(&file)?.is_some();
    let had_world = crate::living::store::delete(&crate::living::store::dir_for(&file))?;
    if !had_file {
        return Ok(had_world);
    }
    std::fs::remove_file(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    Ok(true)
}

/// Deletes one named slot's file. Answers whether a file was there.
pub fn delete_slot(project_id: &str, slot: &str) -> Result<bool, String> {
    delete_slot_in(project_id, None, slot)
}

/// Only a missing entry starts fresh. A dangling link is still an entry.
fn read_existing(path: &Path) -> Result<Option<SaveData>, String> {
    match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{}: {e}", path.display())),
        Ok(meta) if !meta.is_file() => {
            return Err(format!(
                "{} is not a save file: restore a regular file",
                path.display()
            ));
        }
        Ok(_) => {}
    }
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if !text.trim_start().starts_with('{') {
        return Err(format!(
            "Invalid save at {}: restore a JSON object",
            path.display()
        ));
    }
    serde_json::from_str(&text)
        .map(Some)
        .map_err(|e| format!("{}: {e}", path.display()))
}

pub fn read(path: &Path) -> Result<SaveData, String> {
    Ok(read_existing(path)?.unwrap_or_default())
}

pub fn write(path: &Path, data: &SaveData) -> Result<(), String> {
    // The destination may have become unreadable since Play began.
    read_existing(path)?;
    let json = serde_json::to_string_pretty(data).map_err(|e| e.to_string())?;
    crate::files::write_atomic(path, json)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Mode;

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn ordinary_save_guard_distinguishes_missing_files_from_failed_reads() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("game.json");
        let empty = SaveData::default();
        assert_eq!(read(&file).unwrap(), empty);
        std::fs::write(&file, r#"{"globals":{},"actors":{}}"#).unwrap();
        assert_eq!(read(&file).unwrap(), empty);
        write(&file, &empty).unwrap();
        for bad in ["", "{", "[]", r#"{"actors":null}"#, r#"{"future":1}"#] {
            std::fs::write(&file, bad).unwrap();
            assert!(read(&file).is_err());
            assert!(write(&file, &empty).is_err());
            assert_eq!(std::fs::read_to_string(&file).unwrap(), bad);
        }
        assert!(read(dir.path()).is_err());
        assert!(write(dir.path(), &empty).is_err());
        #[cfg(unix)]
        {
            let link = dir.path().join("dangling.json");
            std::os::unix::fs::symlink(dir.path().join("missing.json"), &link).unwrap();
            assert!(read(&link).is_err());
            assert!(write(&link, &empty).is_err());
            assert!(link.is_symlink());
        }
    }

    #[test]
    fn only_declared_slots_are_restored() {
        let mut project = Project::starter("Save", Mode::TwoD);
        project.create_global("volume").unwrap();
        let actor = project.actors[0].id.clone();
        project.actors[0].graph.create_variable("name").unwrap();
        let variables = Variables::default();
        variables.load(&project);

        let data = SaveData {
            globals: HashMap::from([
                ("volume".to_string(), Evaluated::Number(42.0)),
                ("removed".to_string(), Evaluated::Number(9.0)),
            ]),
            actors: HashMap::from([(
                actor.clone(),
                HashMap::from([("name".to_string(), Evaluated::Text("Ada".to_string()))]),
            )]),
            ..Default::default()
        };
        data.apply(&project, &variables);

        assert_eq!(variables.read(&actor, "volume"), Evaluated::Number(42.0));
        assert_eq!(
            variables.read(&actor, "name"),
            Evaluated::Text("Ada".to_string())
        );
        assert_eq!(variables.read(&actor, "removed"), Evaluated::Number(0.0));
    }

    #[test]
    fn structured_values_round_trip_through_saved_variables() {
        let mut project = Project::starter("Save", Mode::TwoD);
        project.create_global("observation").unwrap();
        let actor = &project.actors[0].id;
        let record = crate::value::typed_from_json(&serde_json::json!({
            "target": {"name": "gate", "bounds": [0.25, 0.4, 0.1, 0.18]},
            "observed": true,
        }))
        .unwrap();
        let variables = Variables::default();
        variables.load(&project);
        variables.write(actor, "observation", record.clone());
        let mut save = SaveData::default();
        assert!(save.capture(&project, &variables.snapshot(), actor, actor, "observation"));

        let loaded: SaveData = serde_json::from_slice(&serde_json::to_vec(&save).unwrap()).unwrap();
        let restored = Variables::default();
        restored.load(&project);
        loaded.apply(&project, &restored);
        assert_eq!(restored.read(actor, "observation"), record);
    }

    #[test]
    fn actor_slots_shadow_globals_when_captured() {
        let mut project = Project::starter("Save", Mode::TwoD);
        project.create_global("score").unwrap();
        let actor = project.actors[0].id.clone();
        project.actors[0].graph.create_variable("score").unwrap();
        let variables = Variables::default();
        variables.load(&project);
        variables.write(&actor, "score", Evaluated::Number(7.0));

        let mut data = SaveData::default();
        assert!(data.capture(&project, &variables.snapshot(), &actor, &actor, "score"));
        assert_eq!(data.actors[&actor]["score"], Evaluated::Number(7.0));
        assert!(!data.globals.contains_key("score"));
    }

    #[test]
    fn clone_values_are_saved_for_the_template_actor() {
        let mut project = Project::starter("Save", Mode::TwoD);
        let actor = project.actors[0].id.clone();
        project.actors[0].graph.create_variable("score").unwrap();
        let variables = Variables::default();
        variables.load(&project);
        variables.copy_actor(&actor, "clone-1");
        variables.write("clone-1", "score", Evaluated::Number(12.0));

        let mut data = SaveData::default();
        assert!(data.capture(&project, &variables.snapshot(), &actor, "clone-1", "score"));
        assert_eq!(data.actors[&actor]["score"], Evaluated::Number(12.0));
        assert!(!data.actors.contains_key("clone-1"));
    }

    #[test]
    fn slot_names_fold_to_file_keys() {
        assert_eq!(normalize_slot(""), "default");
        assert_eq!(normalize_slot("  "), "default");
        assert_eq!(normalize_slot("Slot 1"), "slot-1");
        assert_eq!(normalize_slot("slot:1"), "slot-1");
        assert_eq!(normalize_slot("../evil"), "evil");
        assert_eq!(normalize_slot("default"), "default");
    }

    #[test]
    fn default_slot_keeps_the_legacy_path() {
        assert_eq!(slot_path("game", "default"), path("game"));
        assert_eq!(slot_path("game", ""), path("game"));
        assert!(
            slot_path("game", "Slot 1")
                .to_string_lossy()
                .ends_with("game__slot-1.json")
        );
    }

    #[test]
    fn branch_normalization_folds_case_rejects_reserved_and_refuses_author_fallback() {
        assert_eq!(normalize_branch("Author").unwrap(), None);
        assert_eq!(
            normalize_branch("MyBranch").unwrap().as_deref(),
            Some("mybranch")
        );
        assert!(normalize_branch("CON").is_err());
        assert!(normalize_branch("lpt1").is_err());
        assert!(normalize_branch("../escape").is_err());
        assert!(slot_path_in("game", Some("../escape"), "default").is_err());
        assert!(plugin_save_dir_in("game", Some("CON")).is_err());
        assert!(list_slots_in("game", Some("../escape")).is_err());
    }
}
