//! Stage one operation against the linked scene look, and run it only on Apply.
use super::Settings;
use crate::{backend::Command, frame};
use blockloom_core::{assets, environment_asset};
use gpui::{prelude::*, *};
use serde_json::{Value, json};
use std::path::Path;

#[derive(Clone, PartialEq)]
pub(super) enum Change {
    Create,
    Bake,
    Link(String),
    Update,
    Revert(Option<String>),
    Unlink,
}

pub(super) struct Asset {
    three_d: bool,
    initial: Value,
    change: Option<Change>,
}

impl Asset {
    pub fn new(project: &Value) -> Self {
        Self {
            three_d: project["world"]["mode"] == "ThreeD",
            initial: project["world"]["environment"].clone(),
            change: None,
        }
    }

    fn linked(&self) -> bool {
        !self.initial.is_null()
    }

    fn overrides(&self) -> impl Iterator<Item = &str> {
        self.initial["overrides"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
    }

    pub fn commands(
        &self,
        project: &Value,
        folder: &Path,
        has_edits: bool,
    ) -> Result<Vec<Command>, String> {
        let Some(change) = &self.change else {
            return Ok(vec![]);
        };
        if has_edits {
            return Err(
                "Apply other edits separately. Clear the pending environment action first.".into(),
            );
        }
        if self.initial != project["world"]["environment"] {
            return Err("The linked environment changed. Reopen project settings.".into());
        }
        let cmd = match change {
            Change::Bake if self.three_d && project["world"]["mode"] == "ThreeD" => {
                ("bake_cloud_noise", json!({}))
            }
            Change::Create if !self.linked() => ("create_environment_asset", json!({})),
            Change::Link(path) => {
                let path = checked(folder, Path::new(path))?;
                ("assign_environment", json!({"path":path}))
            }
            Change::Update if self.linked() => ("apply_environment", json!({})),
            Change::Unlink if self.linked() => ("unlink_environment", json!({})),
            Change::Revert(path)
                if self.linked()
                    && path
                        .as_ref()
                        .is_none_or(|p| self.overrides().any(|v| v == p)) =>
            {
                ("revert_environment", json!({"path":path}))
            }
            _ => return Err("The source changed. Reopen project settings.".into()),
        };
        Ok(vec![cmd])
    }
}

fn checked(folder: &Path, path: &Path) -> Result<String, String> {
    let root = folder.canonicalize().map_err(|e| e.to_string())?;
    let full = folder
        .join(path)
        .canonicalize()
        .map_err(|e| format!("Choose an existing environment file. {e}"))?;
    let relative = full
        .strip_prefix(root)
        .ok()
        .and_then(Path::to_str)
        .and_then(assets::normalize)
        .filter(|path| environment_asset::is_environment(path) && full.is_file())
        .ok_or("Choose a .blockenv file in this project.")?;
    Ok(relative)
}

impl Settings {
    fn stage_environment(&mut self, change: Option<Change>, cx: &mut Context<Self>) {
        self.environment.change = change;
        self.error.clear();
        cx.notify();
    }

