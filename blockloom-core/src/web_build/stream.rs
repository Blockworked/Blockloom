//! Hosted builds. Each file ships once, either at startup or with one later scene.

use super::{Page, archive};
use crate::{assets, pack::GamePack, resources::ResourceIndex, script, vfs};
use aho_corasick::AhoCorasick;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

type Files = Vec<(String, Vec<u8>)>;

#[derive(Serialize)]
struct Part {
    file: String,
    bytes: usize,
}

#[derive(Serialize)]
struct Scene {
    name: String,
    part: Part,
    files: BTreeMap<String, usize>,
}

/// What a host needs to open rooms for a game.
#[derive(Serialize)]
struct Online {
    players: usize,
}

#[derive(Serialize)]
struct Manifest {
    version: u32,
    boot: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    online: Option<Online>,
    player: Part,
    opening: Part,
    scenes: BTreeMap<String, Scene>,
}

/// The most players a hosted room seats.
const ROOM_SEATS: usize = 8;

/// Online play needs the project's multiplayer setting and a plugin that
/// exports the room entry points (`blockloom_engine::export_room!`).
fn online(pack: &GamePack, glue: &str) -> Option<Online> {
    let settings = &pack.project.multiplayer;
    (settings.enabled && glue.contains("export function room_open(")).then(|| Online {
        players: (settings.max_guests + 1).clamp(2, ROOM_SEATS),
    })
}

fn media(path: &str) -> bool {
    path.starts_with("assets/")
        && assets::normalize(path).as_deref() == Some(path)
        && matches!(
            assets::kind_of(path),
            assets::AssetKind::Audio | assets::AssetKind::Image | assets::AssetKind::Model
        )
}

fn owners(
    pack: &GamePack,
    index: &ResourceIndex,
    files: &Files,
    shared: &[String],
) -> Result<BTreeMap<String, String>, String> {
    let project = &pack.project;
    let boot = project.boot_scene_id();
    let ids: BTreeSet<_> = project.scenes.iter().map(|scene| &scene.id).collect();
    if !ids.contains(&boot) || ids.len() != project.scenes.len() {
        return Err("Invalid scene IDs: assign unique IDs and choose a start scene".into());
    }
    let under = |path: &str, root: &str| {
        path == root
            || path
                .strip_prefix(root)
                .is_some_and(|rest| rest.starts_with('/'))
    };
    for root in shared {
        if !under(root, "assets")
            || assets::normalize(root).as_ref() != Some(root)
            || !files.iter().any(|(path, _)| under(path, root))
        {
            return Err(format!(
                "Unknown shared asset {root}: use a shipped assets/ path or folder"
            ));
        }
    }
    if project.systems.iter().any(|s| s.enabled) || ids.len() == 1 {
        return Ok(BTreeMap::new());
    }
    // An undeclared plugin can open any asset. Read only the verified, shipped manifest.
    let mut plugin_paths = Vec::new();
    let mut missing = project.plugin_ids();
    for plugin in &pack.plugins {
        let path = format!("{}/plugin.json", plugin.dir);
        let declaration = files
            .iter()
            .find(|(p, _)| p == &path)
            .and_then(|(_, bytes)| std::str::from_utf8(bytes).ok())
            .and_then(|text| blockloom_plugin_api::manifest::PluginManifest::from_json(text).ok())
            .filter(|m| m.id == plugin.id && m.validate().is_ok())
            .and_then(|m| m.web_assets);
        let Some(declaration) = declaration else {
            return Ok(BTreeMap::new());
        };
        plugin_paths.extend(declaration.shared);
        missing.remove(&plugin.id);
    }
    if !missing.is_empty() {
        return Ok(BTreeMap::new());
    }
    // External model files can name textures relative to the model.
    let models = files
        .iter()
        .any(|(path, _)| assets::kind_of(path) == assets::AssetKind::Model);
    let mut patterns = Vec::new();
    let mut paths = Vec::new();
    for (path, _) in files {
        if !media(path)
            || shared
                .iter()
                .chain(&plugin_paths)
                .any(|root| under(path, root))
            || (models && assets::kind_of(path) == assets::AssetKind::Image)
        {
            continue;
        }
        patterns.push(path.as_str());
        paths.push(path);
        if let Some(id) = index.id_of(path).filter(|id| !id.is_empty()) {
            patterns.push(id);
            paths.push(path);
        }
    }
    if paths.is_empty() {
        return Ok(BTreeMap::new());
    }
    let matcher =
        AhoCorasick::new(patterns).map_err(|e| format!("Cannot index scene assets: {e}"))?;
    let mut uses = BTreeMap::<String, BTreeSet<String>>::new();
    let mut record = |id: &str, bytes: &[u8]| {
        for hit in matcher.find_overlapping_iter(bytes) {
            uses.entry(paths[hit.pattern().as_usize()].clone())
                .or_default()
                .insert(id.to_owned());
        }
    };
    let mut document = serde_json::to_value(project).map_err(|e| e.to_string())?;
    // The top-level world and actors mirror the editor selection, which may not be the boot scene.
    let scenes = document["scenes"].take();
    document["world"].take();
    document["actors"].take();
    fn strings(value: &serde_json::Value, visit: &mut impl FnMut(&[u8])) {
        match value {
            serde_json::Value::String(text) => visit(text.as_bytes()),
            serde_json::Value::Array(items) => items.iter().for_each(|item| strings(item, visit)),
            serde_json::Value::Object(items) => {
                items.values().for_each(|item| strings(item, visit))
            }
            _ => {}
        }
    }
    strings(&document, &mut |bytes| record(&boot, bytes));
    let mut modules = BTreeMap::<String, BTreeSet<&str>>::new();
    for (i, scene) in project.scenes.iter().enumerate() {
        strings(&scenes[i], &mut |bytes| record(&scene.id, bytes));
        for relative in scene.actors.iter().flat_map(|a| a.components.scripts()) {
            let module =
                script::library_path_for(Path::new(""), relative, Some(script::WEB_TARGET));
            if let Some(file) = module.file_name() {
                let path = vfs::key(&script::build_dir(Path::new("")).join(file));
                modules.entry(path).or_default().insert(&scene.id);
            }
        }
    }
    for (path, bytes) in files {
        if let Some(scenes) = modules.remove(path) {
            for id in scenes {
                record(id, bytes);
            }
        } else if path != "game.pack" && !media(path) {
            // UI, materials, prefabs and other shared documents may also read these files.
            record(&boot, bytes);
        }
    }
    if !modules.is_empty() {
        // A component may spread its literals across several linked modules.
        return Ok(BTreeMap::new());
    }
    Ok(uses
        .into_iter()
        .filter_map(|(path, scenes)| {
            if scenes.len() == 1 && !scenes.contains(&boot) {
                Some((path, scenes.into_iter().next()?))
            } else {
                None
            }
        })
        .collect())
}

