//! Real project folders, real Git, no remote or user library.
use blockloom_app::{AppHandle, Backend};
use blockloom_core::{
    blocks::{Instruction, InstructionKind, Strand},
    checkout, pipeline, prefab,
    project::{self, Project},
    resources::{ResourceIndex, ResourceRef},
    scene::Mode,
    terrain::store::{self, Grid, GridKind},
    value::Value as BlockValue,
};
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, path::Path, process::Command};

fn git(dir: &Path, args: &[&str]) -> String {
    let mut command = Command::new("git");
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("GIT_") {
            command.env_remove(key);
        }
    }
    let output = command
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", dir.join("no-global-config"))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("TZ", "America/Chicago")
        .args([
            "-c",
            "user.name=Ethan Stokes",
            "-c",
            "user.email=ethan@blockworked.com",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn snapshot(root: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(dir: &Path, root: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for item in fs::read_dir(dir).unwrap() {
            let path = item.unwrap().path();
            if path.file_name().unwrap() == ".git" {
                continue;
            }
            if path.is_dir() {
                walk(&path, root, out);
            } else {
                out.insert(
                    path.strip_prefix(root)
                        .unwrap()
                        .to_string_lossy()
                        .into_owned(),
                    fs::read(path).unwrap(),
                );
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

#[test]
fn clone_reopen_and_detect_a_clean_merge_that_broke_a_scene_switch() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    unsafe {
        std::env::set_var("BLOCKLOOM_DATA_DIR", root.join("data"));
    }
    let backend = Backend::start(AppHandle::new(|_| {}));
    let run = |cmd: &str, args| backend.dispatch(cmd, args).unwrap();
    run("create_project", json!({"name":"Fresh","location":root}));
    let fresh = root.join("Fresh");
    assert!(fresh.join("assets.index").is_file());
    assert!(run("validate_project", json!({}))["valid"] == true);
    run("close_project", json!({}));
    let mut game = Project::starter("Demo", Mode::TwoD);
    let first = game.active_scene.clone();
    let second = game.add_scene("Garden", Some(Mode::ThreeD));
    game.set_default_scene(&second).unwrap();
    game.set_active_scene(&second).unwrap();
    let dir = project::create_project(&game, root).unwrap();
    let asset = "assets/tree.png";
    image::RgbaImage::new(2, 2).save(dir.join(asset)).unwrap();
    fs::write(dir.join("assets/player.rs"), "// script source").unwrap();
    fs::write(dir.join("assets/module.wasm"), b"\0asm\x01\0\0\0").unwrap();
    prefab::write(
        &dir,
        "assets/tree.blockprefab",
        &game.scene(&first).unwrap().actors[0],
    )
    .unwrap();
    ResourceIndex::update(&dir, |index| index.reconcile(&dir)).unwrap();
    let index = ResourceIndex::load(&dir);
    fs::write(dir.join("plugins.json"), r#"{"plugins":{}}"#).unwrap();
    fs::write(dir.join("plugins.lock"), r#"{"packages":[]}"#).unwrap();
    pipeline::save_manifest(&dir, &Default::default()).unwrap();
    let terrain = store::save(&dir, &Grid::new(GridKind::Height16, 129)).unwrap();
    let mut ground = project::Actor::blank("Hill", Mode::ThreeD);
    ground
        .components
        .insert(blockloom_core::components::ActorComponent::Terrain {
            terrain: blockloom_core::terrain::TerrainSpec {
                heights: terrain.clone(),
                ..Default::default()
            },
        });
    game.actors.push(ground);
    project::save_project(&game, &dir).unwrap();
    run("open_project", json!({"path":dir}));
    run("save_project", json!({}));
    assert!(
        backend
            .dispatch("init_project_git", json!({"path": root}))
            .is_err()
    );
    fs::write(dir.join(".gitignore"), "custom\n").unwrap();
    assert!(
        backend
            .dispatch("init_project_git", json!({"path":dir}))
            .is_err()
    );
    assert_eq!(
        fs::read_to_string(dir.join(".gitignore")).unwrap(),
        "custom\n"
    );
    assert!(!dir.join(".git").exists());
    fs::remove_file(dir.join(".gitignore")).unwrap();
    assert!(
        backend
            .dispatch(
                "init_project_git",
                json!({"path":dir,"objectFormat":"bogus"})
            )
            .is_err()
    );
    assert!(!dir.join(".git").exists());
    assert!(!dir.join(".gitignore").exists());
    let report = run("init_project_git", json!({"path":dir}));
    assert_eq!(report["repository"], "project");
    assert_eq!(report["valid"], true, "{report}");
    assert!(
        backend
            .dispatch("init_project_git", json!({"path":dir}))
            .is_err()
    );
    assert!(git(&dir, &["ls-files"]).is_empty());
    assert_eq!(
        git(&dir, &["symbolic-ref", "--short", "HEAD"]).trim(),
        "main"
    );
    assert!(git(&dir, &["remote"]).is_empty());
    run("close_project", json!({}));
    for path in [
        "plugins.local.json",
        ".blockloom/build/cache",
        ".blockloom/runtime/player",
        ".blockloom/plugin-history/lock",
        "dist/player",
        ".blockloom/probes/sky.bin",
    ] {
        fs::create_dir_all(dir.join(path).parent().unwrap()).unwrap();
        fs::write(dir.join(path), "test").unwrap();
    }
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-m", "Game"]);
    git(root, &["clone", "--no-local", "Demo", "Clone"]);
    let clone = root.join("Clone");
    for path in [
        "plugins.local.json",
        ".blockloom/build",
        ".blockloom/ide",
        ".blockloom/runtime",
        ".blockloom/plugin-history",
        ".blockloom/revision.json",
        "dist",
        "Cargo.toml",
    ] {
        assert!(!clone.join(path).exists(), "{path}");
    }
    for path in [
        "assets/player.rs",
        "assets/module.wasm",
        "assets/tree.blockprefab",
        ".blockloom/pipeline.json",
        ".blockloom/probes/sky.bin",
        "plugins.json",
        "plugins.lock",
    ] {
        assert_eq!(
            fs::read(clone.join(path)).unwrap(),
            fs::read(dir.join(path)).unwrap()
        );
    }
    assert_eq!(ResourceIndex::load(&clone), index);
    store::load(&clone, &terrain).unwrap();
    let before = snapshot(&clone);
    let report = run("validate_project", json!({"path":clone}));
    assert_eq!(report["valid"], true, "{report}");
    assert_eq!(snapshot(&clone), before);
    fs::write(
        clone.join(asset),
        "version https://git-lfs.github.com/spec/v1\noid sha256:abc\nsize 2\n",
    )
    .unwrap();
    let pointers = checkout::validate(&clone);
    assert_eq!(pointers.len(), 1, "{pointers:?}");
    assert!(pointers[0].message.contains("git lfs pull"));
    fs::copy(dir.join(asset), clone.join(asset)).unwrap();
    assert!(run("get_state", json!({}))["project"].is_null());
    run("open_project", json!({"path":clone}));
    assert_eq!(
        run("get_state", json!({}))["project"]["active_scene"],
        second
    );
    run("save_project", json!({}));
    run("close_project", json!({}));
    assert_eq!(git(&clone, &["status", "--porcelain"]), "");
    fs::write(
        clone.join("plugins.json"),
        r#"{"plugins":{"com.example.test":{"version":"^1"}}}"#,
    )
    .unwrap();
    let report = run("validate_project", json!({"path":clone}));
    assert_eq!(report["valid"], false, "{report}");
    assert!(
        report["issues"]
            .to_string()
            .contains("plugins.lock does not match")
    );
    fs::copy(dir.join("plugins.json"), clone.join("plugins.json")).unwrap();
    let tile = format!(
        "terrain/{}.tile",
        store::read_manifest(&clone, &terrain).unwrap().tiles[0]
    );
    fs::remove_file(clone.join(&tile)).unwrap();
    assert!(
        checkout::validate(&clone)
            .iter()
            .any(|i| i.message.contains(&tile))
    );
    fs::copy(dir.join(&tile), clone.join(&tile)).unwrap();
    let mut game = project::read_project_dir(&clone).unwrap();
    assert_eq!(game.default_scene, second);
    git(&clone, &["switch", "-c", "door"]);
    let scene = game.scene_mut(&first).unwrap();
    scene.actors[0].graph.push_strand(Strand::with_instructions(
        0,
        0,
        vec![Instruction::new(InstructionKind::SwitchScene {
            scene: BlockValue::text("Garden"),
            transition: BlockValue::text("fade"),
        })],
    ));
    project::save_scene_file(&clone, scene).unwrap();
    git(&clone, &["commit", "-am", "Enter garden"]);
    assert!(checkout::validate(&clone).is_empty());
    git(&clone, &["switch", "main"]);
    let mut game = project::read_project_dir(&clone).unwrap();
    let old = game.scene(&second).unwrap().asset_path();
    game.rename_scene(&second, "Forest").unwrap();
    fs::remove_file(clone.join(old)).unwrap();
    project::save_project(&game, &clone).unwrap();
    git(&clone, &["add", "."]);
    git(&clone, &["commit", "-m", "Rename garden"]);
    assert!(checkout::validate(&clone).is_empty());
    // Git can combine the files, but the new switch points at the old scene name.
    run("open_project", json!({"path":clone}));
    let current = run("project_git", json!({"path":clone}));
    let mut merge = json!({"action":"preview","path":clone,"name":"door",
        "stamp":current["git"]["review"]["stamp"], "target":git(&clone,&["rev-parse","door"]).trim()});
    let plan = run("project_git", merge.clone());
    assert_eq!(plan["git"]["preview"]["conflicts"], json!([]));
    merge["action"] = json!("merge");
    merge["choices"] = json!({});
    let before = snapshot(&clone);
    let error = backend.dispatch("project_git", merge).unwrap_err();
    assert!(error.contains("Garden"), "{error}");
    assert_eq!(before, snapshot(&clone));
    assert_eq!(
        git(&clone, &["rev-parse", "HEAD"]).trim(),
        current["git"]["review"]["head"]
    );
    run("close_project", json!({}));
    git(&clone, &["merge", "--no-edit", "door"]);
    let before = snapshot(&clone);
    let report = run("validate_project", json!({"path":clone}));
    assert_eq!(report["valid"], false, "{report}");
    assert!(report["issues"].to_string().contains("Garden"), "{report}");
    assert_eq!(snapshot(&clone), before);
    assert_eq!(git(&clone, &["status", "--porcelain"]), "");
}

#[test]
fn ambiguous_ids_never_repoint_a_reference_and_unique_moves_still_work() {
    let temp = tempfile::tempdir().unwrap();
    let dir =
        project::create_project(&Project::starter("Textures", Mode::TwoD), temp.path()).unwrap();
    let day = "assets/day.png";
    let night = "assets/night.png";
    for (path, color) in [(day, [240, 235, 30, 255]), (night, [1, 5, 18, 255])] {
        image::RgbaImage::from_pixel(2, 2, image::Rgba(color))
            .save(dir.join(path))
            .unwrap();
    }
    for order in [[day, night], [night, day]] {
        let mut index = ResourceIndex::default();
        for path in order {
            index.entry(path).id = "shared".into();
        }
        index.save(&dir).unwrap();
        let before = snapshot(&dir);
        let issues = checkout::validate(&dir);
        assert!(
            issues
                .iter()
                .any(|i| i.message.contains(day) && i.message.contains(night))
        );
        for path in [day, night] {
            let mut link = ResourceRef::to(&index, path);
            assert!(!link.resolve(&index));
            assert_eq!(link.path, path);
        }
        assert_eq!(before, snapshot(&dir));
        index.entry(day).id = "day".into();
        index.save(&dir).unwrap();
        assert!(checkout::validate(&dir).is_empty());
        let mut moved = ResourceRef::to(&index, night);
        index.moved(night, "assets/moon.png");
        assert!(moved.resolve(&index));
        assert_eq!(moved.path, "assets/moon.png");
    }
}

#[test]
fn malformed_and_unhydrated_files_are_reported_before_normalization() {
    let temp = tempfile::tempdir().unwrap();
    let mut game = Project::starter("Broken", Mode::TwoD);
    game.actors[0].components.set_parent("gone");
    let duplicate = game.actors[1].clone();
    game.actors.push(duplicate);
    let dir = project::create_project(&game, temp.path()).unwrap();
    let mut project = project::project_to_file(&game);
    project.default_scene = "missing".into();
    fs::write(
        project::project_file(&dir),
        serde_json::to_vec(&project).unwrap(),
    )
    .unwrap();
    let path = dir.join(game.active_scene().asset_path());
    let mut scene: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    scene["id"] = "different".into();
    fs::write(path, scene.to_string()).unwrap();
    fs::write(
        dir.join("assets/a.png"),
        "version https://git-lfs.github.com/spec/v1\noid sha256:abc\nsize 2\n",
    )
    .unwrap();
    fs::write(
        dir.join("assets.index"),
        r#"{"resources":{},"resources":{}}"#,
    )
    .unwrap();
    #[cfg(target_os = "linux")]
    fs::write(dir.join("assets/A.png"), "a").unwrap();
    let before = snapshot(&dir);
    let messages = format!("{:?}", checkout::validate(&dir));
    for expected in [
        "default_scene",
        "gone",
        "duplicate actor ID",
        "different",
        "Git LFS",
        "duplicate key",
    ] {
        assert!(messages.contains(expected), "{expected}: {messages}");
    }
    #[cfg(target_os = "linux")]
    assert!(messages.contains("only by case"));
    assert_eq!(snapshot(&dir), before);
}
