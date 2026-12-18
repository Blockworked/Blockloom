//! The source asset carries its graph so copies work without a sidecar.
//! Keep previous assets intact for undo, other actors and hand-written edits.
use blockloom_app::Backend;
use blockloom_core::{
    assets,
    material::{GraphNode, ShaderGraph, check_surface_wesl},
    project::folder_name,
};
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
};

const PREFIX: &str = "// Blockloom ShaderGraph v1: ";
const MAX_BYTES: u64 = 128 * 1024;

fn source(graph: &ShaderGraph) -> Result<String, String> {
    if graph.nodes.len() > 128 {
        return Err(
            "Shader graphs support up to 128 nodes. Remove some nodes and try again.".into(),
        );
    }
    if graph.nodes.iter().any(
        |node| matches!(node, GraphNode::Const { color } if color.iter().any(|v| !v.is_finite())),
    ) {
        return Err("Use finite numbers for the shader colors.".into());
    }
    let body = graph.to_wesl_asset()?;
    let metadata = serde_json::to_string(graph).map_err(|e| e.to_string())?;
    Ok(format!("{PREFIX}{metadata}\n{body}"))
}

pub(crate) fn read_shader(project: &Path, path: &str) -> Result<String, String> {
    if !path.ends_with(".wesl") || assets::normalize(path).as_deref() != Some(path) {
        return Err("Choose a project-relative .wesl file.".into());
    }
    let root = project.canonicalize().map_err(|e| e.to_string())?;
    let file = root.join(path);
    if file.canonicalize().map_err(|e| e.to_string())? != file || !file.is_file() {
        return Err("Choose a regular shader file inside the project.".into());
    }
    let mut contents = String::new();
    File::open(&file)
        .and_then(|f| f.take(MAX_BYTES + 1).read_to_string(&mut contents))
        .map_err(|e| format!("Could not read {path}: {e}"))?;
    if contents.len() as u64 > MAX_BYTES {
        return Err("Choose a shader file up to 128 KiB.".into());
    }
    Ok(contents)
}

pub(crate) fn load(project: &Path, path: &str) -> Result<ShaderGraph, String> {
    let contents = read_shader(project, path)?;
    let metadata = contents
        .strip_prefix(PREFIX)
        .and_then(|s| s.split_once('\n'))
        .ok_or("This file has no Blockloom shader graph. Edit its WESL directly.")?
        .0;
    let graph: ShaderGraph = serde_json::from_str(metadata)
        .map_err(|e| format!("Could not read the shader graph: {e}"))?;
    if source(&graph)? != contents {
        return Err(
            "This shader was edited outside the graph editor. Keep editing the WESL directly."
                .into(),
        );
    }
    Ok(graph)
}

fn shader_dir(project: &Path) -> Result<PathBuf, String> {
    let mut dir = project.canonicalize().map_err(|e| e.to_string())?;
    // Check each level before creating anything beneath it, including junctions.
    for name in ["assets", "shaders"] {
        dir.push(name);
        if let Err(e) = fs::create_dir(&dir)
            && e.kind() != ErrorKind::AlreadyExists
        {
            return Err(format!("Could not create {}: {e}", dir.display()));
        }
        if dir.canonicalize().map_err(|e| e.to_string())? != dir || !dir.is_dir() {
            return Err(format!(
                "Use a project folder without links for {}.",
                dir.display()
            ));
        }
    }
    Ok(dir)
}

fn write_asset(project: &Path, actor: &str, contents: &str) -> Result<(String, PathBuf), String> {
    let dir = shader_dir(project)?;
    let stem = folder_name(&actor.chars().take(40).collect::<String>());
    for index in 1..=10_000 {
        let file = format!("{stem} Graph {index}.wesl");
        let path = dir.join(&file);
        let mut output = match File::create_new(&path) {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("Could not create {file}: {e}")),
        };
        if let Err(e) = output
            .write_all(contents.as_bytes())
            .and_then(|_| output.sync_all())
        {
            drop(output);
            let _ = fs::remove_file(&path);
            return Err(format!("Could not save {file}: {e}"));
        }
        return Ok((format!("assets/shaders/{file}"), path));
    }
    Err("No free graph filename. Rename the actor and try again.".into())
}

