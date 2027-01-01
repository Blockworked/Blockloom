//! Examples of how a prop should move (see `blockloom-motion`), as far as a
//! build has to know of them: where they are kept, which values of the
//! project came from one, and whether those may be in a game others get.
//!
//! The numbers themselves are ordinary settings. Nothing in a game says that
//! an example ever was.

use crate::project::Project;
use serde_json::Value;
use std::path::{Path, PathBuf};

/// Where examples are kept in a project, beside what was seen.
pub const DIR: &str = "references/motions";
/// What an example's document is saved as.
pub const EXTENSION: &str = "blockmotion";

/// Every example of a project, by path.
pub fn all(dir: &Path) -> Vec<String> {
    let inside = |folder: PathBuf| {
        let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
        entries.map(|e| e.file_name().to_string_lossy().into_owned())
    };
    let ending = format!(".{EXTENSION}");
    let mut out: Vec<String> = inside(dir.join(DIR))
        .flat_map(|folder| {
            let files = inside(dir.join(DIR).join(&folder));
            files.map(move |file| format!("{DIR}/{folder}/{file}"))
        })
        .filter(|path| path.ends_with(&ending))
        .collect();
    out.sort();
    out
}

/// A setting as the project has it: the component of an actor, or a physics
/// material, and a path into it. With no path it is the whole of it.
pub fn current(
    project: &Project,
    scene: &str,
    actor: &str,
    component: &str,
    id: &str,
    field: &str,
) -> Option<Value> {
    let scene = project.scene(scene)?;
    let own = || {
        let actor = scene.actors.iter().find(|a| a.id == actor)?;
        Some(&actor.components)
    };
    let whole = match component {
        "Rigidbody" => serde_json::to_value(own()?.rigidbody()?),
        "Collider" => serde_json::to_value(own()?.colliders().find(|c| c.id.0 == id)?),
        "Constraint" => serde_json::to_value(own()?.constraints().find(|c| c.id.0 == id)?),
        "Material" => serde_json::to_value(project.physics.materials.get(id)?),
        _ => return None,
    };
    let whole = whole.ok()?;
    if field.is_empty() {
        return Some(whole);
    }
    let found = field.split('.').try_fold(&whole, |at, key| at.get(key));
    // One that isn't written is there and says nothing.
    Some(found.cloned().unwrap_or(Value::Null))
}

/// Whether two settings are the same number, or the same anything.
pub fn same(a: &Value, b: &Value) -> bool {
    match (a.as_f64(), b.as_f64()) {
        (Some(a), Some(b)) => (a - b).abs() <= 1e-5 * a.abs().max(b.abs()).max(1e-3),
        _ => a == b,
    }
}

/// Whether the values that were worked out from a project's examples may be
/// in a game others get. One that somebody has changed since is their own.
pub fn may_leave(project: &Project, dir: &Path) -> Result<(), String> {
    for path in all(dir) {
        // One that can't be read isn't one anybody gave leave for.
        let text = crate::private::text(dir, &path).map_err(|e| format!("{path}: {e}"))?;
        let motion: Value = serde_json::from_str(&text).map_err(|e| format!("{path}: {e}"))?;
        let applied = &motion["applied"];
        if applied.is_null() || motion["leave"]["share"].as_bool() == Some(true) {
            continue;
        }
        let word = |of: &Value, key: &str| of[key].as_str().unwrap_or_default().to_string();
        let (scene, actor) = (word(applied, "scene"), word(applied, "actor"));
        let stands = applied["puts"].as_array().into_iter().flatten().any(|put| {
            let (component, id, field) =
                (word(put, "component"), word(put, "id"), word(put, "field"));
            let now = current(project, &scene, &actor, &component, &id, &field);
            now.is_some_and(|now| same(&now, &put["after"]))
        });
        if stands {
            let name = motion["name"].as_str().unwrap_or(&path);
            return Err(format!(
                "Values worked out from the example \"{name}\" may not leave this computer yet: in the Motion panel, say that they may be in a game others get, or take them back"
            ));
        }
    }
    Ok(())
}
