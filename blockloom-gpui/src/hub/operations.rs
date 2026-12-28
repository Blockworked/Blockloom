//! Hub transactions run off the UI thread. Reload from disk after each change.
use blockloom_hub_state::{Hub as Store, Result};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

#[derive(Default, Clone, Debug, PartialEq)]
pub(super) enum Screen {
    #[default]
    Projects,
    NewProject,
    Project(PathBuf),
    Installations,
    Editor(String),
    Releases,
}

// Read-only: the Hub shows what the editor last saw on Loom and never publishes.
fn loom_status(path: &Path) -> Value {
    blockloom_gpui::loom_publish::known(path).map_or(
        Value::Null,
        |s| json!({"summary": s.summary(), "reason": s.reason(), "url": s.live().map(|_| s.url())}),
    )
}

impl Screen {
    pub fn load(&self, store: &Store) -> Result<Value> {
        Ok(match self {
            Self::Projects => json!(store.projects()?),
            Self::NewProject => json!({
                "editors": store.installations()?,
                "default": store.default_installation()?,
            }),
            Self::Project(path) => json!({
                "project": store.project(path)?,
                "active": store.project_owner(path).is_some(),
                "editors": store.installations()?,
                "backups": store.backups(path)?,
                "loom": loom_status(path),
            }),
            Self::Installations => json!(store.installations()?),
            Self::Editor(id) => {
                let editor = store.installation(id, false)?;
                let pending = if editor["kind"] == "dev"
                    && store
                        .candidate_path(id)?
                        .join(blockloom_hub_state::installs::MANIFEST)
                        .is_file()
                {
                    Some(store.dev_options(id)?)
                } else {
                    None
                };
                json!({
                    "editor": editor, "usage": store.installation_usage(id)?,
                    "modules": store.modules(Some(id))?["modules"],
                    "script_languages": store.script_languages()?,
                    // An editor that isn't built yet has no version.
                    "export_platforms": store
                        .version_of(id)
                        .and_then(|version| store.export_platforms(&version))
                        .ok(),
                    "path": store.slot(id)?, "pending": pending,
                })
            }
            Self::Releases => store.check_releases(None)?,
        })
    }
}

#[derive(Clone)]
pub(super) enum Job {
    Show(Screen),
    Remember(PathBuf),
    Forget(PathBuf),
    Relocate(PathBuf, PathBuf),
    New,
    Create {
        name: String,
        location: String,
        mode: &'static str,
        sample: Option<&'static str>,
        installation: String,
    },
    Open(PathBuf),
    Bind(PathBuf, String),
    Backup(PathBuf),
    Restore(PathBuf, String),
    Launch(PathBuf),
    Focus(PathBuf),
    Import(PathBuf),
    Register(PathBuf),
    Download(String, String),
    AddModule(String, String),
    /// Adds a script language's toolchain, then shows this editor again.
    AddLanguage(String, String),
    /// Adds a desktop this editor builds games for, with its engine or not.
    AddPlatform(String, String, bool),
    RemovePlatform(String, String),
    Build(String),
    InstallBuild(String, String),
    Remove(String),
}

