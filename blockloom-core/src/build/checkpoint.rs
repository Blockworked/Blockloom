//! Local-only room builds. Qualify the staged player before publishing the folder and ZIP.

use super::*;
use std::fs;
use std::process::Command;
use std::time::Duration;

/// Run before resolving plugins, toolchains or downloads.
pub fn check_checkpoint_target(
    project: &Project,
    target: &Target,
    dedicated: bool,
) -> Result<(), String> {
    if project.checkpoint.is_some() && (dedicated || Some(target) != host()) {
        return Err("Checkpoint rooms need this desktop: choose the local offline player".into());
    }
    Ok(())
}

// Re-read the saved recipe, including script bindings and archive permissions.
fn source(project: &Project, dir: &Path, expected: Option<&str>) -> Result<u64, String> {
    let revision = crate::sync::read_revision(dir);
    let owner = match crate::sync::lock_path(dir).symlink_metadata() {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Ok(meta) if meta.is_file() => Some(
            crate::sync::read_lock(dir)
                .filter(|lock| lock.pid == crate::sync::own_pid() && !lock.session.is_empty())
                .ok_or("Cannot verify project ownership: reopen the project in its editor")?
                .session,
        ),
        _ => return Err("Cannot check project ownership: restore the project lock".into()),
    };
    for file in ["plugins.lock", "plugins.json", "plugins.local.json"] {
        match dir.join(file).symlink_metadata() {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            _ => {
                return Err(format!(
                    "Checkpoint project contains or cannot check {file}: use an offline project without plugins"
                ));
            }
        }
    }
    let saved = crate::checkpoint_room::prepare(&project::read_project_dir(dir)?, dir)?;
    if revision == 0 || revision != crate::sync::read_revision(dir) || &saved != project {
        return Err("Checkpoint source changed: save the offline project and rebuild".into());
    }
    let actual = owner
        .map(|session| {
            crate::checkpoint_room::preview_receipt(
                &saved,
                crate::sync::own_pid(),
                &session,
                revision,
            )
        })
        .transpose()?;
    if actual.as_deref() != expected {
        return Err(
            "Checkpoint owner or controls changed: build again from the saved project".into(),
        );
    }
    Ok(revision)
}

pub(super) fn build_room(
    project: &Project,
    project_dir: &Path,
    target: &'static Target,
    player: &Path,
    parent: &Path,
    options: BuildOptions,
) -> Result<Build, String> {
    if options.fast
        || options.stream_scenes.is_some()
        || options.play_bundle
        || options.play_asset_packs
        || options.play_x64_runtime.is_some()
        || !options.plugins.is_empty()
        || !options.extras.is_empty()
    {
        return Err("Unsupported checkpoint build options: turn off native block compilation, streaming, mobile packaging and plugins".into());
    }

    crate::build_control::step("Staging offline checkpoint game")?;
    let receipt = options.checkpoint_receipt.as_deref();
    let admitted = source(project, project_dir, receipt)?;
    let pack = pack_for_export(project, project_dir, target, Vec::new(), true, false)?;
    let name = build_name(project, target);
    let generation = format!("{name} {}", uuid::Uuid::new_v4().simple());
    let stage = ExportStaging::new(parent, &generation)?;
    let dir = stage.root.join(&name);
    fs::create_dir(&dir).map_err(|e| e.to_string())?;
    let layout = layout(&dir, &project::folder_name(&project.name), target)?;
    fs::create_dir(&layout.game).map_err(|e| e.to_string())?;
    let path = pack::pack_path(&layout.game);
    pack.write(&path)?;
    fs::copy(player, &layout.player).map_err(|e| {
        format!("Cannot copy the checkpoint player ({e}): check the installation and free space")
    })?;
    make_executable(&layout.player)?;
    let icons = distribution::Icons::load(project_dir, &project.icon)?;
    decorate(project, target, &layout, &icons)?;
    write_engine_license(&dir)?;

    crate::build_control::step("Checking offline player and pack")?;
    verify(&stage.root, &layout.binary, &path)?;
    let zip = format!("{name}.zip");
    let archive = stage.root.join(&zip);
    crate::build_control::step("Creating shareable archive")?;
    distribution::archive(&dir, &archive, &layout.executables)?;
    let size = file_size(&archive);

    // One rename publishes both artifacts. Earlier generations stay available.
    let release = parent.join(generation);
    let binary = release.join(
        layout
            .binary
            .strip_prefix(&stage.root)
            .map_err(|e| e.to_string())?,
    );
    crate::build_control::step("Publishing offline checkpoint game")?;
    if source(project, project_dir, receipt)? != admitted {
        return Err(
            "Checkpoint source changed during packaging: reopen the saved project and rebuild"
                .into(),
        );
    }
    if release.try_exists().map_err(|e| e.to_string())? {
        return Err("Build generation already exists: retry in a fresh folder".into());
    }
    fs::rename(&stage.root, &release).map_err(|e| {
        format!("Cannot publish the checkpoint game ({e}): check destination permissions")
    })?;
    Ok(Build {
        dir: release.join(name),
        binary,
        archive: release.join(zip),
        size,
        target: target.triple,
        assets: 0,
        scripts: 0,
        compiled: false,
        atlas: 0,
        shaders: 0,
        sky: false,
        dlss: false,
        application_id: String::new(),
        signed: String::new(),
        play: None,
        cached: false,
        warnings: Vec::new(),
    })
}

