//! Check an on-disk checkout before normal open can normalize or reindex it.
mod files;
pub(crate) mod json;

use files::Files;

use crate::blocks::InstructionKind;
use crate::components::ActorComponent;
use crate::prefab;
use crate::project::{self, Actor, PROJECT_FILE, ProjectFile, SceneFile};
use crate::resources::{self, INDEX_FILE, ResourceIndex};
use crate::scene::Visual;
use crate::terrain::store;
use crate::value::Value;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

#[derive(Debug, Serialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct Issue {
    pub path: String,
    pub message: String,
}

type Issues = Vec<Issue>;

fn issue(out: &mut Issues, path: &str, message: impl std::fmt::Display) {
    out.push(Issue {
        path: path.into(),
        message: format!("{path}: {message}"),
    });
}

/// Validate the current split-file format. No locks, upgrades or plugin execution.
pub fn validate(dir: &Path) -> Vec<Issue> {
    let mut out = Vec::new();
    let mut files = Files::default();
    files.scan(dir, &mut out);
    let claims = resources(dir, &files, &mut out);
    if files.paths.contains(crate::pipeline::PIPELINE_FILE) {
        files.read::<crate::pipeline::PipelineManifest>(
            dir,
            crate::pipeline::PIPELINE_FILE,
            &mut out,
        );
    }
    for path in ["plugins.json", "plugins.lock"] {
        if files.paths.contains(path) {
            files.read::<serde_json::Value>(dir, path, &mut out);
        }
    }
    if let Some(project) = project_index(dir, &files, &mut out) {
        let check = Check {
            files: &files,
            claims: &claims,
            project: &project,
        };
        check.project(dir, &mut out);
        check.prefabs(dir, &mut out);
    }
    out.sort();
    out.dedup();
    out
}

fn resources(dir: &Path, files: &Files, out: &mut Issues) -> BTreeMap<String, Vec<String>> {
    let mut claims = BTreeMap::<String, Vec<String>>::new();
    if (files.paths.contains(INDEX_FILE) || files.paths.iter().any(|p| resources::indexable(p)))
        && let Some(index) = files.read::<ResourceIndex>(dir, INDEX_FILE, out)
    {
        if index.format != resources::INDEX_FORMAT {
            issue(
                out,
                INDEX_FILE,
                "unsupported index format: use the matching editor",
            );
        }
        for (path, entry) in &index.resources {
            files.require(INDEX_FILE, path, out);
            claims
                .entry(entry.id.clone())
                .or_default()
                .push(path.clone());
        }
        for (id, paths) in &claims {
            if id.trim().is_empty() || paths.len() > 1 {
                issue(
                    out,
                    INDEX_FILE,
                    format!(
                        "invalid or ambiguous resource ID {id:?} on {}: restore the original IDs",
                        paths.join(", ")
                    ),
                );
            }
        }
        for path in &files.paths {
            if resources::indexable(path) && !index.resources.contains_key(path) {
                issue(
                    out,
                    INDEX_FILE,
                    format!("{path} has no resource ID: include its index entry"),
                );
            }
        }
    }
    claims
}

fn project_index(dir: &Path, files: &Files, out: &mut Issues) -> Option<ProjectFile> {
    let raw = files.read::<serde_json::Value>(dir, PROJECT_FILE, out)?;
    if raw["id"].as_str().is_none_or(|id| id.trim().is_empty()) {
        issue(
            out,
            PROJECT_FILE,
            "missing project ID: restore the original identity",
        );
    }
    if raw["scenes"].as_array().is_none_or(|scenes| {
        scenes.iter().any(|s| {
            s.get("path").is_none() || s.get("actors").is_some() || s.get("world").is_some()
        })
    }) {
        issue(
            out,
            PROJECT_FILE,
            "embedded or mixed scenes: check a current split-file project copy",
        );
        return None;
    }
    match serde_json::from_value(raw) {
        Ok(project) => Some(project),
        Err(e) => {
            issue(
                out,
                PROJECT_FILE,
                format!("invalid project ({e}): restore a valid index"),
            );
            None
        }
    }
}

struct Check<'a> {
    files: &'a Files,
    claims: &'a BTreeMap<String, Vec<String>>,
    project: &'a ProjectFile,
}

