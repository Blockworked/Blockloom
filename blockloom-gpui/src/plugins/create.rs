//! Scaffold source files separately from reviewing and installing a package.
use super::{Page, Plugins, Request, StitchControl, frame, view::heading};
use gpui::{prelude::*, *};
use serde_json::{Value, json};
use std::{io::ErrorKind, path::Path};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Template {
    Declarative,
    Portable,
    Native,
    Engine,
}

impl Template {
    fn label(self) -> &'static str {
        match self {
            Self::Declarative => "Declarative",
            Self::Portable => "Portable",
            Self::Native => "Native",
            Self::Engine => "Engine",
        }
    }

    fn description(self) -> &'static str {
        match self {
            Self::Declarative => {
                "Define components and resources with JSON schemas. No build required."
            }
            Self::Portable => "Write Rust code and build a WebAssembly module.",
            Self::Native => {
                "Build a portable module and add native libraries for specific platforms."
            }
            Self::Engine => {
                "Link a Rust crate into the project runtime. Requires native execution access."
            }
        }
    }
}

pub(super) struct Draft {
    pub(super) name: Entity<StitchControl>,
    pub(super) id: Entity<StitchControl>,
    pub(super) parent: Entity<StitchControl>,
    pub(super) template: Template,
}

#[derive(Debug)]
pub(super) struct NewPlugin {
    name: String,
    id: String,
    path: String,
    template: Template,
}

impl NewPlugin {
    fn prepare(
        project: &Path,
        name: &str,
        id: &str,
        parent: &str,
        template: Template,
    ) -> Result<Self, String> {
        let name = name.trim();
        let id = id.trim();
        if name.is_empty() {
            return Err("The name is blank: enter a plugin name.".into());
        }
        // Only use the ID as one folder name. The backend checks the full ID rules.
        if !id.contains('.') || id.split('.').any(str::is_empty) || id.contains(['/', '\\', ':']) {
            return Err("Invalid plugin ID: use a name like com.example.health.".into());
        }
        if parent.trim().is_empty() {
            return Err("No parent folder selected: choose where to create the plugin.".into());
        }
        let folder = std::path::absolute(project.join(parent)).map_err(|e| e.to_string())?;
        if !folder.is_dir() {
            return Err("Parent folder unavailable: choose an existing folder.".into());
        }
        let path = folder.join(id);
        match path.symlink_metadata() {
            Ok(_) => {
                return Err(format!(
                    "{} already exists: choose another folder or ID.",
                    path.display()
                ));
            }
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(format!("Could not check {}: {e}", path.display())),
        }
        Ok(Self {
            name: name.into(),
            id: id.into(),
            template,
            path: path
                .into_os_string()
                .into_string()
                .map_err(|_| "Choose a folder with a UTF-8 path.")?,
        })
    }

    pub(super) fn command(&self) -> (&'static str, Value) {
        (
            "plugin_new",
            json!({"path":self.path,"id":self.id,"name":self.name,"template":self.template.label().to_ascii_lowercase()}),
        )
    }

    fn message(&self, result: &Value) -> Result<String, String> {
        if result["path"] != self.path
            || result["id"] != self.id
            || result["template"] != self.template.label().to_ascii_lowercase()
            || !result["sealed"].is_boolean()
        {
            return Err(
                "Could not verify the created package: check the destination folder.".into(),
            );
        }
        let next = if result["sealed"] == true {
            "Choose Preview to review it before installing."
        } else {
            "Follow README.md in the new folder to build and seal the package before previewing it."
        };
        Ok(format!("Created {}. {next}", self.name))
    }
}

impl Plugins {
    pub(super) fn create(&mut self, cx: &mut Context<Self>) {
        if self.page != Page::Developer || self.action_pending() || self.review.is_some() {
            return;
        }
        let draft = &self.draft;
        match NewPlugin::prepare(
            &self.folder,
            &draft.name.read(cx).text().unwrap_or_default(),
            &draft.id.read(cx).text().unwrap_or_default(),
            &draft.parent.read(cx).text().unwrap_or_default(),
            draft.template,
        ) {
            Ok(plugin) => self.start(Request::Create(plugin), cx),
            Err(e) => {
                self.error = e;
                cx.notify();
            }
        }
    }

    pub(super) fn created(
        &mut self,
        plugin: NewPlugin,
        result: &Value,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.message = plugin.message(result)?;
        self.source
            .update(cx, |field, cx| field.set_text(&plugin.path, cx));
        for field in [&self.id, &self.draft.name, &self.draft.id] {
            field.update(cx, |field, cx| field.set_text("", cx));
        }
        self.page = Page::Developer;
        Ok(())
    }