fn verify(root: &Path, player: &Path, path: &Path) -> Result<(), String> {
    let expected = pack::checkpoint_receipt(path)?;
    // Even a player too old to recognize the flag gets a private, empty profile.
    let profile = root
        .canonicalize()
        .map_err(|e| e.to_string())?
        .join("check");
    fs::create_dir(&profile).map_err(|e| e.to_string())?;
    let output = crate::build_control::output_with_timeout(
        Command::new(player)
            .arg("--checkpoint-check")
            .arg(path)
            .env("BLOCKLOOM_DATA_DIR", &profile),
        Some(Duration::from_secs(15)),
    )
    .map_err(|e| format!("Cannot run the staged player ({e}): rebuild the local player"))?;
    if !output.status.success()
        || std::str::from_utf8(&output.stdout).map(str::trim) != Ok(expected.as_str())
        || pack::checkpoint_receipt(path)? != expected
    {
        return Err("The staged player did not accept this checkpoint pack: rebuild the local player and retry".into());
    }
    fs::remove_dir(&profile).map_err(|_| {
        "Player changed its profile during a read-only check: rebuild the local player".to_string()
    })
}

#[cfg(all(test, not(any(target_arch = "wasm32", target_os = "android"))))]
mod tests {
    use super::*;
    use crate::checkpoint_room::{Spec, create};
    use crate::scene::Mode;

    #[test]
    fn checkpoint_pack_requires_exact_reader_and_export_grant() {
        let mut project = create(
            "Crossing",
            Spec {
                archive: true,
                import: true,
                export_archive: false,
                ..Default::default()
            },
        )
        .unwrap();
        let denied = GamePack::new(project.clone());
        assert_eq!(denied.pack, 12);
        let policy = denied.project.checkpoint.as_ref().unwrap();
        assert!(!policy.archive && !policy.import);
        let read = |p: &GamePack| GamePack::from_json(&serde_json::to_string(p).unwrap(), "test");
        assert_eq!(
            read(&denied).unwrap().project.checkpoint,
            denied.project.checkpoint
        );
        project.checkpoint.as_mut().unwrap().export_archive = true;
        let allowed = GamePack::new(project);
        assert!(read(&allowed).unwrap().project.checkpoint.unwrap().import);
        let mut future = serde_json::to_value(&allowed).unwrap();
        future["project"]["scenes"][0]["actors"][0]["pending"] = serde_json::json!(true);
        assert!(GamePack::from_json(&future.to_string(), "future").is_err());
        let mut bad = allowed.clone();
        bad.project.checkpoint.as_mut().unwrap().export_archive = false;
        assert!(read(&bad).is_err());
        let mut bad = allowed.clone();
        bad.pack = 11;
        assert!(read(&bad).is_err());
        bad = GamePack::new(Project::starter("Ordinary", Mode::TwoD));
        assert_eq!(bad.pack, 1);
        bad.pack = 12;
        assert!(read(&bad).is_err());
        bad = allowed.clone();
        bad.multiplayer_content = Some("a".repeat(64));
        assert!(read(&bad).is_err());
        bad = allowed.clone();
        bad.project.systems.push(crate::systems::GameSystem::new(
            "keys",
            "assets/scripts/keys.rs",
        ));
        assert!(read(&bad).is_err());
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("game.pack");
        fs::write(&path, "existing").unwrap();
        assert!(bad.write(&path).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "existing");
        allowed.write(&path).unwrap();
        assert!(
            pack::checkpoint_receipt(&path)
                .unwrap()
                .starts_with("checkpoint-v1 ")
        );
    }