impl Check<'_> {
    fn prefabs(&self, dir: &Path, out: &mut Issues) {
        for path in self.files.paths.iter().filter(|p| prefab::is_prefab(p)) {
            let Some(file) = self.files.read::<prefab::PrefabFile>(dir, path, out) else {
                continue;
            };
            if file.format > prefab::FORMAT {
                issue(
                    out,
                    path,
                    "unsupported prefab format: use the matching editor",
                );
            }
            let mut actors = file.children;
            actors.push(file.actor);
            self.actors(path, &actors, out);
        }
    }

    fn project(&self, dir: &Path, out: &mut Issues) {
        let project = self.project;
        if let Err(error) = project.physics.check_version() {
            issue(out, PROJECT_FILE, error);
        }
        if !project.icon.is_empty() {
            self.files.require(PROJECT_FILE, &project.icon, out);
        }
        let mut ids = HashSet::new();
        let mut paths = HashSet::new();
        let mut names = HashSet::new();
        for scene in &project.scenes {
            if !names.insert(scene.name.to_ascii_lowercase()) {
                issue(
                    out,
                    PROJECT_FILE,
                    format!(
                        "ambiguous scene name {:?}: choose distinct names for scene switches",
                        scene.name
                    ),
                );
            }
            if scene.id.trim().is_empty() || !ids.insert(&scene.id) {
                issue(
                    out,
                    PROJECT_FILE,
                    format!(
                        "invalid or duplicate scene ID {:?}: restore unique scene IDs",
                        scene.id
                    ),
                );
            }
            if !scene.path.starts_with("assets/")
                || !project::is_scene_asset(&scene.path)
                || !paths.insert(&scene.path)
            {
                issue(
                    out,
                    PROJECT_FILE,
                    format!(
                        "invalid or repeated scene path {:?}: give each scene its own .blockscene file under assets/",
                        scene.path
                    ),
                );
                continue;
            }
            let Some(file) = self.files.read::<SceneFile>(dir, &scene.path, out) else {
                continue;
            };
            if file.id != scene.id {
                issue(
                    out,
                    &scene.path,
                    format!(
                        "scene ID {} disagrees with {} in {PROJECT_FILE}: restore the matching pair",
                        file.id, scene.id
                    ),
                );
            }
            if file.format != project::SCENE_FORMAT {
                issue(
                    out,
                    &scene.path,
                    "unsupported scene format: use the matching editor",
                );
            }
            if file.components.is_some() && file.world.is_some() {
                issue(
                    out,
                    &scene.path,
                    "both components and world are present: resolve the scene format",
                );
            }
            let stem = project::scene_name_for_path(&scene.path);
            if stem != scene.id && stem != scene.name {
                issue(
                    out,
                    PROJECT_FILE,
                    format!(
                        "{} opens as {stem:?}: update the scene name and its switches",
                        scene.path
                    ),
                );
            }
            if let Some(components) = &file.components {
                let mut kinds = HashSet::new();
                for component in &components.0 {
                    if !kinds.insert(component.name()) {
                        issue(
                            out,
                            &scene.path,
                            format!(
                                "duplicate {} component: choose one set of scene settings",
                                component.name()
                            ),
                        );
                    }
                }
            }
            let saved = project::Scene::from_file(file);
            if let Some(link) = &saved.world.environment {
                self.link(&scene.path, link, out);
            }
            self.actors(&scene.path, &saved.actors, out);
            for actor in &saved.actors {
                if let Some(crate::scene::Visual::Model { path, .. }) = actor.visual()
                    && store::mesh_name(path).is_some()
                {
                    self.files.require(&scene.path, path, out);
                }
            }
            for terrain in saved.actors.iter().filter_map(|a| a.components.terrain()) {
                let places: HashSet<&str> =
                    terrain.scatter.iter().map(|s| s.placed.as_str()).collect();
                for grid in store::names(terrain) {
                    if places.contains(grid) {
                        self.files
                            .require(&scene.path, &store::spots_path(grid), out);
                        continue;
                    }
                    let path = format!("terrain/{grid}.json");
                    if let Some(manifest) = self.files.read::<store::Manifest>(dir, &path, out) {
                        if manifest.tile != store::TILE
                            || manifest.side == 0
                            || manifest.tiles.len() as u64
                                != u64::from(manifest.side.div_ceil(store::TILE)).pow(2)
                        {
                            issue(
                                out,
                                &path,
                                "invalid terrain tile table: restore the grid manifest",
                            );
                        }
                        for tile in manifest.tiles {
                            self.files
                                .require(&path, &format!("terrain/{tile}.tile"), out);
                        }
                    }
                }
            }
        }
        for (field, id) in [
            ("active_scene", &project.active_scene),
            ("default_scene", &project.default_scene),
        ] {
            if !ids.contains(id) {
                issue(
                    out,
                    PROJECT_FILE,
                    format!("{field} {id:?} is missing: choose an indexed scene"),
                );
            }
        }
    }

    fn link(&self, file: &str, link: &crate::linked::AssetLink, out: &mut Issues) {
        let source = &link.source;
        if source.id.is_empty() {
            self.files.require(file, &source.path, out);
        } else {
            match self.claims.get(&source.id).map(Vec::as_slice) {
                Some([path]) if !source.path.is_empty() && path != &source.path => {
                    issue(
                        out,
                        file,
                        format!(
                            "{} points to {} but {} names {path}: review the asset move",
                            source.id, source.path, INDEX_FILE
                        ),
                    );
                }
                None => issue(
                    out,
                    file,
                    format!(
                        "unknown resource ID {}: restore its entry in {INDEX_FILE}",
                        source.id
                    ),
                ),
                _ => {}
            }
        }
    }

    fn actors(&self, file: &str, actors: &[Actor], out: &mut Issues) {
        let mut ids = HashSet::new();
        let mut parents = HashMap::new();
        for actor in actors {
            if actor.id.trim().is_empty() || !ids.insert(actor.id.as_str()) {
                issue(
                    out,
                    file,
                    format!(
                        "invalid or duplicate actor ID {:?} on {}: restore unique IDs",
                        actor.id, actor.name
                    ),
                );
            }
            if let Some(parent) = actor.parent() {
                parents.insert(actor.id.clone(), parent.to_string());
            }
        }
        for actor in actors {
            let name = &actor.name;
            if let Some(parent) = actor.parent()
                && (!ids.contains(parent) || project::reaches(&parents, parent, &actor.id))
            {
                issue(
                    out,
                    file,
                    format!(
                        "{name} has missing or cyclic parent {parent}: restore the parent or detach the actor"
                    ),
                );
            }
            if let Some(Visual::Image { path, .. } | Visual::Model { path, .. }) =
                actor.components.visual()
            {
                self.files.require(file, path, out);
            }
            if let Some(Visual::Tilemap { tilemap }) = actor.visual()
                && !tilemap.tileset.is_empty()
            {
                self.files.require(file, &tilemap.tileset, out);
            }
            if let Some(m) = actor.components.material() {
                for path in [
                    &m.albedo_texture,
                    &m.normal_texture,
                    &m.roughness_texture,
                    &m.detail.macro_texture,
                    &m.detail.detail_texture,
                ] {
                    if !path.is_empty() {
                        self.files.require(file, path, out);
                    }
                }
            }
            for path in actor.components.scripts() {
                self.files.require(file, path, out);
            }
            for component in actor.components.iter() {
                match component {
                    ActorComponent::Prefab { prefab: link }
                    | ActorComponent::Material {
                        source: Some(link), ..
                    } => {
                        self.link(file, link, out);
                        if !link.instance.is_empty() && !ids.contains(link.instance.as_str()) {
                            issue(
                                out,
                                file,
                                format!(
                                    "{name} has no prefab root {}: restore the instance",
                                    link.instance
                                ),
                            );
                        }
                    }
                    ActorComponent::Joint { joint }
                        if !joint.target.is_empty() && !ids.contains(joint.target.as_str()) =>
                    {
                        issue(
                            out,
                            file,
                            format!(
                                "{name} has missing joint target {}: restore or retarget the joint",
                                joint.target
                            ),
                        )
                    }
                    ActorComponent::DeformableSurface { surface }
                        if !surface.target.is_empty() && !ids.contains(surface.target.as_str()) =>
                    {
                        issue(
                            out,
                            file,
                            format!(
                                "{name} has missing cloth pin target {}: restore it or retarget the pins",
                                surface.target
                            ),
                        )
                    }
                    ActorComponent::Constraint { constraint }
                        if !constraint.target.is_empty()
                            && !ids.contains(constraint.target.as_str()) =>
                    {
                        issue(
                            out,
                            file,
                            format!(
                                "{name} has missing constraint target {}: restore or retarget the constraint",
                                constraint.target
                            ),
                        )
                    }
                    _ => {}
                }
            }
            let mut blocks = HashSet::new();
            actor.graph.walk_instructions(&mut |block| {
                if block.id.is_empty() || !blocks.insert(block.id.clone()) {
                    issue(out, file, format!("{name} has invalid or duplicate block ID {:?}: restore unique block IDs", block.id));
                }
                if let InstructionKind::SwitchScene { scene: Value::Text { value }, .. } = &block.kind
                    && !self.project.scenes.iter().any(|s| s.name.eq_ignore_ascii_case(value.trim())) {
                    issue(out, file, format!("{name} switches to missing scene {value:?}: restore it or update the block"));
                }
            });
        }
    }
}