pub(crate) fn write(
    page: Page<'_>,
    pack: &GamePack,
    project_dir: &Path,
    dir: &Path,
    shared: &[String],
) -> Result<(String, u64), String> {
    let owners = owners(pack, &ResourceIndex::load(project_dir), &page.files, shared)?;
    let mut opening = Vec::new();
    let mut later = BTreeMap::<String, Files>::new();
    for (path, bytes) in page.files {
        if let Some(id) = owners.get(&path) {
            later.entry(id.clone()).or_default().push((path, bytes));
        } else {
            opening.push((format!("game/{path}"), bytes));
        }
    }
    let glue = String::from_utf8_lossy(&page.player_glue);
    if !later.is_empty()
        && (!glue.contains("configure_scene_assets") || !glue.contains("mount_scene_assets"))
    {
        return Err("Web player lacks scene streaming: restage it with just web-player".into());
    }
    let worker = super::classic_glue(&glue)?;
    let mut size = 0;
    let mut save = |kind: &str, entries: Files| -> Result<Part, String> {
        crate::build_control::check()?;
        let expanded: u64 = entries
            .iter()
            .map(|(path, data)| (path.len() + data.len() + 8) as u64)
            .sum();
        if expanded > 512 * 1024 * 1024 {
            return Err(format!(
                "The {kind} pack expands past 512 MiB: reduce its assets"
            ));
        }
        let data = archive(&entries)?;
        let hash = Sha256::digest(&data);
        let file = format!("{kind}-{hash:x}.pack");
        std::fs::write(dir.join(&file), &data).map_err(|e| format!("{file}: {e}"))?;
        size += data.len() as u64;
        Ok(Part {
            file,
            bytes: data.len(),
        })
    };
    let mut manifest = Manifest {
        version: 1,
        boot: pack.project.boot_scene_id(),
        online: online(pack, &glue),
        player: save(
            "player",
            vec![
                (super::ENTRY_GLUE.into(), page.player_glue),
                (super::ENTRY_WORKER_GLUE.into(), worker.into_bytes()),
                (super::ENTRY_WASM.into(), page.player_wasm),
            ],
        )?,
        opening: save("opening", opening)?,
        scenes: BTreeMap::new(),
    };
    for (id, entries) in later {
        let files = entries
            .iter()
            .map(|(path, data)| (path.clone(), data.len()))
            .collect();
        let name = pack.project.scene(&id).expect("indexed scene").name.clone();
        let part = save("scene", entries)?;
        manifest.scenes.insert(id, Scene { name, part, files });
    }
    let json = serde_json::to_vec(&manifest).map_err(|e| e.to_string())?;
    std::fs::write(dir.join("scenes.json"), &json).map_err(|e| format!("scenes.json: {e}"))?;
    size += json.len() as u64;
    let html = super::render(page.title, page.icon, "scenes.json");
    Ok((html, size))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        components::ActorComponent,
        project::{Actor, Project},
        scene::{Mode, Visual},
    };

    fn image(path: &str) -> Actor {
        Actor::new(
            "sprite",
            Visual::Image {
                path: path.into(),
                size: [32., 32.],
            },
        )
    }

    #[test]
    fn rooms_need_the_setting_and_a_player_that_can_join_them() {
        let glue = "export function room_open(seat, saved) {}";
        let mut pack = GamePack::new(Project::starter("Pond", Mode::TwoD));
        let seats = |pack: &GamePack, glue| online(pack, glue).map(|o| o.players);
        assert_eq!(seats(&pack, glue), None);
        pack.project.multiplayer.enabled = true;
        assert_eq!(seats(&pack, "export function start() {}"), None);
        for (guests, players) in [(1, 2), (3, 4), (16, 8)] {
            pack.project.multiplayer.max_guests = guests;
            assert_eq!(seats(&pack, glue), Some(players));
        }
    }

    #[test]
    fn only_media_exclusive_to_a_later_scene_can_move() {
        let mut project = Project::starter("Pond", Mode::TwoD);
        let mut index = ResourceIndex::default();
        let id = index.entry("assets/key.png").id.clone();
        project.icon = "assets/icon.png".into();
        project.actors.push(image("assets/common.png"));
        let first = project.add_scene("One", None);
        for path in [
            "assets/common.png",
            "assets/icon.png",
            "assets/ui.png",
            "assets/levels.png",
            &id,
        ] {
            project.actors.push(image(path));
        }
        let second = project.add_scene("Two", None);
        project.actors.push(image("assets/levels.png"));
        project.actors.push(image("assets/second.png"));
        let mut files: Files = ["common", "key", "icon", "levels", "ui", "unknown", "second"]
            .map(|name| (format!("assets/{name}.png"), vec![1]))
            .into();
        files.push(("assets/menu.blockui".into(), b"assets/ui.png".to_vec()));
        let pack = GamePack::new(project);
        let expected = BTreeMap::from([
            ("assets/key.png".to_string(), first),
            ("assets/second.png".to_string(), second),
        ]);
        assert_eq!(owners(&pack, &index, &files, &[]).unwrap(), expected);
        assert!(
            owners(&pack, &index, &files, &["assets".into()])
                .unwrap()
                .is_empty()
        );
        assert!(owners(&pack, &index, &files, &["assets/missing".into()]).is_err());
    }

    #[test]
    fn declared_plugins_keep_shared_roots_and_allow_scene_local_media() {
        let mut project = Project::starter("Pond", Mode::TwoD);
        let lake = project.add_scene("Lake", None);
        project.actors.push(image("assets/fish.png"));
        project.actors.push(image("assets/textures/tile.png"));
        let mut pack = GamePack::new(project);
        pack.plugins.push(crate::pack::PackedPlugin {
            id: "org.example.pond".into(),
            version: "1.0.0".into(),
            dir: "plugins/org.example.pond".into(),
            tier: "data".into(),
            hash: String::new(),
            files: vec![],
        });
        let index = ResourceIndex::default();
        let mut files = vec![
            ("assets/fish.png".into(), vec![1]),
            ("assets/textures/tile.png".into(), vec![2]),
        ];
        assert!(owners(&pack, &index, &files, &[]).unwrap().is_empty());
        files.push(("plugins/org.example.pond/plugin.json".into(), br#"{"format":1,"name":"Pond","id":"org.example.pond","version":"1.0.0","engine":"*","web_assets":{"shared":["assets/textures"]}}"#.to_vec()));
        assert_eq!(
            owners(&pack, &index, &files, &[]).unwrap(),
            BTreeMap::from([("assets/fish.png".into(), lake)])
        );
    }

    #[test]
    fn script_literals_follow_the_attachment_and_opaque_readers_keep_the_full_pack() {
        let mut project = Project::starter("Pond", Mode::TwoD);
        let boot = project.boot_scene_id();
        let id = project.add_scene("Lake", None);
        let mut actor = Actor::blank("Duck", Mode::TwoD);
        actor.components.insert(ActorComponent::Script {
            path: "assets/scripts/Quack.rs".into(),
        });
        project.actors.push(actor.clone());
        let mut pack = GamePack::new(project);
        let files = vec![
            ("assets/sounds/call.wav".into(), vec![1]),
            (
                ".blockloom/build/quack.wasm".into(),
                b"\0assets/sounds/call.wav\xff".to_vec(),
            ),
        ];
        let index = ResourceIndex::default();
        assert_eq!(
            owners(&pack, &index, &files, &[]).unwrap()["assets/sounds/call.wav"],
            id
        );
        assert!(
            owners(&pack, &index, &files, &["assets/sounds".into()])
                .unwrap()
                .is_empty()
        );
        pack.project.set_active_scene(&boot).unwrap();
        pack.project.actors.push(actor);
        assert!(owners(&pack, &index, &files, &[]).unwrap().is_empty());
        pack.project.actors.pop();
        pack.project.systems.push(crate::systems::GameSystem::new(
            "world",
            "assets/scripts/system.rs",
        ));
        assert!(owners(&pack, &index, &files, &[]).unwrap().is_empty());
    }
}