    #[test]
    fn checkpoint_build_rejects_foreign_targets_and_changed_sources() {
        let room = create("Crossing", Spec::default()).unwrap();
        let root = tempfile::tempdir().unwrap();
        let dir = project::create_project(&room, root.path()).unwrap();
        let out = root.path().join("exports");
        for target in TARGETS {
            if !is_host(target) {
                let result = build(
                    &room,
                    &dir,
                    target,
                    Path::new("absent"),
                    &out,
                    BuildOptions::default(),
                );
                assert!(result.unwrap_err().contains("local offline player"));
            }
        }
        let Some(host) = host() else { return };
        assert!(check_dedicated(&room, host).is_err());
        assert!(pack::validate_native_physics_target(&room, false).is_err());
        let mut changed = room.clone();
        let policy = changed.checkpoint.as_mut().unwrap();
        policy.travel = !policy.travel;
        let result = build(
            &changed,
            &dir,
            host,
            Path::new("absent"),
            &out,
            BuildOptions::default(),
        );
        assert!(result.unwrap_err().contains("source changed"));
        for file in ["plugins.lock", "plugins.json", "plugins.local.json"] {
            #[cfg(unix)]
            std::os::unix::fs::symlink(dir.join("missing"), dir.join(file)).unwrap();
            #[cfg(not(unix))]
            fs::write(dir.join(file), b"{}").unwrap();
            assert!(source(&room, &dir, None).unwrap_err().contains(file));
            fs::remove_file(dir.join(file)).unwrap();
        }
        source(&room, &dir, None).unwrap();
        let lock = crate::sync::lock_path(&dir);
        fs::write(&lock, "broken").unwrap();
        assert!(source(&room, &dir, None).unwrap_err().contains("ownership"));
        assert_eq!(fs::read(&lock).unwrap(), b"broken");
        assert!(!out.exists());
    }