impl Job {
    pub fn progress(&self) -> &'static str {
        match self {
            Self::Show(Screen::Releases) => "Checking releases…",
            Self::Show(_) => "Loading…",
            Self::Bind(..) => "Backing up and changing editor…",
            Self::Backup(_) => "Backing up project…",
            Self::Restore(..) => "Saving a backup and restoring the project…",
            Self::Remember(_) | Self::Forget(_) | Self::Relocate(..) => "Updating projects…",
            Self::Create { .. } => "Creating project…",
            Self::New | Self::Open(_) | Self::Launch(_) | Self::Focus(_) => "Opening editor…",
            Self::Register(_) => "Adding repository…",
            Self::Import(_) | Self::InstallBuild(..) => "Installing editor…",
            Self::Download(..) => "Downloading and installing the release…",
            Self::AddModule(..) => "Installing module…",
            Self::AddPlatform(..) => "Downloading the platform's files…",
            Self::RemovePlatform(..) => "Removing the platform's files…",
            Self::AddLanguage(..) => "Downloading the language's toolchain…",
            Self::Build(_) => "Building the development editor…",
            Self::Remove(_) => "Removing installation…",
        }
    }

    pub fn execute(self, store: &Store) -> Result<(Screen, &'static str)> {
        use Screen::*;
        Ok(match self {
            Self::Show(page) => (page, ""),
            Self::Remember(path) => {
                store.remember(&path)?;
                (Projects, "Project added.")
            }
            Self::Forget(path) => {
                store.forget(&path)?;
                (Projects, "Removed from the list.")
            }
            Self::Relocate(old, new) => {
                store.relocate(&old, &new)?;
                (Projects, "Project folder updated.")
            }
            Self::New => {
                if store.default_installation()?.is_some() {
                    (NewProject, "")
                } else {
                    start_editor(None)?;
                    (Projects, "")
                }
            }
            Self::Create {
                name,
                location,
                mode,
                sample,
                installation,
            } => {
                let location = location.trim();
                let result = store.new_project(
                    name.trim(),
                    Some(&installation),
                    (!location.is_empty()).then_some(location),
                    mode,
                    sample,
                )?;
                (
                    Projects,
                    if result["opened"] == true {
                        "Project created in Blockloom."
                    } else {
                        "The editor is still creating the project."
                    },
                )
            }
            Self::Open(path) => {
                // The editor may have released its lock since the last list update.
                if store.project_active(&path) {
                    return Ok((Projects, focus_editor(store, &path)?));
                } else if store.project(&path)?["installation"].is_string()
                    || store.default_installation()?.is_some()
                {
                    return Ok((Projects, launch_editor(store, &path)?));
                } else {
                    store.require_idle(&path)?;
                    start_editor(Some(&path))?;
                }
                (Projects, "")
            }
            Self::Bind(path, id) => {
                store.bind(&path, &id, true)?;
                (
                    Project(path),
                    "Editor changed. The previous project is in Backups.",
                )
            }
            Self::Backup(path) => {
                store.backup_project(&path)?;
                (Project(path), "Project backed up.")
            }
            Self::Restore(path, name) => {
                store.restore_backup(&path, &name)?;
                (
                    Project(path),
                    "Project restored. The previous files are in Backups.",
                )
            }
            Self::Launch(path) => {
                let notice = launch_editor(store, &path)?;
                (Project(path), notice)
            }
            Self::Focus(path) => {
                let notice = focus_editor(store, &path)?;
                (Project(path), notice)
            }
            Self::Import(path) => {
                store.install(&path, &[], false)?;
                (Installations, "Release imported.")
            }
            Self::Register(path) => {
                store.add_dev(&path)?;
                (Installations, "Development repository added.")
            }
            Self::Download(version, digest) => {
                store.download_release(&version, &[], false, Some(&digest))?;
                (Installations, "Release installed.")
            }
            Self::AddModule(id, module) => {
                if module == "android-rust-targets" {
                    store.add_tools(&id, &[], true)?;
                } else {
                    store.add_tools(&id, &[module], false)?;
                }
                (Editor(id), "Module installed.")
            }
            Self::AddLanguage(id, language) => {
                store.add_script_language(&language)?;
                (Editor(id), "Script language added.")
            }
            Self::AddPlatform(id, platform, engine) => {
                store.add_export_platform(&store.version_of(&id)?, &platform, engine)?;
                (Editor(id), "Platform added.")
            }
            Self::RemovePlatform(id, platform) => {
                store.remove_export_platform(&store.version_of(&id)?, &platform)?;
                (Editor(id), "Platform removed.")
            }
            Self::Build(id) => {
                store.prepare_dev(&id, Some(2))?;
                (Editor(id), "Build prepared. Install it when you are ready.")
            }
            Self::InstallBuild(id, build) => {
                let editor = store.installation(&id, false)?;
                let tools = &editor["tools"];
                let selected = blockloom_hub_state::installs::OPTIONAL_TOOLS
                    .iter()
                    .filter(|name| tools.get(**name).is_some())
                    .map(|s| s.to_string())
                    .collect::<Vec<_>>();
                store.install_dev(
                    &id,
                    &selected,
                    tools.get("android-rust-targets").is_some(),
                    Some(&build),
                )?;
                (Editor(id), "Development editor installed.")
            }
            Self::Remove(id) => {
                store.uninstall(&id)?;
                (Installations, "Installation removed.")
            }
        })
    }
}

