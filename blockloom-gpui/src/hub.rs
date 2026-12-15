//! An integrated Hub. Projects open locally unless the user chooses their installed editor.
mod operations;

use crate::{Editor, sidebar::icon};
use gpui::{prelude::*, *};
use operations::{Job, Screen};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

#[derive(Default)]
pub(super) struct Hub {
    screen: Screen,
    data: Value,
    busy: Option<&'static str>,
    notice: String,
    error: String,
    scroll: ScrollHandle,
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
            "{} · Development {}",
            text(&editor["name"]),
            text(&editor["version"])
        )
    } else {
        format!("Blockloom {}", text(&editor["version"]))
    }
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

impl Editor {
    pub(super) fn manage_project(&mut self, path: &str, cx: &mut Context<Self>) {
        self.hub_run(Job::Show(Screen::Project(path.into())), cx);
    }

    fn hub_run(&mut self, job: Job, cx: &mut Context<Self>) {
        if self.hub.busy.is_some() || !self.state["project"].is_null() {
            return;
        }
        self.hub.notice.clear();
        self.hub.error.clear();
        if matches!(job, Job::Show(Screen::Projects)) {
            self.hub = Hub::default();
            self.request("refresh_library", json!({}), cx);
            cx.notify();
            return;
        }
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
                if hub.busy.take().is_none() || !this.state["project"].is_null() {
                    return;
                }
                match result {
                    Ok((screen, notice, data)) => {
                        hub.notice = notice.into();
                        match data {
                            Ok(data) => {
                                if hub.screen != screen {
                                    hub.scroll = ScrollHandle::new();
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
        self.library_button(label, false)
            .on_click(cx.listener(move |this, _, _, cx| this.hub_run(job.clone(), cx)))
    }

    fn confirm_hub(
        &self,
        label: &'static str,
        message: String,
        job: Job,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        self.library_button(label, false)
            .on_click(cx.listener(move |this, _, window, cx| {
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
        select: fn(PathBuf) -> Job,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        self.library_button(label, false)
            .on_click(cx.listener(move |_, _, _, cx| {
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
                        if this.hub.screen != Screen::Installations {
                            return;
                        }
                        match result {
                            Ok(Some(paths)) => {
                                if let Some(path) = paths.into_iter().next() {
                                    this.hub_run(select(path), cx);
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
        self.library_button("Show folder", false)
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

    fn hub_installations(&self, cx: &Context<Self>) -> Div {
        let list = rows(&self.hub.data);
        let mut view = div().child(
            actions()
                .child(self.hub_button("Get a release", Job::Show(Screen::Releases), cx))
                .child(self.hub_pick("Import release bundle…", Job::Import, cx))
                .child(self.hub_pick("Add local repository…", Job::Register, cx)),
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
        }
        view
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
            .child(bar)
            .child(div().pt_5().child(heading("Project editor")));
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
                self.library_button("Show file", false)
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
        if self.library.has_form() {
            return self.dashboard(window, cx).into_any_element();
        }
        let projects = matches!(self.hub.screen, Screen::Projects | Screen::Project(_));
        let mut header = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .px_6()
            .h(px(64.))
            .border_b_1()
            .border_color(self.kit.c("borderSoft"))
            .bg(self.kit.c("panel"))
            .child(
                div()
                    .font_weight(FontWeight::BOLD)
                    .text_size(px(19.))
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
        header = header.child(div().flex_1());
        if window.viewport_size().width > px(740.) {
            header = header.child(
                div()
                    .text_size(px(12.))
                    .mr_2()
                    .text_color(self.kit.c("textDim"))
                    .child(env!("CARGO_PKG_VERSION")),
            );
        }
        if self.hub.busy.is_none() {
            header = header.child(
                self.hub_button("Refresh", Job::Show(self.hub.screen.clone()), cx)
                    .child(icon(&self.kit, "refresh-cw")),
            );
        }
        let mut page = div()
            .tab_group()
            .size_full()
            .flex()
            .flex_col()
            .text_size(px(13.))
            .child(header);
        for (message, tone) in [(&self.hub.notice, "textDim"), (&self.hub.error, "danger")] {
            if !message.is_empty() {
                page = page.child(
                    div()
                        .px_6()
                        .pt_3()
                        .text_color(self.kit.c(tone))
                        .id(tone)
                        .max_h(px(90.))
                        .overflow_y_scroll()
                        .child(message.clone()),
                );
            }
        }
        if let Some(status) = self.hub.busy {
            return page.child(div().p_6().child(status)).into_any_element();
        }
        let body = match &self.hub.screen {
            Screen::Projects => {
                return page
                    .child(div().flex_1().min_h_0().child(self.dashboard(window, cx)))
                    .into_any_element();
            }
            Screen::Project(path) => self.hub_project(path, cx),
            Screen::Installations => self.hub_installations(cx),
            Screen::Editor(id) => self.hub_editor(id, cx),
            Screen::Releases => self.hub_releases(cx),
        };
        page.child(
            div()
                .id("hub-content")
                .overflow_y_scroll()
                .flex_1()
                .min_h_0()
                .track_scroll(&self.hub.scroll)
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
        if self.hub.projects_visible() {
            self.dashboard_key(event, window, cx);
            return;
        }
        if self.hub.busy.is_some() {
            return;
        }
        match event.keystroke.key.as_str() {
            "tab" if event.keystroke.modifiers.shift => window.focus_prev(cx),
            "tab" => window.focus_next(cx),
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