    #[test]
    fn checkpoint_export_requires_the_queued_editors_exact_lease_and_controls() {
        use crate::{checkpoint_room::preview_receipt, sync};
        let room = create("Crossing", Spec::default()).unwrap();
        let root = tempfile::tempdir().unwrap();
        let dir = project::create_project(&room, root.path()).unwrap();
        let revision = sync::read_revision(&dir);
        let mut editor = sync::LockInfo {
            pid: sync::own_pid(),
            session: sync::new_session(),
            heartbeat: sync::now_secs(),
            app: "editor".into(),
        };
        let receipt = preview_receipt(&room, editor.pid, &editor.session, revision).unwrap();
        assert!(source(&room, &dir, Some(&receipt)).is_err());
        sync::write_lock(&dir, &editor).unwrap();
        assert_eq!(source(&room, &dir, Some(&receipt)).unwrap(), revision);
        assert!(source(&room, &dir, None).is_err());
        let mut other = room.clone();
        other.actors[0].graph.strands.remove(0);
        let changed = preview_receipt(&other, editor.pid, &editor.session, revision).unwrap();
        assert!(source(&room, &dir, Some(&changed)).is_err());
        let later = preview_receipt(&room, editor.pid, &editor.session, revision + 1).unwrap();
        assert!(source(&room, &dir, Some(&later)).is_err());
        editor.session = sync::new_session();
        sync::write_lock(&dir, &editor).unwrap();
        assert!(source(&room, &dir, Some(&receipt)).is_err());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn checkpoint_export_without_exact_receipt_preserves_previous_build() {
        let Some(target) = host() else { return };
        let room = create("Crossing", Spec::default()).unwrap();
        let root = tempfile::tempdir().unwrap();
        let dir = project::create_project(&room, root.path()).unwrap();
        let out = root.path().join("exports");
        fs::create_dir(&out).unwrap();
        let player = root.path().join("obsolete");
        fs::write(&player, "#!/bin/sh\necho old-reader\n").unwrap();
        let prior = out.join(build_name(&room, target));
        fs::create_dir(&prior).unwrap();
        fs::write(prior.join("untouched"), b"keep").unwrap();
        let result = build(&room, &dir, target, &player, &out, BuildOptions::default());
        assert!(result.unwrap_err().contains("staged player"));
        assert_eq!(fs::read(prior.join("untouched")).unwrap(), b"keep");
        assert_eq!(fs::read_dir(&out).unwrap().count(), 1);
    }

    #[test]
    #[ignore = "requires a local BLOCKLOOM_TEST_PLAYER binary"]
    fn checkpoint_real_offline_export() {
        let player = PathBuf::from(std::env::var_os("BLOCKLOOM_TEST_PLAYER").unwrap());
        let target = host().unwrap();
        let root = tempfile::tempdir().unwrap();
        let mut room = create(
            "Crossing",
            Spec {
                archive: true,
                import: true,
                export_archive: false,
                ..Default::default()
            },
        )
        .unwrap();
        let script = "assets/scripts/keys.rs";
        room.systems
            .push(crate::systems::GameSystem::new("keys", script));
        let dir = project::create_project(&room, root.path()).unwrap();
        fs::create_dir_all(dir.join("assets/scripts")).unwrap();
        fs::write(
            dir.join(script),
            r#"use blockloom::*;
fn event(game: &System, event: &Event) {
    if let Event::Key(key) = event {
        if key == "j" { game.checkpoint_command("save"); }
    }
}
blockloom::export_system!(event = event);"#,
        )
        .unwrap();
        fs::write(dir.join("assets/unrelated"), "private").unwrap();
        let out = root.path().join("exports");
        let built = build(&room, &dir, target, &player, &out, BuildOptions::default()).unwrap();
        assert!(built.binary.is_file());
        assert!(built.archive.is_file());
        let game = layout(&built.dir, "Crossing", target).unwrap().game;
        let emitted = GamePack::read(&pack::pack_path(&game)).unwrap().project;
        assert!(emitted.systems.is_empty());
        assert_eq!(
            crate::checkpoint_room::bindings(&emitted).unwrap()["j"].command(),
            Some("save")
        );
        let policy = emitted.checkpoint.unwrap();
        assert!(!policy.archive && !policy.import);
        let zip = zip::ZipArchive::new(fs::File::open(&built.archive).unwrap()).unwrap();
        let names = zip.file_names().collect::<Result<Vec<_>, _>>().unwrap();
        assert!(names.iter().any(|p| p.ends_with("/game/game.pack")));
        assert!(
            !names
                .iter()
                .any(|p| p.contains("/assets/") || p.contains("/saves/"))
        );
        drop(zip);
        let profile = root.path().join("profile");
        let run = |args: &[&str]| {
            let output = crate::build_control::output_with_timeout(
                Command::new(&built.binary)
                    .args(args)
                    .env("BLOCKLOOM_DATA_DIR", &profile),
                Some(Duration::from_secs(30)),
            )
            .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            String::from_utf8(output.stdout)
                .unwrap()
                .lines()
                .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
                .filter(|line| line.get("room").is_some())
                .collect::<Vec<_>>()
        };
        let a = run(&["--new", "--batch", "key=j", "fork=A", "break"]);
        let b = run(&[
            "--batch", "switch=1", "fork=B", "right", "right", "right", "right",
        ]);
        let cold = run(&["--batch", "switch=2", "switch=3"]);
        assert_eq!(cold.len(), 3);
        assert_eq!(cold[1]["name"], "A");
        assert_eq!(cold[1]["room"]["broken"], true);
        assert_eq!(cold[2]["name"], "B");
        assert_eq!(cold[2]["room"]["broken"], false);
        assert_ne!(cold[1]["room"]["cart"], cold[2]["room"]["cart"]);
        assert_eq!(a.last().unwrap()["room"], b[0]["room"]);
        assert_eq!(a.last().unwrap()["room"], cold[1]["room"]);
        assert_eq!(b.last().unwrap()["room"], cold[0]["room"]);
        assert_eq!(cold[0]["room"], cold[2]["room"]);
        let heads = profile
            .join("blockloom/checkpoints")
            .join(&room.id)
            .join("player/heads");
        let before = fs::read(&heads).unwrap();
        let denied = Command::new(&built.binary)
            .args(["--batch", "archive"])
            .env("BLOCKLOOM_DATA_DIR", &profile)
            .output()
            .unwrap();
        assert!(!denied.status.success());
        assert!(String::from_utf8_lossy(&denied.stderr).contains("No recordings"));
        assert_eq!(fs::read(&heads).unwrap(), before);
    }
}
