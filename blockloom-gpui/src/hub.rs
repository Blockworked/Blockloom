//! Standalone Hub views. Opening a project hands it to its editor.
mod creation;
mod operations;

use crate::{Launcher, frame};
use blockstitch_gpui::controls::{ControlEvent, StitchControl};
use blockstitch_gpui::list_scroll::ListScroll;
use blockstitch_view::controls::{Control, Field};
use gpui::{prelude::*, *};
use operations::{Job, Screen};
use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Default)]
pub(super) struct Hub {
    screen: Screen,
    data: Value,
    busy: Option<&'static str>,
    notice: String,
    error: String,
    scroll: ScrollHandle,
    revision: u64,
    refreshing: bool,
    search: Option<Entity<StitchControl>>,
    creation: Option<creation::Draft>,
}

impl Hub {
    pub(super) fn projects_visible(&self) -> bool {
        self.screen == Screen::Projects && self.busy.is_none()
    }
}

fn rows(data: &Value) -> &[Value] {
    data.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn editor_name(editor: &Value) -> String {
    if editor["kind"] == "dev" {
        format!(
            "{} - Development {}",
            text(&editor["name"]),
            text(&editor["version"])
        )
    } else {
        format!("Blockloom {}", text(&editor["version"]))
    }
}

fn project_loom(data: &Value) -> Option<String> {
    data["loom"]["summary"].as_str().map(str::to_owned)
}

fn actions() -> Div {
    div().flex().flex_wrap().items_center().gap_2()
}

fn heading(label: impl Into<SharedString>) -> Div {
    div()
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(16.))
        .child(label.into())
}

impl Launcher {
    pub(super) fn load_projects(&mut self, cx: &mut Context<Self>) {
        self.hub_run(Job::Show(Screen::Projects), cx);
    }