fn launch_editor(store: &Store, path: &Path) -> Result<&'static str> {
    Ok(if store.launch(path)?["opened"] == true {
        "Project opened in Blockloom."
    } else {
        "The editor is still opening the project."
    })
}

fn focus_editor(store: &Store, path: &Path) -> Result<&'static str> {
    if store.focus(path)?["acknowledged"] == true {
        Ok("Blockloom received the request. If it’s still in the background, switch to its window.")
    } else {
        Ok("The editor didn’t respond. Switch to its window to check the project.")
    }
}

// Only launch a sibling build or the editor in the matching install layout.
// Never search PATH or the project directory for the executable.
fn editor_path(launcher: &Path) -> Option<PathBuf> {
    use blockloom_hub_state::installs::{editor_name, exe};
    let dir = launcher.parent()?;
    let sibling = if launcher.file_stem()? == "blockloom-hub-gpui" {
        dir.join(exe("blockloom-gpui"))
    } else {
        dir.join(editor_name())
    };
    if sibling.is_file() {
        return Some(sibling);
    }
    let editor_dir = match dir.file_name()?.to_str()? {
        "Blockloom Hub" => "Blockloom",
        "blockloom-hub" => "blockloom",
        _ => return None,
    };
    let installed = dir.parent()?.join(editor_dir).join(editor_name());
    installed.is_file().then_some(installed)
}

