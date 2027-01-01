//! The dashboard owns no project files. The backend publishes the library after each change.
mod forms;

use crate::{Editor, FONT_FAMILY, Kit, sidebar::icon};
use blockstitch_gpui::list_scroll::ListScroll;
use blockstitch_gpui::{
    controls::{ControlEvent, EditAction, StitchControl},
    popups::{MenuEvent, StitchMenu},
};
use blockstitch_view::popups::MenuItem;
use forms::Form;
use gpui::{prelude::*, *};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

#[derive(Default)]
pub(super) struct Library {
    search: Option<Entity<StitchControl>>,
    selected: Option<String>,
    menu: Option<Entity<StitchMenu>>,
    form: Option<Form>,
    opening: Option<PathBuf>,
    scroll: ScrollHandle,
}

impl Library {
    pub(super) fn failed_request(&mut self) -> Option<PathBuf> {
        if let Some(Form::New(draft)) = &mut self.form {
            draft.busy = false;
        }
        self.opening.take()
    }

    pub(super) fn has_form(&self) -> bool {
        self.form.is_some()
    }
}

struct ProjectTip {
    kit: Rc<Kit>,
    path: String,
    status: String,
}

impl Render for ProjectTip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .max_w(px(480.))
            .p_2()
            .rounded(px(6.))
            .border_1()
            .font_family(FONT_FAMILY)
            .text_size(px(12.))
            .border_color(self.kit.c("border"))
            .bg(self.kit.c("panelRaised"))
            .text_color(self.kit.c("text"))
            .child(div().child(self.path.clone()))
            .child(div().child(self.status.clone()))
    }
}

enum Pick {
    Open,
    Import,
    Locate(String),
    Parent(Entity<StitchControl>),
}

fn matches(entry: &Value, query: &str) -> bool {
    query.is_empty()
        || ["name", "path"].iter().any(|key| {
            entry[key]
                .as_str()
                .is_some_and(|s| s.to_lowercase().contains(query))
        })
}

#[derive(Clone, Copy)]
enum Selection {
    Previous,
    Next,
    Open,
}

// Keep the folder identity across refreshes, but scroll by visible row, including missing folders.
fn project_selection<'a>(
    entries: &'a [Value],
    query: &str,
    selected: Option<&str>,
    action: Selection,
) -> Option<(usize, &'a str)> {
    let term = query.trim().to_lowercase();
    let mut rows = entries
        .iter()
        .filter(|e| matches(e, &term))
        .enumerate()
        .filter(|(_, e)| e["available"] == true)
        .filter_map(|(row, e)| Some((row, e["path"].as_str().filter(|p| !p.is_empty())?)));
    let Some(path) = selected else {
        return match action {
            Selection::Previous => rows.last(),
            Selection::Open if term.is_empty() => None,
            Selection::Open | Selection::Next => rows.next(),
        };
    };
    let mut previous = None;
    while let Some(item) = rows.next() {
        if item.1 == path {
            return match action {
                Selection::Previous => previous.or(Some(item)),
                Selection::Next => rows.next().or(Some(item)),
                Selection::Open => Some(item),
            };
        }
        previous = Some(item);
    }
    None
}

fn status(entry: &Value) -> (String, bool) {
    let label = entry["installation_label"]
        .as_str()
        .unwrap_or("No editor set");
    if entry["available"] != true {
        (
            entry["error"]
                .as_str()
                .unwrap_or("The folder is unavailable.")
                .into(),
            true,
        )
    } else if entry["wrong_editor"] == true {
        (
            format!("Set to {label}. Opening here needs confirmation."),
            true,
        )
    } else if entry["in_use"] == true {
        (
            "Open in another editor. Opening here joins that session.".into(),
            true,
        )
    } else {
        (label.into(), false)
    }
}

fn opened(now: u64, timestamp: u64) -> String {
    if timestamp == 0 {
        return "Never opened".into();
    }
    match now.saturating_sub(timestamp) / 86400 {
        0 => "Opened today".into(),
        1 => "Opened yesterday".into(),
        days => format!("Opened {days} days ago"),
    }
}

fn importable(path: &Path) -> bool {
    path.is_dir()
        || path.extension().is_some_and(|ext| {
            ext.eq_ignore_ascii_case("blockloom") || ext.eq_ignore_ascii_case("zip")
        })
}