    // Keep the rows mounted while focus returns from the editor or a file picker.
    // A newer action must always win over a slow registry read.
    pub(super) fn refresh_projects(&mut self, cx: &mut Context<Self>) {
        if self.hub.refreshing || !self.hub.projects_visible() {
            return;
        }
        self.hub.refreshing = true;
        let revision = self.hub.revision;
        let read = cx.background_spawn(async {
            Screen::Projects.load(&blockloom_hub_state::Hub::new(None, None))
        });
        cx.spawn(async move |launcher, cx| {
            let rows = read.await;
            let _ = launcher.update(cx, |this, cx| {
                this.hub.refreshing = false;
                if this.hub.revision == revision {
                    match rows {
                        Ok(data) if data == this.hub.data => return,
                        Ok(data) => this.hub.data = data,
                        Err(error) => this.hub.error = error.to_string(),
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn hub_run(&mut self, job: Job, cx: &mut Context<Self>) {
        if self.hub.busy.is_some() {
            return;
        }
        self.hub.revision += 1;
        self.hub.notice.clear();
        self.hub.error.clear();
        self.hub.busy = Some(job.progress());
        cx.notify();
        let task = cx.background_spawn(async move {
            let store = blockloom_hub_state::Hub::new(None, None);
            job.execute(&store).map(|(screen, message)| {
                let data = screen.load(&store);
                (screen, message, data)
            })
        });
        cx.spawn(async move |editor, cx| {
            let result = task.await;
            let _ = editor.update(cx, |this, cx| {
                let hub = &mut this.hub;
                if hub.busy.take().is_none() {
                    return;
                }
                match result {
                    Ok((screen, notice, data)) => {
                        hub.notice = notice.into();
                        match data {
                            Ok(data) => {
                                if hub.screen != screen {
                                    hub.scroll = ScrollHandle::new();
                                    hub.creation = None;
                                }
                                hub.screen = screen;
                                hub.data = data;
                            }
                            Err(e) => hub.error = e.to_string(),
                        }
                    }
                    Err(e) => hub.error = e.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn hub_button(&self, label: &'static str, job: Job, cx: &Context<Self>) -> Stateful<Div> {
        frame::button(&self.kit, label, false)
            .on_click(cx.listener(move |this, _, _, cx| this.hub_run(job.clone(), cx)))
    }

    fn confirm_hub(
        &self,
        label: &'static str,
        message: String,
        job: Job,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        frame::button(&self.kit, label, false).on_click(cx.listener(move |this, _, window, cx| {
            let answer =
                window.prompt(PromptLevel::Warning, &message, None, &["Cancel", label], cx);
            let job = job.clone();
            let screen = this.hub.screen.clone();
            cx.spawn(async move |editor, cx| {
                if let Ok(1) = answer.await {
                    let _ = editor.update(cx, |this, cx| {
                        if this.hub.screen == screen {
                            this.hub_run(job, cx);
                        }
                    });
                }
            })
            .detach();
        }))
    }

    fn hub_pick(
        &self,
        label: &'static str,
        select: impl Fn(PathBuf) -> Job + Clone + 'static,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        self.pick_directory(
            label,
            move |this, path, cx| this.hub_run(select(path), cx),
            cx,
        )
    }

    fn pick_directory(
        &self,
        label: &'static str,
        select: impl Fn(&mut Self, PathBuf, &mut Context<Self>) + Clone + 'static,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        frame::button(&self.kit, label, false).on_click(cx.listener(move |this, _, _, cx| {
            let select = select.clone();
            let origin = this.hub.screen.clone();
            let picker = cx.prompt_for_paths(PathPromptOptions {
                files: false,
                directories: true,
                multiple: false,
                prompt: Some(label.into()),
            });
            cx.spawn(async move |editor, cx| {
                let result = picker
                    .await
                    .map_err(|e| e.to_string())
                    .and_then(|r| r.map_err(|e| e.to_string()));
                let _ = editor.update(cx, |this, cx| {
                    if this.hub.screen != origin {
                        return;
                    }
                    match result {
                        Ok(Some(paths)) => {
                            if let Some(path) = paths.into_iter().next() {
                                select(this, path, cx);
                            }
                        }
                        Ok(None) => {}
                        Err(error) => {
                            this.hub.error = error;
                            cx.notify();
                        }
                    }
                });
            })
            .detach();
        }))
    }

    fn hub_folder(&self, path: &str, cx: &Context<Self>) -> Stateful<Div> {
        let folder = PathBuf::from(path);
        frame::button(&self.kit, "Show folder", false)
            .on_click(cx.listener(move |_, _, _, cx| cx.open_with_system(&folder)))
    }

    fn hub_row(&self, id: &str, title: &str, detail: &str) -> Stateful<Div> {
        div()
            .id(SharedString::from(id.to_owned()))
            .w_full()
            .flex()
            .gap_2()
            .items_center()
            .border_b_1()
            .border_color(self.kit.c("borderSoft"))
            .py_3()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .truncate()
                            .child(title.to_owned()),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(self.kit.c("textDim"))
                            .truncate()
                            .child(detail.to_owned()),
                    ),
            )
    }

    fn hub_projects(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let field = self
            .hub
            .search
            .get_or_insert_with(|| {
                let field = cx.new(|cx| {
                    let mut input = StitchControl::new(
                        Control::Field(Field {
                            placeholder_text: "Search projects".into(),
                            enabled: true,
                            ..Default::default()
                        }),
                        self.kit.clone(),
                        window,
                        cx,
                    );
                    input.size = Some((210., 34.));
                    input.set_accessible_name(Some("Search projects".into()), cx);
                    input
                });
                cx.subscribe(&field, |this, _, event: &ControlEvent, cx| {
                    if matches!(event, ControlEvent::Edited(_)) {
                        this.hub.scroll.set_offset(point(px(0.), px(0.)));
                        cx.notify();
                    }
                })
                .detach();
                field
            })
            .clone();
        let query = field
            .read(cx)
            .text()
            .unwrap_or_default()
            .trim()
            .to_lowercase();
        let mut view = div().child(
            actions()
                .child(
                    frame::button(&self.kit, "New project", true)
                        .on_click(cx.listener(|this, _, _, cx| this.hub_run(Job::New, cx))),
                )
                .child(self.hub_pick("Add existing project", Job::Remember, cx))
                .child(div().flex_1())
                .child(field),
        );
        let mut empty = true;
        for entry in rows(&self.hub.data) {
            let path = text(&entry["path"]);
            let name = text(&entry["name"]);
            if !name.to_lowercase().contains(&query) && !path.to_lowercase().contains(&query) {
                continue;
            }
            empty = false;
            let mut row = self.hub_row(path, name, path);
            if entry["available"] == true {
                row = row.child(self.hub_button(
                    "Editor and backups",
                    Job::Show(Screen::Project(path.into())),
                    cx,
                ));
                let label = if entry["active"] == true {
                    "Switch to editor"
                } else {
                    "Open"
                };
                row = row.child(self.hub_button(label, Job::Open(path.into()), cx));
            } else {
                let old = PathBuf::from(path);
                row = row.child(self.hub_pick(
                    "Locate folder",
                    move |new| Job::Relocate(old.clone(), new),
                    cx,
                ));
            }
            row = row.child(self.confirm_hub(
                "Remove",
                format!("Remove {name} from the project list? The folder will stay on disk."),
                Job::Forget(path.into()),
                cx,
            ));
            view = view.child(row);
        }
        if empty {
            view = view.child(div().pt_6().text_color(self.kit.c("textDim")).child(
                if query.is_empty() {
                    "Create a project or add an existing project folder."
                } else {
                    "No matching projects."
                },
            ));
        }
        view
    }

    fn hub_installations(&self, cx: &Context<Self>) -> Div {
        let list = rows(&self.hub.data);
        let mut view = div().child(
            actions()
                .child(self.hub_button("Get a release", Job::Show(Screen::Releases), cx))
                .child(self.hub_pick("Import release bundle", Job::Import, cx))
                .child(self.hub_pick("Add local repository", Job::Register, cx)),
        );
        if list.is_empty() {
            view =
                view.child(div().pt_6().text_color(self.kit.c("textDim")).child(
                    "No editors installed. Get a release or add a local Blockloom repository.",
                ));
        }
        for entry in list {
            let id = text(&entry["id"]);
            let status = if entry["running"].as_u64().unwrap_or(0) > 0 {
                "In use"
            } else if entry["prepared"] == true {
                "Build ready to install"
            } else if entry["status"] == "ready" {
                "Ready"
            } else {
                "Build required"
            };
            let location = entry["repo"]
                .as_str()
                .unwrap_or_else(|| text(&entry["path"]));
            view = view.child(
                self.hub_row(id, &editor_name(entry), location)
                    .child(div().text_color(self.kit.c("textDim")).child(status))
                    .child(self.hub_button("Manage", Job::Show(Screen::Editor(id.into())), cx)),
            );
        }
        view
    }

    fn hub_editor(&self, id: &str, cx: &Context<Self>) -> Div {
        let data = &self.hub.data;
        let editor = &data["editor"];
        let usage = &data["usage"];
        let bound = rows(&usage["bound"]).iter().map(text).collect::<Vec<_>>();
        let running =
            usage["running"].as_u64().unwrap_or(0) > 0 || !rows(&usage["active"]).is_empty();
        let ready = editor["status"] == "ready";
        let name = editor_name(editor);
        let mut bar = actions().child(self.hub_folder(text(&data["path"]), cx));
        if !running {
            if editor["kind"] == "dev" {
                bar = bar.child(self.confirm_hub(
                    if ready { "Rebuild" } else { "Build" },
                    format!(
                        "Build the editor from {}? This runs the repository's build scripts.",
                        text(&editor["repo"])
                    ),
                    Job::Build(id.into()),
                    cx,
                ));
                if let Some(build) = data["pending"]["build_id"].as_str() {
                    bar = bar.child(self.confirm_hub(
                        "Install build",
                        format!("Install this build of {name} with its current modules?"),
                        Job::InstallBuild(id.into(), build.into()),
                        cx,
                    ));
                }
            }
            if bound.is_empty() {
                bar = bar.child(self.confirm_hub("Uninstall", format!("Remove {name} and its installed tools? Your project files and source checkout are kept."),Job::Remove(id.into()),cx)
                    .text_color(self.kit.c("danger")));
            }
        }
        let mut view = div()
            .child(heading(name))
            .child(
                div()
                    .py_2()
                    .text_color(self.kit.c("textDim"))
                    .child(text(&data["path"]).to_owned()),
            )
            .child(bar);
        if !bound.is_empty() {
            view = view.child(div().pt_3().child(format!("Used by {}", bound.join(", "))));
        }
        if running {
            view = view.child(
                div()
                    .pt_3()
                    .child("Close this editor before changing its installation."),
            );
        }
        if ready {
            view = view.child(div().pt_5().child(heading("Android modules")));
            for module in rows(&data["modules"]) {
                let key = text(&module["id"]);
                let label = text(&module["label"]);
                let size = format!("About {} MiB", module["approx_mib"]);
                let mut row = self.hub_row(key, label, &size);
                if editor["tools"].get(key).is_some() {
                    row = row.child("Installed");
                } else if !running {
                    row = row.child(self.confirm_hub(
                        "Add module",
                        format!("Download and install {label}? {size}."),
                        Job::AddModule(id.into(), key.into()),
                        cx,
                    ));
                }
                view = view.child(row);
            }
            view = view.children(self.hub_platforms(id, &data["export_platforms"], cx));
            let languages = &data["script_languages"];
            if languages["supported"].as_bool() == Some(true) {
                view = view.child(div().pt_5().child(heading("Script languages")));
                view = view.child(
                    div().py_2().text_color(self.kit.c("textDim")).child(
                        "Rust scripts build with the toolchain Blockloom ships. Add another language's toolchain here; every editor shares it.",
                    ),
                );
                for language in rows(&languages["languages"]) {
                    let key = text(&language["id"]);
                    let label = text(&language["label"]);
                    let size = format!("About {} MiB", language["approx_mib"]);
                    let mut row = self.hub_row(key, label, &size);
                    if language["installed"].as_bool() == Some(true) {
                        row = row.child("Installed");
                    } else {
                        row = row.child(self.confirm_hub(
                            "Add language",
                            format!("Download and install {label}? {size} at most."),
                            Job::AddLanguage(id.into(), key.into()),
                            cx,
                        ));
                    }
                    view = view.child(row);
                }
            }
        }
        view
    }

    /// The other desktops this editor's version can build games for.
    fn hub_platforms(&self, id: &str, data: &Value, cx: &Context<Self>) -> Option<Div> {
        let platforms = rows(&data["platforms"]);
        if platforms.is_empty() {
            return None;
        }
        let mut view = div()
            .child(div().pt_5().child(heading("Export platforms")))
            .child(div().py_2().text_color(self.kit.c("textDim")).child(
                "Build games for another desktop from this one. A project with engine plugins also needs the platform's engine.",
            ));
        for platform in platforms {
            let key = text(&platform["id"]);
            let label = text(&platform["label"]);
            let size = format!("About {} MiB", platform["approx_mib"]);
            let mut row = self.hub_row(key, label, &size);
            if platform["installed"] == true {
                if platform["engine"] == false
                    && let Some(engine) = platform["engine_mib"].as_u64()
                {
                    row = row.child(self.confirm_hub(
                        "Add engine",
                        format!("Download the engine for {label}? About {engine} MiB."),
                        Job::AddPlatform(id.into(), key.into(), true),
                        cx,
                    ));
                }
                row = row.child(self.confirm_hub(
                    "Remove",
                    format!("Remove the files for building {label} games?"),
                    Job::RemovePlatform(id.into(), key.into()),
                    cx,
                ));
            } else {
                row = row.child(self.confirm_hub(
                    "Add platform",
                    format!("Download what building games for {label} needs? {size}."),
                    Job::AddPlatform(id.into(), key.into(), false),
                    cx,
                ));
            }
            view = view.child(row);
        }
        Some(view)
    }

    fn hub_releases(&self, cx: &Context<Self>) -> Div {
        let releases = rows(&self.hub.data["releases"]);
        let mut view = div().child(heading("Available releases"));
        if releases.is_empty() {
            view = view.child(
                div()
                    .pt_3()
                    .child("No releases available for this computer."),
            );
        }
        for release in releases {
            let version = text(&release["version"]);
            let size = format!(
                "{:.1} MiB",
                release["size"].as_f64().unwrap_or(0.) / 1048576.
            );
            let mut row = self.hub_row(version, &format!("Blockloom {version}"), &size);
            if release["installed"] == true {
                row = row.child("Installed");
            } else {
                row = row.child(self.confirm_hub("Install",format!("Download and install Blockloom {version} ({size})? You can add Android modules later."),
                    Job::Download(version.into(),text(&release["sha256"]).into()),cx));
            }
            view = view.child(row);
        }
        view
    }

    fn hub_project(&self, path: &Path, cx: &Context<Self>) -> Div {
        let data = &self.hub.data;
        let project = &data["project"];
        let active = data["active"] == true;
        let chosen = project["installation"].as_str();
        let ready: Vec<_> = rows(&data["editors"])
            .iter()
            .filter(|row| row["status"] == "ready")
            .collect();
        let mut bar = actions().child(self.hub_folder(text(&project["path"]), cx));
        if active {
            bar = bar.child(self.hub_button("Switch to editor", Job::Focus(path.into()), cx));
        } else {
            bar = bar.child(self.hub_button("Back up project", Job::Backup(path.into()), cx));
            if chosen.is_some_and(|id| ready.iter().any(|row| row["id"] == id)) {
                bar = bar.child(self.hub_button(
                    "Open in assigned editor",
                    Job::Launch(path.into()),
                    cx,
                ));
            }
        }
        let mut view = div()
            .child(heading(text(&project["name"]).to_owned()))
            .child(
                div()
                    .py_2()
                    .text_color(self.kit.c("textDim"))
                    .child(text(&project["path"]).to_owned()),
            )
            .child(bar);
        if let Some(summary) = project_loom(data) {
            view = view.child(div().pt_5().child(heading("Loom"))).child(
                div()
                    .pt_2()
                    .child(summary)
                    .children(
                        data["loom"]["reason"]
                            .as_str()
                            .map(|reason| format!("Reviewer's note: {reason}")),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(self.kit.c("textDim"))
                            .child("As of the last check in Publish to Loom. Open the project in its editor to publish changes."),
                    ),
            );
            if let Some(url) = data["loom"]["url"].as_str() {
                let (open, copy) = (url.to_owned(), url.to_owned());
                view =
                    view.child(
                        actions()
                            .pt_2()
                            .child(
                                frame::button(&self.kit, "Open on Loom", false)
                                    .on_click(move |_, _, cx| cx.open_url(&open)),
                            )
                            .child(frame::button(&self.kit, "Copy link", false).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                                    this.hub.notice = "Copied the game link.".into();
                                    cx.notify();
                                }),
                            )),
                    );
            }
        }
        view = view.child(div().pt_5().child(heading("Project editor")));
        if active {
            view = view.child(div().pt_2().child("Close the project in its editor before changing the binding or restoring a backup."));
        }
        if let Some(id) = chosen
            && !ready.iter().any(|row| row["id"] == id)
        {
            view = view.child(
                div()
                    .pt_2()
                    .text_color(self.kit.c("warning"))
                    .child(format!("The assigned editor ({id}) is unavailable.")),
            );
        }
        if ready.is_empty() {
            view = view.child(
                div()
                    .pt_2()
                    .child("Add an editor on the Installations tab to assign it to this project."),
            );
        }
        for editor in ready {
            let id = text(&editor["id"]);
            let name = editor_name(editor);
            let mut row = self.hub_row(id, &name, text(&editor["path"]));
            if chosen == Some(id) {
                row = row.child("Assigned");
            } else if !active {
                row = row.child(self.confirm_hub(
                    "Use this editor",
                    format!(
                        "Assign {name} to this project? The Hub will back up the project first."
                    ),
                    Job::Bind(path.into(), id.into()),
                    cx,
                ));
            }
            view = view.child(row);
        }
        view = view.child(div().pt_5().child(heading("Backups")));
        if rows(&data["backups"]).is_empty() {
            view = view.child(
                div()
                    .pt_2()
                    .text_color(self.kit.c("textDim"))
                    .child("No backups yet."),
            );
        }
        for backup in rows(&data["backups"]) {
            let name = text(&backup["name"]);
            let mut row = self.hub_row(
                name,
                name,
                &format!(
                    "{:.1} MiB",
                    backup["size"].as_f64().unwrap_or(0.) / 1048576.
                ),
            );
            let file = PathBuf::from(text(&backup["path"]));
            row = row.child(
                frame::button(&self.kit, "Show file", false)
                    .on_click(cx.listener(move |_, _, _, cx| cx.reveal_path(&file))),
            );
            if !active {
                row = row.child(self.confirm_hub("Restore",format!("Restore {name}? The Hub will save a backup of the current files before replacing them."),Job::Restore(path.into(),name.into()),cx));
            }
            view = view.child(row);
        }
        view
    }

    pub(super) fn hub_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let projects = matches!(
            self.hub.screen,
            Screen::Projects | Screen::Project(_) | Screen::NewProject
        );
        let mut header = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .pl_4()
            .pr_2()
            .h(px(frame::HEADER))
            .border_b_1()
            .border_color(self.kit.c("borderSoft"))
            .bg(self.kit.c("panel"))
            .child(frame::logo(window))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(15.))
                    .mr_3()
                    .child("Blockloom Hub"),
            );
        for (label, target, current) in [
            ("Projects", Screen::Projects, projects),
            ("Installations", Screen::Installations, !projects),
        ] {
            let hover = self.kit.c("hover");
            let focus = self.kit.c("accent");
            header = header.child(
                div()
                    .id(label)
                    .tab_index(0)
                    .rounded(px(6.))
                    .px_3()
                    .py_2()
                    .border_1()
                    .border_color(transparent_black())
                    .focus_visible(move |s| s.border_color(focus))
                    .when(current, |s| {
                        s.bg(self.kit.c("panelRaised"))
                            .font_weight(FontWeight::SEMIBOLD)
                    })
                    .when(!current, |s| {
                        s.text_color(self.kit.c("textDim"))
                            .hover(move |s| s.bg(hover))
                    })
                    .child(label)
                    .when(self.hub.busy.is_none(), |s| {
                        s.cursor_pointer()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.focus.focus(window, cx);
                                this.hub_run(Job::Show(target.clone()), cx)
                            }))
                    }),
            );
        }
        header = header.child(frame::drag_area(window, self.moving.clone()));
        if window.viewport_size().width > px(740.) {
            header = header.child(
                div()
                    .text_size(px(12.))
                    .mr_2()
                    .text_color(self.kit.c("textDim"))
                    .child(env!("CARGO_PKG_VERSION")),
            );
        }
        if self.hub.busy.is_none() && window.viewport_size().width >= px(736.) {
            header = header.child(
                self.hub_button("Refresh", Job::Show(self.hub.screen.clone()), cx)
                    .child(frame::icon(&self.kit, "refresh-cw", 15., "text")),
            );
        }
        let mut page = div()
            .tab_group()
            .size_full()
            .flex()
            .flex_col()
            .text_size(px(13.))
            .child(frame::finish_header(header, &self.kit, window));
        for (message, tone) in [(&self.hub.notice, "textDim"), (&self.hub.error, "danger")] {
            if !message.is_empty() {
                page = page.child(
                    div()
                        .px_6()
                        .pt_3()
                        .text_color(self.kit.c(tone))
                        .id(tone)
                        .max_h(px(90.))
                        .list_scroll_y(window, cx)
                        .child(message.clone()),
                );
            }
        }
        if let Some(status) = self.hub.busy {
            return page.child(div().p_6().child(status)).into_any_element();
        }
        let body = match &self.hub.screen {
            Screen::Projects => self.hub_projects(window, cx),
            Screen::NewProject => self.creation_form(window, cx),
            Screen::Project(path) => self.hub_project(path, cx),
            Screen::Installations => self.hub_installations(cx),
            Screen::Editor(id) => self.hub_editor(id, cx),
            Screen::Releases => self.hub_releases(cx),
        };
        page.child(
            div()
                .id("hub-content")
                .tracked_list_scroll(window, cx, 1., Some(self.hub.scroll.clone()))
                .flex_1()
                .min_h_0()
                .p_6()
                .child(body),
        )
        .into_any_element()
    }

    pub(super) fn hub_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.hub.busy.is_some() {
            return;
        }
        match event.keystroke.key.as_str() {
            "tab" if event.keystroke.modifiers.shift => window.focus_prev(cx),
            "tab" => window.focus_next(cx),
            "f" if event.keystroke.modifiers == Modifiers::secondary_key(cx)
                && self.hub.projects_visible() =>
            {
                if let Some(field) = &self.hub.search {
                    field.focus_handle(cx).focus(window, cx);
                }
            }
            "escape" if self.hub.projects_visible() => {
                if let Some(field) = &self.hub.search {
                    field.update(cx, |field, cx| field.set_text("", cx));
                }
                self.focus.focus(window, cx);
                cx.notify();
            }
            "escape" => {
                let target = match self.hub.screen {
                    Screen::Editor(_) | Screen::Releases => Screen::Installations,
                    _ => Screen::Projects,
                };
                self.focus.focus(window, cx);
                self.hub_run(Job::Show(target), cx);
            }
            _ => return,
        }
        cx.stop_propagation();
    }
}