fn start_editor(project: Option<&Path>) -> Result<()> {
    let exe = editor_path(&std::env::current_exe()?)
        .ok_or("No editor found: install Blockloom on the Installations tab")?;
    let mut command = std::process::Command::new(&exe);
    match project {
        Some(folder) => {
            command.arg("--project").arg(folder);
        }
        None => {
            command.arg("--new-project");
        }
    }
    let mut child = command
        .spawn()
        .map_err(|e| format!("Could not start {}: {e}", exe.display()))?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn editor_lookup_matches_the_staged_and_installed_layouts() {
        use blockloom_hub_state::installs::exe;
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        for (hub, editor) in [
            ("blockloom-hub", "blockloom"),
            ("blockloom-hub-gpui", "blockloom-gpui"),
            ("blockloom-hub/blockloom-hub", "blockloom/blockloom"),
            ("Blockloom Hub/blockloom-hub", "Blockloom/blockloom"),
        ] {
            let launcher = root.join(exe(hub));
            let target = root.join(exe(editor));
            assert_eq!(editor_path(&launcher), None);
            fs::create_dir_all(target.parent().unwrap()).unwrap();
            fs::write(&target, "").unwrap();
            assert_eq!(editor_path(&launcher), Some(target.clone()));
            fs::remove_file(target).unwrap();
        }
    }

    #[test]
    fn launcher_uses_the_shared_registry_and_never_deletes_the_folder() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store::new(
            Some(temp.path().join("Hub")),
            Some(temp.path().join("projects.json")),
        );
        let path = temp.path().join("World");
        fs::create_dir(&path).unwrap();
        fs::write(
            path.join("project.blockloom"),
            r#"{"name":"World","world":{"mode":"TwoD"}}"#,
        )
        .unwrap();
        let (screen, _) = Job::Remember(path.clone()).execute(&store).unwrap();
        assert_eq!(screen, Screen::Projects);
        assert_eq!(screen.load(&store).unwrap()[0]["name"], "World");
        let moved = temp.path().join("Moved");
        fs::rename(&path, &moved).unwrap();
        assert_eq!(screen.load(&store).unwrap()[0]["available"], false);
        Job::Relocate(path, moved.clone()).execute(&store).unwrap();
        assert_eq!(screen.load(&store).unwrap()[0]["available"], true);
        Job::Forget(moved.clone()).execute(&store).unwrap();
        assert_eq!(screen.load(&store).unwrap(), json!([]));
        assert!(moved.join("project.blockloom").exists());
    }

    #[test]
    fn assigning_an_editor_snapshots_the_project_and_protects_the_installation() {
        use blockloom_hub_state::installs::{MANIFEST, exe, host_target};
        let temp = tempfile::tempdir().unwrap();
        let store = Store::new(
            Some(temp.path().join("Hub")),
            Some(temp.path().join("projects.json")),
        );
        let path = temp.path().join("Demo");
        fs::create_dir_all(&path).unwrap();
        fs::write(
            path.join("project.blockloom"),
            r#"{"name":"Demo","world":{"mode":"TwoD"}}"#,
        )
        .unwrap();
        store.remember(&path).unwrap();
        let id = "release-1.2.3";
        let slot = store.slot(id).unwrap();
        let rust = slot.join("tools/rust");
        fs::create_dir_all(rust.join("bin")).unwrap();
        fs::create_dir_all(rust.join("lib/rustlib").join(host_target()).join("lib")).unwrap();
        for name in ["rustc", "cargo"] {
            fs::write(rust.join("bin").join(exe(name)), "").unwrap();
        }
        for name in ["blockloom", "blockloom-runtime"] {
            fs::write(slot.join(exe(name)), "").unwrap();
        }
        let manifest = json!({"id":id,"kind":"release","target":host_target(),
            "status":"ready","version":"1.2.3","tools":{"rust":{"channel":"1.100.0"}}});
        fs::write(slot.join(MANIFEST), manifest.to_string()).unwrap();
        let (creation, _) = Job::New.execute(&store).unwrap();
        assert_eq!(creation, Screen::NewProject);
        assert_eq!(creation.load(&store).unwrap()["default"], id);
        let (screen, _) = Job::Bind(path, id.into()).execute(&store).unwrap();
        let data = screen.load(&store).unwrap();
        assert_eq!(data["project"]["installation"], id);
        assert_eq!(data["backups"].as_array().unwrap().len(), 1);
        let editor = Screen::Editor(id.into()).load(&store).unwrap();
        assert_eq!(editor["usage"]["bound"], json!(["Demo"]));
        assert!(Job::Remove(id.into()).execute(&store).is_err());
        assert!(slot.exists());
    }

    #[test]
    fn project_details_follow_backup_and_restore_and_keep_a_safety_copy() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store::new(
            Some(temp.path().join("Hub")),
            Some(temp.path().join("projects.json")),
        );
        let path = temp.path().join("New game");
        fs::create_dir_all(&path).unwrap();
        let project = json!({"name":"Demo","scenes":[{"id":"main","path":"main.blockscene",
            "mode":"ThreeD"}],"active_scene":"main"});
        fs::write(path.join("project.blockloom"), project.to_string()).unwrap();
        let scene = path.join("main.blockscene");
        fs::write(&scene, "original").unwrap();
        let (page, _) = Job::Backup(path.clone()).execute(&store).unwrap();
        let data = page.load(&store).unwrap();
        assert_eq!(data["project"]["name"], "Demo");
        // A folder never uploaded from the editor has no Loom section.
        assert!(data["loom"].is_null());
        let name = data["backups"][0]["name"].as_str().unwrap().to_owned();
        fs::write(&scene, "modified").unwrap();
        Job::Restore(path, name).execute(&store).unwrap();
        assert_eq!(fs::read_to_string(&scene).unwrap(), "original");
        assert_eq!(
            page.load(&store).unwrap()["backups"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
    }
}