fn short_path(path: &str) -> String {
    let parts: Vec<_> = path.split(['/', '\\']).filter(|s| !s.is_empty()).collect();
    if parts.len() > 3 {
        format!("…/{}", parts[parts.len() - 3..].join("/"))
    } else {
        path.to_owned()
    }
}

impl Editor {
    pub(super) fn watch_library(window: &mut Window, cx: &mut Context<Self>) {
        cx.observe_window_activation(window, |this, window, _| {
            if window.is_window_active() {
                this.refresh_library();
            }
        })
        .detach();
        cx.spawn(async move |editor, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(3)).await;
                if editor.update(cx, |this, _| this.refresh_library()).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn refresh_library(&self) {
        if self.state["project"].is_null() && self.library.opening.is_none() {
            let _ = self.commands.send(("refresh_library", json!({})));
        }
    }

    pub(super) fn open_folder(&mut self, path: &Path, cx: &mut Context<Self>) {
        if self.library.opening.is_none() {
            self.library.opening = Some(path.to_owned());
            self.request("open_project", json!({"path": path}), cx);
            cx.notify();
        }
    }

    pub(super) fn project_error(
        &mut self,
        error: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let opening = self.library.failed_request();
        if let Some(message) = error.strip_prefix("wrong-editor:")
            && let Some(path) = opening
        {
            let mut choices = vec!["Cancel", "Open once"];
            if blockloom_core::hub::running_installation().is_some() {
                choices.push("Use this editor for the project");
            }
            let answer = window.prompt(
                PromptLevel::Warning,
                message.trim(),
                Some("Opening may update the project. A copy is kept in .blockloom/backups first. Open once keeps the current editor binding."),
                &choices,
                cx,
            );
            cx.spawn(async move |editor, cx| {
                if let Ok(choice @ (1 | 2)) = answer.await {
                    let _ = editor.update(cx, |this, cx| {
                        if this.state["project"].is_null() {
                            let mut args = json!({"path": path, "other_editor": true});
                            if choice == 2 {
                                args["rebind"] = true.into();
                            }
                            this.library.opening = Some(path);
                            this.request("open_project", args, cx);
                            cx.notify();
                        }
                    });
                }
            })
            .detach();
        } else if let Some(message) = error.strip_prefix("save-failed:") {
            let project = self.state["project_path"].clone();
            let answer = window.prompt(
                PromptLevel::Warning,
                message.trim(),
                Some("The project is still open. Fix the problem and retry, or discard unsaved changes."),
                &["Cancel", "Retry", "Discard changes"],
                cx,
            );
            cx.spawn(async move |editor, cx| {
                if let Ok(choice @ (1 | 2)) = answer.await {
                    let _ = editor.update(cx, |this, cx| {
                        if !project.is_null() && this.state["project_path"] == project {
                            if let Some(path) = opening {
                                this.library.opening = Some(path.clone());
                                this.request(
                                    "import_project",
                                    json!({"path":path,"discard":choice == 2}),
                                    cx,
                                );
                            } else {
                                this.request("close_project", json!({"discard": choice == 2}), cx);
                            }
                        }
                    });
                }
            })
            .detach();
        } else {
            self.error = Some(error);
        }
    }

    pub(super) fn import_project(&mut self, cx: &mut Context<Self>) {
        self.pick(Pick::Import, cx);
    }

    pub(super) fn export_project(&mut self, cx: &mut Context<Self>) {
        let project = self.state["project_path"].clone();
        let folder = std::path::Path::new(
            self.state["default_project_location"]
                .as_str()
                .unwrap_or("."),
        );
        let name = blockloom_core::project::folder_name(
            self.state["project"]["name"].as_str().unwrap_or("Project"),
        );
        let picker = cx.prompt_for_new_path(folder, Some(&format!("{name}.zip")));
        cx.spawn(async move |editor, cx| {
            let result = picker
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r.map_err(|e| e.to_string()));
            let _ = editor.update(cx, |this, cx| {
                if project != this.state["project_path"] {
                    return;
                }
                match result {
                    Ok(Some(path))
                        if path.extension().is_some_and(|e| {
                            e.eq_ignore_ascii_case("zip") || e.eq_ignore_ascii_case("blockloom")
                        }) =>
                    {
                        this.request("export_project", json!({"path":path}), cx);
                    }
                    Ok(Some(_)) => {
                        this.error = Some("Choose a file name ending in .zip or .blockloom.".into())
                    }
                    Ok(None) => return,
                    Err(e) => this.error = Some(format!("Couldn't choose an export file: {e}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn pick(&mut self, pick: Pick, cx: &mut Context<Self>) {
        let project = self.state["project_path"].clone();
        let (files, directories) = match pick {
            Pick::Import => (true, true),
            Pick::Open | Pick::Locate(_) | Pick::Parent(_) => (false, true),
        };
        let prompt = match pick {
            Pick::Open => "Open project",
            Pick::Import => "Import a game",
            Pick::Locate(_) => "Locate the project folder",
            Pick::Parent(_) => "Where to keep the project",
        };
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files,
            directories,
            multiple: false,
            prompt: Some(prompt.into()),
        });
        cx.spawn(async move |editor, cx| {
            let result = picker
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r.map_err(|e| e.to_string()));
            let _ = editor.update(cx, |this, cx| {
                if project != this.state["project_path"] {
                    return;
                }
                let path = match result {
                    Ok(paths) => {
                        let Some(path) = paths.and_then(|mut paths| paths.pop()) else {
                            return;
                        };
                        path
                    }
                    Err(e) => {
                        this.error = Some(format!("Couldn't open the file picker: {e}"));
                        cx.notify();
                        return;
                    }
                };
                match pick {
                    Pick::Open => this.open_folder(&path, cx),
                    Pick::Import => {
                        if importable(&path) {
                            this.library.opening = Some(path.clone());
                            this.request("import_project", json!({"path": path}), cx);
                            cx.notify();
                        } else {
                            this.error = Some(
                                "Can't import this file: choose a project folder, .zip archive, or .blockloom export."
                                    .into(),
                            );
                            cx.notify();
                        }
                    }
                    Pick::Locate(old) => {
                        this.request("locate_project", json!({"path":old, "folder":path}), cx)
                    }
                    Pick::Parent(field) => {
                        field.update(cx, |field, cx| field.set_text(&path.to_string_lossy(), cx));
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    pub(super) fn refresh_library_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(old) = self.library.search.take() {
            let text = old.read(cx).text().unwrap_or_default();
            let search = self.search_field(window, cx);
            search.update(cx, |input, cx| input.set_text(&text, cx));
            self.library.search = Some(search);
        }
    }

    fn search_field(&self, window: &mut Window, cx: &mut Context<Self>) -> Entity<StitchControl> {
        let search = self.library_field("Search projects", "", 210., window, cx);
        cx.subscribe(&search, |this, field, event: &ControlEvent, cx| {
            if this.library.search.as_ref() != Some(&field) {
                return;
            }
            match event {
                ControlEvent::Edited(_) => {
                    this.library.selected = None;
                    this.library.scroll.set_offset(point(px(0.), px(0.)));
                }
                ControlEvent::Accepted => this.select_project(Selection::Open, cx),
                ControlEvent::EditingFinished => this.library.selected = None,
                _ => return,
            }
            cx.notify();
        })
        .detach();
        search
    }

    fn select_project(&mut self, action: Selection, cx: &mut Context<Self>) {
        let Some(search) = &self.library.search else {
            return;
        };
        let Some(entries) = self.state["library"].as_array() else {
            return;
        };
        let query = search.read(cx).text().unwrap_or_default();
        if let Some((row, path)) =
            project_selection(entries, &query, self.library.selected.as_deref(), action)
        {
            if matches!(action, Selection::Open) {
                self.open_folder(&PathBuf::from(path), cx);
            } else {
                self.library.selected = Some(path.to_owned());
                self.library.scroll.scroll_to_item(row + 1); // Projects heading
            }
        } else {
            self.library.selected = None;
        }
        cx.notify();
    }

    pub(super) fn dashboard_key(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.modal.is_some() || self.library.menu.is_some() || self.library.opening.is_some() {
            return;
        }
        let modifiers = ev.keystroke.modifiers;
        match ev.keystroke.key.as_str() {
            "tab" if ev.keystroke.modifiers.shift => window.focus_prev(cx),
            "tab" => window.focus_next(cx),
            "escape" if self.library.has_form() => self.cancel_form(window, cx),
            _ if self.library.has_form() => return,
            _ if crate::shortcuts::action(&self.shortcuts, &ev.keystroke)
                == Some("editor.appSettings") =>
            {
                if !ev.is_held {
                    self.open_app_settings(window, cx);
                }
            }
            "f" if modifiers == Modifiers::secondary_key(cx) => {
                if self.library.search.is_none() {
                    self.library.search = Some(self.search_field(window, cx));
                }
                if let Some(search) = &self.library.search {
                    search.focus_handle(cx).focus(window, cx);
                    search.update(cx, |field, cx| field.edit(EditAction::SelectAll, cx));
                }
                cx.notify();
            }
            key @ ("up" | "down" | "escape") if !modifiers.modified() => {
                let Some(search) = &self.library.search else {
                    return;
                };
                if !search.focus_handle(cx).is_focused(window) {
                    return;
                }
                match key {
                    "up" => self.select_project(Selection::Previous, cx),
                    "down" => self.select_project(Selection::Next, cx),
                    _ => {
                        search.update(cx, |field, cx| field.set_text("", cx));
                        self.library.selected = None;
                        self.library.scroll.set_offset(point(px(0.), px(0.)));
                        self.focus.focus(window, cx);
                        cx.notify();
                    }
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn project_menu(
        &mut self,
        entry: Value,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items = vec![
            MenuItem {
                text: "Remove from list".into(),
                enabled: true,
                ..Default::default()
            },
            MenuItem::separator(),
            MenuItem {
                text: "Delete project folder".into(),
                enabled: true,
                danger: true,
                ..Default::default()
            },
        ];
        let menu = cx.new(|cx| {
            let mut menu = StitchMenu::new(self.kit.clone(), items, at, window, cx);
            menu.accessible_name = Some("Project options".into());
            menu
        });
        cx.subscribe_in(
            &menu,
            window,
            move |this, source, event: &MenuEvent, window, cx| {
                if this.library.menu.as_ref() != Some(source) {
                    return;
                }
                this.library.menu = None;
                this.focus.focus(window, cx);
                match event {
                    MenuEvent::Triggered(0) => {
                        this.request("forget_project", json!({"path": entry["path"]}), cx)
                    }
                    MenuEvent::Triggered(2) => this.confirm_delete(&entry, window, cx),
                    _ => {}
                }
                cx.notify();
            },
        )
        .detach();
        self.library.menu = Some(menu);
        cx.notify();
    }

    pub(super) fn library_button(&self, label: &'static str, primary: bool) -> Stateful<Div> {
        crate::frame::button(&self.kit, label, primary)
    }

    fn project_row(&self, entry: &Value, now: u64, cx: &Context<Self>) -> impl IntoElement {
        let kit = &self.kit;
        let path = entry["path"].as_str().unwrap_or_default().to_owned();
        let available = entry["available"] == true;
        let three_d = entry["mode"] == "ThreeD";
        let (status, warning) = status(entry);
        let accent = kit.c("textDim");
        let hover = kit.c("hover");
        let full_path = path.clone();
        let full_status = status.clone();
        let colors = kit.clone();
        let details = div()
            .id("details")
            .tooltip(move |_, cx| {
                cx.new(|_| ProjectTip {
                    kit: colors.clone(),
                    path: full_path.clone(),
                    status: full_status.clone(),
                })
                .into()
            })
            .flex_1()
            .min_w_0()
            .text_color(kit.c("textDim"))
            .text_size(px(12.))
            .child(
                div()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(14.))
                    .text_color(kit.c("text"))
                    .child(entry["name"].as_str().unwrap_or_default().to_owned()),
            )
            .child(div().truncate().child(short_path(&path)))
            .child(
                div()
                    .truncate()
                    .when(warning, |s| s.text_color(kit.c("warning")))
                    .child(status),
            );
        let row = div()
            .id(SharedString::from(path.clone()))
            .flex()
            .items_center()
            .gap_2()
            .h(px(70.))
            .w_full()
            .border_b_1()
            .border_color(kit.c("borderSoft"));
        if !available {
            let old = path.clone();
            return row
                .child(details)
                .child(self.library_button("Locate folder", false).on_click(
                    cx.listener(move |this, _, _, cx| this.pick(Pick::Locate(old.clone()), cx)),
                ))
                .child(
                    self.library_button("Remove from list", false)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.request("forget_project", json!({"path": path}), cx)
                        })),
                );
        }
        let entry = entry.clone();
        row.child(
            div()
                .id("open")
                .tab_index(0)
                .flex()
                .flex_1()
                .min_w_0()
                .h_full()
                .items_center()
                .gap_3()
                .px_2()
                .border_1()
                .border_color(transparent_black())
                .when(self.library.selected.as_ref() == Some(&path), |s| {
                    s.bg(hover).border_color(accent)
                })
                .focus_visible(move |s| s.border_color(accent))
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
                .child(icon(kit, if three_d { "box" } else { "square" }))
                .child(details)
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(kit.c("textDim"))
                        .child(if three_d { "3D" } else { "2D" }),
                )
                .child(
                    div()
                        .w(px(128.))
                        .text_right()
                        .text_size(px(12.))
                        .text_color(kit.c("textDim"))
                        .child(opened(now, entry["opened_at"].as_u64().unwrap_or(0))),
                )
                .on_click(
                    cx.listener(move |this, _, _, cx| this.open_folder(Path::new(&path), cx)),
                ),
        )
        .child(
            div()
                .id("options")
                .tab_index(0)
                .aria_label("Project options")
                .cursor_pointer()
                .border_1()
                .border_color(transparent_black())
                .rounded(px(6.))
                .p_2()
                .focus_visible(move |s| s.border_color(accent))
                .hover(move |s| s.bg(hover))
                .child(icon(kit, "ellipsis"))
                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    this.project_menu(entry.clone(), event.position(), window, cx)
                })),
        )
    }

    pub(super) fn dashboard(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        if self.library.opening.is_some() {
            return div().p_6().child("Opening project…").into_any_element();
        }
        if let Some(form) = &self.library.form {
            return self.render_form(form, window, cx).into_any_element();
        }
        self.check_reports(cx);
        let entries = self.state["library"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        if entries.len() > 4 && self.library.search.is_none() {
            self.library.search = Some(self.search_field(window, cx));
        }
        let kit = &self.kit;
        let query = self
            .library
            .search
            .as_ref()
            .and_then(|s| s.read(cx).text())
            .unwrap_or_default();
        let term = query.trim().to_lowercase();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let mut rows = div().id("projects").flex_1().min_h_0().tracked_list_scroll(
            window,
            cx,
            1.,
            Some(self.library.scroll.clone()),
        );
        let mut shown = entries.iter().filter(|e| matches(e, &term)).peekable();
        if entries.is_empty() {
            rows = rows
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(16.))
                        .child("No projects yet."),
                )
                .child(
                    div()
                        .text_color(kit.c("textDim"))
                        .child("Create one and it gets a folder of its own, assets and all."),
                );
        } else if shown.peek().is_none() {
            rows = rows.child(
                div()
                    .text_color(kit.c("textDim"))
                    .child(format!("No project matches “{query}”.")),
            );
        } else {
            rows = rows
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(kit.c("textDim"))
                        .child("Projects"),
                )
                .children(shown.map(|e| self.project_row(e, now, cx)));
        }
        let actions = div()
            .flex()
            .flex_wrap()
            .gap_2()
            .items_center()
            .child(
                self.library_button("Create project", true)
                    .on_click(cx.listener(|this, _, window, cx| this.new_project(window, cx))),
            )
            .child(
                self.library_button("Creature kit", false)
                    .child(icon(kit, "paw-print"))
                    .on_click(
                        cx.listener(|this, _, window, cx| this.open_creature_kit(window, cx)),
                    ),
            )
            .child(
                self.library_button("Room layout", false)
                    .child(icon(kit, "layout-grid"))
                    .on_click(cx.listener(|this, _, window, cx| this.open_layout(window, cx))),
            )
            .child(
                self.library_button("Open a folder", false)
                    .child(icon(kit, "folder-open"))
                    .on_click(cx.listener(|this, _, _, cx| this.pick(Pick::Open, cx))),
            )
            .child(
                self.library_button("Import a game", false)
                    .child(icon(kit, "upload"))
                    .on_click(cx.listener(|this, _, _, cx| this.pick(Pick::Import, cx))),
            )
            .child(div().flex_1())
            .children(self.library.search.clone())
            .child(
                crate::workspace::tool(kit, "App settings", "settings", false, false).on_click(
                    cx.listener(|this, _, window, cx| this.open_app_settings(window, cx)),
                ),
            );
        let page = div()
            .flex()
            .flex_col()
            .gap_3()
            .size_full()
            .p_6()
            .text_size(px(13.))
            .when(self.state["runtime_available"] != true, |page| {
                page.child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap_2()
                        .pb_3()
                        .border_b_1()
                        .border_color(kit.c("borderSoft"))
                        .child(icon(kit, "triangle-alert"))
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("Play unavailable"),
                        )
                        .child(
                            div()
                                .flex_1()
                                .text_size(px(12.))
                                .text_color(kit.c("textDim"))
                                .child("Place blockloom-runtime beside the editor to enable Play."),
                        ),
                )
            })
            .child(actions)
            .children(self.crash_notice(window, cx))
            .child(rows);
        page.children(self.library.menu.clone()).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{Selection::*, importable, matches, opened, project_selection, short_path, status};
    use serde_json::json;
    use std::path::Path;

    #[test]
    fn import_accepts_folders_zip_and_blockloom_exports() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("Pond");
        std::fs::create_dir_all(&folder).unwrap();
        assert!(importable(&folder));
        assert!(importable(Path::new("Pond.zip")));
        assert!(importable(Path::new("Pond.ZIP")));
        assert!(importable(Path::new("Pond.blockloom")));
        assert!(!importable(Path::new("Pond.txt")));
        assert!(!importable(&root.path().join("missing")));
    }

    #[test]
    fn search_checks_the_full_path_and_name_even_when_the_row_is_shortened() {
        let entry = json!({"path":"/Games/Private/WIP/Test", "name":"Pond", "available":true, "installation_label":"Development build"});
        assert_eq!(
            short_path(entry["path"].as_str().unwrap()),
            "…/Private/WIP/Test"
        );
        assert_eq!(short_path(r"C:\Games\WIP\Test"), "…/Games/WIP/Test");
        assert!(matches(&entry, "games"));
        assert!(matches(&entry, "ond"));
        assert!(!matches(&entry, "development"));
        assert_eq!(status(&entry), ("Development build".into(), false));
        assert_eq!(opened(86401, 0), "Never opened");
        assert_eq!(opened(86401, 1), "Opened yesterday");
        assert_eq!(opened(1, 2), "Opened today");
    }

    #[test]
    fn keyboard_search_skips_missing_folders_but_counts_their_rows() {
        let entries = [
            json!({"name":"Other", "available":true, "path":"/games/other"}),
            json!({"name":"Pond", "available":true, "path":"/games/a"}),
            json!({"name":"Pond", "available":false, "path":"/games/b"}),
            json!({"name":"River", "available":true, "path":"/pond/c", "wrong_editor":true}),
        ];
        let select = |path, action| project_selection(&entries, " POND ", path, action);
        let first = Some((0, "/games/a"));
        let last = Some((2, "/pond/c"));
        assert_eq!(select(None, Next), first);
        assert_eq!(select(None, Previous), last);
        assert_eq!(select(Some("/games/a"), Next), last);
        assert_eq!(select(Some("/pond/c"), Previous), first);
        assert_eq!(select(Some("/games/a"), Previous), first);
        assert_eq!(select(Some("/pond/c"), Next), last);
        assert_eq!(select(Some("/pond/c"), Open), last);
        assert_eq!(select(None, Open), first);
    }

    #[test]
    fn enter_never_opens_a_replacement_for_a_lost_selection() {
        let mut entries = [
            json!({"path":"/a", "available":true}),
            json!({"path":"/b", "available":true}),
        ];
        assert_eq!(project_selection(&entries, "", None, Open), None);
        assert_eq!(project_selection(&entries, "absent", None, Open), None);
        entries.swap(0, 1);
        assert_eq!(
            project_selection(&entries, "/", Some("/a"), Open),
            Some((1, "/a"))
        );
        entries[1]["available"] = false.into();
        assert_eq!(project_selection(&entries, "/", Some("/a"), Open), None);
        assert_eq!(
            project_selection(&entries[..1], "/", Some("/a"), Open),
            None
        );
    }

    #[test]
    fn missing_binding_and_ownership_warnings_have_distinct_actions() {
        let mut entry = json!({"available":false, "installation_label":"Blockloom 1", "wrong_editor":true, "in_use":true, "error":"Drive disconnected"});
        assert_eq!(status(&entry), ("Drive disconnected".into(), true));
        entry["available"] = true.into();
        assert!(status(&entry).0.contains("Blockloom 1"));
        entry["wrong_editor"] = false.into();
        assert!(status(&entry).0.contains("joins"));
    }
}