    fn pick_environment(&mut self, cx: &mut Context<Self>) {
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose a project environment".into()),
        });
        cx.spawn(async move |form, cx| {
            let result = picker
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r.map_err(|e| e.to_string()));
            let _ = form.update(cx, |this, cx| {
                let path = match result {
                    Ok(Some(mut files)) => match files.pop() {
                        Some(p) => p,
                        None => return,
                    },
                    Ok(None) => return,
                    Err(e) => {
                        this.error = e;
                        cx.notify();
                        return;
                    }
                };
                match checked(&this.folder, &path) {
                    Ok(p) => this.stage_environment(Some(Change::Link(p)), cx),
                    Err(e) => {
                        this.error = e;
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    pub(super) fn environment_view(
        &self,
        mut body: Stateful<Div>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        use Change::*;
        let env = &self.environment;
        let kit = &self.kit;
        let button = |label, change: Change| {
            frame::button(kit, label, false).on_click(
                cx.listener(move |this, _, _, cx| this.stage_environment(Some(change.clone()), cx)),
            )
        };
        let row = || div().flex().flex_wrap().items_center().flex_none().gap_2();
        let link = env.initial["source"]["path"]
            .as_str()
            .unwrap_or("This scene uses its own settings.");
        body = body.child(div().text_color(kit.c("textDim")).child(link.to_owned()));
        if let Some(change) = &env.change {
            let message = match change {
                Create => "Apply will save a new file in assets/environments and link this scene.".into(),
                Bake => {
                    use blockloom_core::clouds::CloudNoise::{Detail, Shape};
                    format!(
                        "Apply will bake the shape and erosion volumes from the cloud seed. This replaces {} and {}.",
                        Shape.asset_path(), Detail.asset_path()
                    )
                }
                Link(path) => format!("Apply will replace this scene's look and overrides with {path}."),
                Update => {
                    "Apply will overwrite the shared file and update all linked scenes. Undo cannot restore the file.".into()
                }
                Revert(None) => "Apply will discard all local overrides.".into(),
                Revert(Some(path)) => format!("Apply will revert {path} to the linked value."),
                Unlink => "Apply will disconnect the file and keep this scene's current look.".into(),
            };
            return body.child(message).child(
                row().child(
                    frame::button(kit, "Clear action", false)
                        .on_click(cx.listener(|this, _, _, cx| this.stage_environment(None, cx))),
                ),
            );
        }
        let mut bar = row().child(
            frame::button(kit, "Link file…", false)
                .on_click(cx.listener(|this, _, _, cx| this.pick_environment(cx))),
        );
        if env.three_d {
            bar = bar.child(button("Bake cloud noise", Bake));
        }
        if !env.linked() {
            return body.child(bar.child(button("Save as asset", Create)));
        }
        bar = bar
            .child(button("Update asset", Update))
            .child(button("Unlink", Unlink));
        body = body.child(bar);
        if env.overrides().next().is_none() {
            return body.child("No local overrides.");
        }
        body = body.child(
            row()
                .child("Local overrides")
                .child(button("Revert all", Revert(None))),
        );
        for (i, path) in env.overrides().enumerate() {
            let change = Revert(Some(path.into()));
            body = body.child(
                row()
                    .id(("override", i))
                    .child(div().flex_1().child(path.to_owned()))
                    .child(button("Revert", change)),
            );
        }
        body
    }
}

#[cfg(test)]
mod tests {
    use super::{Asset, Change, checked};
    use crate::project_settings::director::draft;
    use blockloom_app::{AppHandle, Backend};
    use blockloom_core::director::WeatherPreset;
    use serde_json::{Value, json};
    use std::path::Path;

    #[test]
    fn cloud_baking_is_only_staged_for_a_3d_scene() {
        let project = json!({"world":{"mode":"ThreeD"}});
        let mut asset = Asset::new(&project);
        assert!(
            asset
                .commands(&project, Path::new("."), false)
                .unwrap()
                .is_empty()
        );
        asset.change = Some(Change::Bake);
        assert_eq!(
            asset.commands(&project, Path::new("."), false).unwrap(),
            [("bake_cloud_noise", json!({}))]
        );
        assert!(
            asset
                .commands(&json!({"world":{"mode":"TwoD"}}), Path::new("."), false)
                .is_err()
        );
    }

    #[test]
    fn only_existing_environment_files_inside_the_project_can_be_linked() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Game");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("Main.blockenv"), "{}").unwrap();
        std::fs::write(root.join("Main.blockscene"), "{}").unwrap();
        std::fs::write(dir.path().join("Other.blockenv"), "{}").unwrap();
        assert!(checked(&root, Path::new("../Other.blockenv")).is_err());
        assert!(checked(&root, Path::new("Main.blockscene")).is_err());
        assert!(checked(&root, Path::new("missing.blockenv")).is_err());
        assert_eq!(
            checked(&root, Path::new("Main.blockenv")).unwrap(),
            "Main.blockenv"
        );
    }

    #[test]
    fn director_and_environment_round_trip_overrides_undo_and_unlink() {
        const CHILD: &str = "BLOCKLOOM_DIRECTOR_CHILD";
        let Some(root) = std::env::var_os(CHILD) else {
            let dir = tempfile::tempdir().unwrap();
            assert!(
                std::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", std::thread::current().name().unwrap()])
                    .env(CHILD, dir.path())
                    .env("HOME", dir.path())
                    .env("BLOCKLOOM_DATA_DIR", dir.path())
                    .status()
                    .unwrap()
                    .success()
            );
            return;
        };
        let root = Path::new(&root);
        let path = root.join("Day");
        let backend = Backend::start(AppHandle::new(|_| {}));
        let run = |name: &str, args: Value| {
            backend
                .dispatch(name, args)
                .unwrap_or_else(|e| panic!("{name}: {e}"))
        };
        run(
            "create_project",
            json!({"name":"Day","location":root,"mode":"ThreeD"}),
        );
        let project = || run("get_state", json!({}))["project"].take();
        let set = |moment: &str| {
            let scene = project();
            let initial = draft::read(&scene).unwrap();
            let mut data = initial.clone();
            if data.presets.is_empty() {
                draft::copy_preset(&mut data, WeatherPreset::builtin("Storm").unwrap(), "Wet")
                    .unwrap();
            }
            draft::stamp(&mut data, moment).unwrap();
            for (name, args) in draft::changes(&initial, &data, &scene).unwrap() {
                run(name, args);
            }
            data
        };
        let action = |change| {
            let scene = project();
            let mut asset = Asset::new(&scene);
            asset.change = Some(change);
            assert!(asset.commands(&scene, &path, true).is_err());
            let (name, args) = asset.commands(&scene, &path, false).unwrap().pop().unwrap();
            run(name, args)
        };
        let dawn = set("Dawn");
        run("undo", json!({}));
        assert!(draft::read(&project()).unwrap().presets.is_empty());
        run("redo", json!({}));
        let source = action(Change::Create).as_str().unwrap().to_owned();
        assert!(path.join(&source).is_file());
        set("Dusk");
        let linked = Asset::new(&project());
        assert!(linked.overrides().any(|k| k == "director.time_of_day"));
        action(Change::Revert(Some("director.time_of_day".into())));
        assert_eq!(
            draft::read(&project()).unwrap().time_of_day,
            dawn.time_of_day
        );
        action(Change::Revert(None));
        assert_eq!(draft::read(&project()).unwrap(), dawn);
        let noon = set("Noon");
        action(Change::Update);
        action(Change::Unlink);
        assert!(!Asset::new(&project()).linked());
        set("Midnight");
        action(Change::Link(source));
        run("close_project", json!({}));
        run("open_project", json!({"path":path}));
        assert_eq!(draft::read(&project()).unwrap(), noon);
        assert!(Asset::new(&project()).linked());
        backend.shutdown();
    }
}