pub(crate) fn dispatch(backend: &Backend, name: &str, mut args: Value) -> Result<Value, String> {
    let Some(value) = args
        .as_object_mut()
        .and_then(|map| map.remove("_shader_graph"))
    else {
        return backend.dispatch(name, args);
    };
    if !matches!(name, "add_actor_component" | "set_actor_component")
        || (name == "set_actor_component" && args["name"] != "Material")
        || args["component"]["component"] != "Material"
        || !args["component"]["material"].is_object()
    {
        return Err("A shader graph needs a Material component.".into());
    }
    let graph: ShaderGraph =
        serde_json::from_value(value).map_err(|e| format!("Invalid graph: {e}"))?;
    let contents = source(&graph)?;
    let state = backend.dispatch("get_state", json!({}))?;
    let project = state["project_path"]
        .as_str()
        .filter(|p| !p.is_empty())
        .ok_or("Open a project before saving a shader graph.")?;
    let dim3 = match state["project"]["world"]["mode"].as_str() {
        Some("ThreeD") => true,
        Some("TwoD") => false,
        _ => return Err("Reopen the scene to determine its dimension.".into()),
    };
    let actor = state["project"]["actors"]
        .as_array()
        .and_then(|actors| {
            actors
                .iter()
                .find(|a| a["id"] == args["actorId"] && a["id"].is_string())
        })
        .ok_or("The actor is no longer in this scene. Select another actor.")?;
    let effect = &mut args["component"]["material"]["shader"];
    if effect.is_null() {
        *effect = json!({});
    }
    let effect = effect
        .as_object_mut()
        .ok_or("Reopen Material to enable a custom shader.")?;
    check_surface_wesl(&contents, dim3)?;
    let (relative, path) = write_asset(
        Path::new(project),
        actor["name"].as_str().unwrap_or("Actor"),
        &contents,
    )?;
    effect.insert("source".into(), relative.into());
    match backend.dispatch(name, args) {
        Ok(result) => Ok(result),
        Err(error) => {
            if let Err(e) = fs::remove_file(&path) {
                return Err(format!(
                    "{error} Could not remove the new shader {}: {e}",
                    path.display()
                ));
            }
            Err(error)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blockloom_app::AppHandle;
    use blockloom_core::material::{GraphEffect, SurfaceMaterial};

    #[test]
    fn reload_only_recognizes_exact_generated_assets() {
        let folder = tempfile::tempdir().unwrap();
        let graph = GraphEffect::default().starter_graph();
        let text = source(&graph).unwrap();
        for dim3 in [false, true] {
            check_surface_wesl(&text, dim3).unwrap();
        }
        let (first, full) = write_asset(folder.path(), "../../Actor", &text).unwrap();
        assert!(first.starts_with("assets/shaders/"));
        assert_eq!(load(folder.path(), &first).unwrap(), graph);
        let (second, _) = write_asset(folder.path(), "../../Actor", &text).unwrap();
        assert_ne!(first, second);
        for edited in [
            graph.to_wesl_asset().unwrap(),
            text.replace(" v1:", " v2:"),
            text.replace("graph_main(", "my_function("),
            format!("{text}// user changes"),
            format!("{PREFIX}{{}}\n{text}"),
        ] {
            fs::write(&full, &edited).unwrap();
            assert!(load(folder.path(), &first).is_err());
            assert_eq!(fs::read_to_string(&full).unwrap(), edited);
        }
        for invalid in [
            "../outside.wesl",
            "/outside.wesl",
            "assets/../file.wesl",
            "C:/file.wesl",
            "shader.json",
        ] {
            assert!(load(folder.path(), invalid).is_err());
        }
    }

    #[test]
    fn graphs_are_bounded_before_recursive_validation() {
        let mut graph = ShaderGraph {
            nodes: vec![GraphNode::Base; 128],
            output: 127,
        };
        assert!(source(&graph).is_ok());
        graph.nodes.push(GraphNode::Uv);
        assert!(source(&graph).is_err());
        graph.nodes = vec![GraphNode::X { x: 0 }];
        graph.output = 0;
        assert!(source(&graph).is_err());
        assert!(source(&ShaderGraph::solid([f32::INFINITY; 4])).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn links_cannot_redirect_generated_assets_outside_the_project() {
        use std::os::unix::fs::symlink;
        let root = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let text = source(&ShaderGraph::solid([1.; 4])).unwrap();
        fs::write(other.path().join("graph.wesl"), &text).unwrap();
        symlink(other.path(), root.path().join("assets")).unwrap();
        assert!(write_asset(root.path(), "Actor", &text).is_err());
        assert!(!other.path().join("shaders").exists());
        assert!(load(root.path(), "assets/graph.wesl").is_err());
    }

    #[test]
    fn fresh_material_assets_survive_undo_and_failed_edits_leave_no_files() {
        const CHILD: &str = "BLOCKLOOM_GRAPH_ASSET_TEST";
        let Some(dir) = std::env::var_os(CHILD) else {
            let temp = tempfile::tempdir().unwrap();
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    std::thread::current().name().unwrap(),
                    "--nocapture",
                ])
                .current_dir(temp.path())
                .env(CHILD, temp.path())
                .env("HOME", temp.path())
                .env("BLOCKLOOM_DATA_DIR", temp.path().join("data"))
                .status()
                .unwrap();
            assert!(status.success());
            assert!(temp.path().join("Paint/assets/shaders").is_dir());
            return;
        };
        let root = Path::new(&dir);
        let backend = Backend::start(AppHandle::new(|_| {}));
        let run = |name: &str, args: Value| dispatch(&backend, name, args).unwrap();
        run(
            "create_project",
            json!({"name":"Paint","mode":"TwoD","location":root}),
        );
        run("add_actor", json!({"name":"Hero","shape":"Circle"}));
        let state = || run("get_state", json!({}));
        let id = state()["selected_actor"].clone();
        let project = root.join("Paint");
        let path = || {
            let s = state();
            let actor = s["project"]["actors"]
                .as_array()
                .unwrap()
                .iter()
                .find(|a| a["id"] == id)
                .unwrap();
            let material = actor["components"]
                .as_array()
                .unwrap()
                .iter()
                .find(|c| c["component"] == "Material")
                .unwrap();
            material["material"]["shader"]["source"]
                .as_str()
                .unwrap()
                .to_string()
        };
        let first = ShaderGraph::solid([0.1, 0.7, 0.5, 1.]);
        let second = ShaderGraph::solid([1., 0.2, 0.3, 1.]);
        let mut args = json!({"actorId":id,"component":{"component":"Material","material":SurfaceMaterial::default()},"_shader_graph":first});
        run("add_actor_component", args.clone());
        let original = path();
        assert_eq!(load(&project, &original).unwrap(), first);
        args["name"] = "Material".into();
        args["_shader_graph"] = json!(second);
        run("set_actor_component", args.clone());
        let next = path();
        assert_ne!(next, original);
        assert_eq!(load(&project, &next).unwrap(), second);
        run("undo", json!({}));
        assert_eq!(path(), original);
        assert_eq!(load(&project, &original).unwrap(), first);
        run("redo", json!({}));
        assert_eq!(path(), next);
        args["component"]["material"]["roughness"] = "invalid".into();
        assert!(dispatch(&backend, "set_actor_component", args).is_err());
        assert_eq!(
            fs::read_dir(project.join("assets/shaders"))
                .unwrap()
                .count(),
            2
        );
        run("save_project", json!({}));
        run("close_project", json!({}));
        run("open_project", json!({"path":project}));
        assert_eq!(load(&project, &path()).unwrap(), second);
    }
}