    pub(super) fn create_view(&self, body: Div, cx: &Context<Self>) -> Div {
        let mut choices = div().flex().flex_none().flex_wrap().gap_2();
        for template in [
            Template::Declarative,
            Template::Portable,
            Template::Native,
            Template::Engine,
        ] {
            choices = choices.child(
                frame::button(&self.kit, template.label(), false)
                    .when(template == self.draft.template, |b| {
                        b.bg(self.kit.c("hover"))
                            .border_color(self.kit.c("textDim"))
                            .text_color(self.kit.c("text"))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.draft.template = template;
                        cx.notify();
                    })),
            );
        }
        let folder = div()
            .flex()
            .flex_none()
            .gap_2()
            .items_center()
            .child(self.draft.parent.clone())
            .child(
                frame::button(&self.kit, "Browse", false)
                    .on_click(cx.listener(|this, _, _, cx| this.browse(true, cx))),
            );
        body.child(heading("Template"))
            .child(choices)
            .child(self.note(self.draft.template.description(), false))
            .child(heading("Name"))
            .child(self.draft.name.clone())
            .child(heading("Plugin ID"))
            .child(self.draft.id.clone())
            .child(heading("Parent folder"))
            .child(folder)
            .child(self.note("The plugin ID becomes the folder name. Use . for the current project. You can review and install the plugin later.", false))
    }
}

#[cfg(test)]
mod tests {
    use super::{NewPlugin, Request, Template};
    use crate::plugins::{model, tagged};
    use blockloom_app::{AppHandle, Backend};
    use std::{collections::HashMap, env, fs, path::Path, process::Command};

    #[test]
    fn refuses_invalid_destinations_and_existing_entries() {
        let dir = tempfile::tempdir().unwrap();
        let prepare = |name, id, parent| {
            NewPlugin::prepare(dir.path(), name, id, parent, Template::Declarative)
        };
        for id in [
            "",
            "health",
            "com..health",
            "../com.health",
            r"com.\health",
            "/com.health",
        ] {
            assert!(prepare("Health", id, ".").is_err());
        }
        assert!(prepare(" ", "com.health", ".").is_err());
        assert!(prepare("Health", "com.health", "").is_err());
        assert!(prepare("Health", "com.health", "missing").is_err());
        fs::create_dir(dir.path().join("com.health")).unwrap();
        fs::write(dir.path().join("com.file"), "keep").unwrap();
        assert!(prepare("Health", "com.health", ".").is_err());
        assert!(prepare("Health", "com.file", ".").is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("missing", dir.path().join("com.link")).unwrap();
            assert!(prepare("Health", "com.link", ".").is_err());
        }
    }

    #[test]
    fn scaffold_templates_through_the_backend_before_package_review() {
        const CHILD: &str = "BLOCKLOOM_GPUI_PLUGIN_CREATE_TEST";
        if env::var_os(CHILD).is_none() {
            let root = tempfile::tempdir().unwrap();
            let status = Command::new(env::current_exe().unwrap())
                .args([
                    "--exact",
                    std::thread::current().name().unwrap(),
                    "--nocapture",
                ])
                .current_dir(root.path())
                .env(CHILD, "1")
                .env("HOME", root.path())
                .env("BLOCKLOOM_DATA_DIR", root.path().join("data"))
                .status()
                .unwrap();
            assert!(status.success());
            assert!(
                root.path()
                    .join("My plugins/com.example.health/plugin.json")
                    .is_file()
            );
            return;
        }

        let root = env::current_dir().unwrap();
        assert_eq!(
            blockloom_core::project::data_dir(),
            root.join("data/blockloom")
        );
        let backend = Backend::start(AppHandle::new(|_| {}));
        let mut pending = HashMap::new();
        fs::create_dir(root.join("My plugins")).unwrap();
        for (template, id, sealed) in [
            (Template::Declarative, "com.example.health", true),
            (Template::Portable, "com.example.portable", false),
            (Template::Native, "com.example.native", false),
            (Template::Engine, "com.example.engine", true),
        ] {
            let plugin = NewPlugin::prepare(&root, " Health ", id, "My plugins", template).unwrap();
            let (name, mut args) = tagged(&mut pending, Request::Create(plugin));
            assert_eq!(name, "plugin_new");
            assert_eq!(args["name"], "Health");
            let token = args
                .as_object_mut()
                .unwrap()
                .remove("_plugins")
                .unwrap()
                .as_u64()
                .unwrap();
            let mut result = backend.dispatch(name, args.clone()).unwrap();
            let Request::Create(plugin) = pending.remove(&token).unwrap() else {
                unreachable!()
            };
            assert_eq!(result["sealed"], sealed);
            assert!(plugin.message(&result).unwrap().contains(if sealed {
                "Preview"
            } else {
                "README.md"
            }));
            let folder = Path::new(&plugin.path);
            assert!(folder.join("plugin.json").is_file());
            assert!(folder.join("README.md").is_file());
            // The worker also refuses to overwrite files if a second request races the first.
            assert!(backend.dispatch(name, args).is_err());
            result["path"] = "elsewhere".into();
            assert!(plugin.message(&result).is_err());
            if sealed {
                let (name, args) = Request::add(&root, &plugin.path, "").unwrap().command();
                assert_eq!(name, "plugin_inspect");
                let details = backend.dispatch(name, args).unwrap();
                let preview = model::inspected(&root, plugin.path, details, None).unwrap();
                assert_eq!(preview.command().1["dryRun"], true);
            }
        }
    }
}
