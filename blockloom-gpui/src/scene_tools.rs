//! Native actor and scene tools share draft handling and a single undo boundary.
mod authoring;
mod graph;
mod lighting;
mod linked;
mod material;
mod model;
mod normals;
mod operations;
mod terrain;
#[cfg(test)]
mod tests;

use crate::{Editor, dialogs::Content, frame};
use blockstitch_gpui::list_scroll::ListScroll;
use blockstitch_gpui::{
    controls::{ControlEvent, Kit, StitchControl},
    popups::StitchDialog,
};
use blockstitch_view::{
    controls::{Combo, Control, Field, Switch},
    popups::Dialog,
};
use gpui::{prelude::*, *};
use model::{Kind, Sheet};
use operations::Operation;
use serde_json::Value;
use std::{
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
};

pub(super) fn request_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

pub(crate) fn dispatch(
    backend: &blockloom_app::Backend,
    name: &str,
    args: Value,
) -> Result<Value, String> {
    match name {
        linked::COMMAND => linked::dispatch(backend, args),
        normals::BAKE => normals::dispatch(backend, args),
        _ => graph::storage::dispatch(backend, name, args),
    }
}

enum Action {
    Close,
    Bake,
    Submit(Option<Operation>),
}

pub(super) struct Form {
    kit: Rc<Kit>,
    sheet: Sheet,
    graph: graph::Draft,
    preview: graph::Preview,
    authoring: authoring::Tools,
    width: f64,
    folder: std::path::PathBuf,
    page: usize,
    controls: Vec<Entity<StitchControl>>,
    error: String,
    pending: Option<u64>,
}
impl EventEmitter<Action> for Form {}

impl Editor {
    pub(super) fn open_scene_tool(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.modal.is_some() {
            return;
        }
        let sheet = match Sheet::new(id, &self.state) {
            Ok(sheet) => sheet,
            Err(e) => {
                self.error = Some(e);
                cx.notify();
                return;
            }
        };
        let inset = 2. * frame::inset(window);
        let has_graph = sheet.pages.iter().any(|page| page.name == graph::TITLE);
        let (max_width, max_height) = if has_graph {
            (1030., 640.)
        } else {
            (690., 482.)
        };
        let width = (f64::from(window.viewport_size().width) - inset - 36.).clamp(400., max_width);
        let height =
            (f64::from(window.viewport_size().height) - inset - 128.).clamp(220., max_height);
        let spec = Dialog {
            title: sheet.title.clone(),
            width,
            content_height: height,
            show_close: true,
            buttons: vec![],
        };
        let body = cx.new(|cx| {
            let mut form = Form {
                kit: self.kit.clone(),
                sheet,
                graph: Default::default(),
                preview: Default::default(),
                authoring: Default::default(),
                width: width - 44.,
                folder: self.state["project_path"]
                    .as_str()
                    .unwrap_or_default()
                    .into(),
                page: 0,
                controls: vec![],
                error: String::new(),
                pending: None,
            };
            form.select(0, window, cx);
            form
        });
        let view =
            cx.new(|cx| StitchDialog::new(self.kit.clone(), spec, body.clone().into(), window, cx));
        let key = view.entity_id();
        cx.subscribe_in(
            &body,
            window,
            move |this, form, event: &Action, window, cx| {
                if this
                    .modal
                    .as_ref()
                    .is_none_or(|m| m.view.entity_id() != key)
                {
                    return;
                }
                match event {
                    Action::Close => this.dismiss_dialog(window, cx),
                    Action::Bake => form.update(cx, |form, cx| form.bake(this, cx)),
                    Action::Submit(op) => {
                        form.update(cx, |form, cx| form.submit(this, *op, window, cx))
                    }
                }
            },
        )
        .detach();
        self.show_dialog(view, Content::Scene(body), window, cx);
    }
}

impl Form {
    pub(super) fn busy(&self) -> bool {
        self.pending.is_some()
    }
    pub(super) fn reply(
        &mut self,
        token: u64,
        result: Result<Value, String>,
        cx: &mut Context<Self>,
    ) {
        if self.pending != Some(token) {
            return;
        }
        self.pending = None;
        match result {
            Ok(value) if self.authoring.baking => self.baked(value),
            Ok(_) => cx.emit(Action::Close),
            Err(e) => self.error = e,
        }
        self.authoring.baking = false;
        cx.notify();
    }

    fn submit(
        &mut self,
        editor: &Editor,
        op: Option<Operation>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy() {
            return;
        }
        if let Err(e) = self.sheet.check(&editor.state) {
            self.error = e;
            cx.notify();
            return;
        }
        let data = match self.sheet.data() {
            Ok(d) => d,
            Err((i, e)) => {
                self.select(i, window, cx);
                self.error = e;
                cx.notify();
                return;
            }
        };
        if !self.graph.valid() || self.graph.dirty && op.is_some() {
            self.error = "Finish or reset your node graph first.".into();
            cx.notify();
            return;
        }
        let command = if self.graph.dirty {
            match self.graph.command(&self.sheet, data) {
                Ok(cmd) => Some(cmd),
                Err(error) => {
                    self.error = error;
                    cx.notify();
                    return;
                }
            }
        } else if let Some(op) = op {
            match self.sheet.operation(self.page, op, data) {
                Ok(cmd) => Some(cmd),
                Err(e) => {
                    self.error = e;
                    cx.notify();
                    return;
                }
            }
        } else {
            self.sheet.command(data)
        };
        let Some(command) = command else {
            cx.emit(Action::Close);
            return;
        };
        self.send(editor, command, cx);
    }

    fn send(
        &mut self,
        editor: &Editor,
        (cmd, mut args): crate::backend::Command,
        cx: &mut Context<Self>,
    ) {
        let token = request_id();
        args["_scene_tool"] = token.into();
        if editor.commands.send((cmd, args)).is_err() {
            self.error = "Editor stopped. Reopen Blockloom.".into();
        } else {
            self.pending = Some(token);
            self.error.clear();
        }
        cx.notify();
    }

    fn browse(&self, index: usize, cx: &mut Context<Self>) {
        let page = self.page;
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose a project file".into()),
        });
        cx.spawn(async move |form, cx| {
            let choice = picker
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r.map_err(|e| e.to_string()));
            let _ = form.update(cx, |this, cx| {
                if this.busy() {
                    return;
                }
                let path = match choice {
                    Ok(Some(mut paths)) => match paths.pop() {
                        Some(path) => path,
                        None => return,
                    },
                    Ok(None) => return,
                    Err(e) => {
                        this.error = e;
                        cx.notify();
                        return;
                    }
                };
                match path.strip_prefix(&this.folder) {
                    Ok(relative) => {
                        let text = relative.to_string_lossy().replace('\\', "/");
                        this.sheet.drafts[page][index] = text.clone();
                        this.authoring.changed(
                            &this.sheet.pages[page].fields[index].path,
                            &text,
                            cx,
                        );
                        if page == this.page {
                            this.controls[index].update(cx, |v, cx| v.set_text(&text, cx));
                        }
                        this.error.clear();
                    }
                    Err(_) => {
                        this.error =
                            "Import the file into this project first, then choose it here.".into()
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn select(&mut self, page: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        self.begin_authoring(page, window, cx);
        self.page = page;
        self.controls.clear();
        self.error.clear();
        if self.sheet.pages[page].name == graph::TITLE {
            self.load_graph(window, cx);
            cx.notify();
            return;
        }
        let available = self.width - 172.;
        let width = if available < 340. {
            available
        } else {
            available - 154.
        };
        for (i, p) in self.sheet.pages[page].fields.iter().enumerate() {
            let text = &self.sheet.drafts[page][i];
            let kind = p.kind;
            let spec = match kind {
                Kind::Toggle => Control::Switch(Switch {
                    name: p.label.into(),
                    checked: text == "true",
                    enabled: true,
                    ..Default::default()
                }),
                Kind::Choice(items) => Control::Combo(Combo {
                    model: items.iter().map(|s| s.to_string()).collect(),
                    current_index: items.iter().position(|s| s == text).unwrap_or(usize::MAX),
                    placeholder_text: "Choose".into(),
                    enabled: true,
                    ..Default::default()
                }),
                _ => Control::Field(Field {
                    text: text.clone(),
                    placeholder_text: if matches!(kind, Kind::Path) {
                        "Project path".into()
                    } else {
                        String::new()
                    },
                    enabled: true,
                    ..Default::default()
                }),
            };
            let input = cx.new(|cx| {
                let mut v = StitchControl::new(spec, self.kit.clone(), window, cx);
                v.size = Some((
                    match kind {
                        Kind::Toggle => available,
                        Kind::Path => width - 90.,
                        Kind::Color => width - 36.,
                        _ => width,
                    },
                    32.,
                ));
                v.set_accessible_name(Some(p.label.into()), cx);
                v
            });
            cx.subscribe(&input, move |this, source, event: &ControlEvent, cx| {
                if this.page != page || this.controls.get(i) != Some(&source) || this.busy() {
                    return;
                }
                let value = match (event, kind) {
                    (ControlEvent::Edited(text), _) => text.clone(),
                    (ControlEvent::Toggled(b), _) => b.to_string(),
                    (ControlEvent::Selected(idx), Kind::Choice(items)) => match items.get(*idx) {
                        Some(v) => v.to_string(),
                        None => return,
                    },
                    _ => return,
                };
                this.authoring
                    .changed(&this.sheet.pages[page].fields[i].path, &value, cx);
                this.sheet.drafts[page][i] = value;
                this.error.clear();
                cx.notify();
            })
            .detach();
            self.controls.push(input);
        }
        cx.notify();
    }
}

impl Render for Form {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let kit = &self.kit;
        let mut tabs = div()
            .id("scene-sections")
            .flex_none()
            .w(px(146.))
            .h_full()
            .pr_2()
            .border_r_1()
            .border_color(kit.c("borderSoft"))
            .list_scroll_y(window, cx);
        for (i, page) in self.sheet.pages.iter().enumerate() {
            let hover = kit.c("hover");
            tabs = tabs.child(
                div()
                    .id(("scene-section", i))
                    .w_full()
                    .rounded(px(6.))
                    .p_2()
                    .cursor_pointer()
                    .when(i == self.page, |v| {
                        v.bg(kit.c("hover"))
                            .border_color(kit.c("textDim"))
                            .text_color(kit.c("text"))
                    })
                    .when(i != self.page, |v| v.hover(move |h| h.bg(hover)))
                    .child(div().truncate().child(page.name.clone()))
                    .on_click(cx.listener(move |this, _, window, cx| this.select(i, window, cx))),
            );
        }
        let page = &self.sheet.pages[self.page];
        let stack = self.width - 172. < 340.;
        let mut body = div()
            .id(("scene-form", self.page))
            .flex_1()
            .h_full()
            .min_w_0()
            .pl_4()
            .pr_1()
            .list_scroll_y(window, cx)
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex_none()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(15.))
                    .child(page.name.clone()),
            )
            .when(!page.note.is_empty(), |v| {
                v.child(
                    div()
                        .flex_none()
                        .text_size(px(12.))
                        .text_color(kit.c("textDim"))
                        .child(page.note.clone()),
                )
            });
        if let Some(strip) = self.finish_strip() {
            body = body.child(strip);
        }
        for (i, (p, input)) in page.fields.iter().zip(&self.controls).enumerate() {
            body = body.child(
                div()
                    .flex_none()
                    .flex()
                    .gap_2()
                    .when(stack, |v| v.flex_col())
                    .when(!stack, |v| v.items_center())
                    .when(!matches!(p.kind, Kind::Toggle), |v| {
                        v.child(
                            div()
                                .flex_none()
                                .when(!stack, |v| v.w(px(146.)))
                                .child(p.label),
                        )
                    })
                    .child(
                        div()
                            .id(("asset-field", i))
                            .flex()
                            .gap_2()
                            .items_center()
                            .child(input.clone())
                            .when(matches!(p.kind, Kind::Color), |v| {
                                let color = model::swatch(&self.sheet.drafts[self.page][i]);
                                let accent = kit.c("accent");
                                v.child(
                                    div()
                                        .flex_none()
                                        .size(px(28.))
                                        .rounded(px(6.))
                                        .border_1()
                                        .border_color(kit.c(if color.is_some() {
                                            "border"
                                        } else {
                                            "danger"
                                        }))
                                        .when_some(color, |d, value| d.bg(rgb(value)))
                                        .id(("color-swatch", i))
                                        .role(Role::Button)
                                        .aria_label(format!("Choose {} color", p.label))
                                        .tab_index(0)
                                        .cursor_pointer()
                                        .hover(move |s| s.border_color(accent))
                                        .focus_visible(move |s| s.border_color(accent))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.authoring.swatches =
                                                (this.authoring.swatches != Some(i)).then_some(i);
                                            cx.notify();
                                        })),
                                )
                            })
                            .when(matches!(p.kind, Kind::Path), |v| {
                                v.child(frame::button(kit, "Browse", false).on_click(
                                    cx.listener(move |this, _, _, cx| this.browse(i, cx)),
                                ))
                            }),
                    ),
            );
            if p.path.starts_with("/_finishes/") && p.path.ends_with("/slot") {
                body = body.child(self.slot_choices(i, cx));
            }
            if self.authoring.swatches == Some(i) {
                body = body.child(self.swatches(i, stack, cx));
            }
            if p.path == "/material/emissive_energy" {
                body = body.child(self.glow_row(i, stack));
            }
        }
        if page.name == normals::TITLE {
            body = body.child(self.normal_panel(cx));
        }
        if page.name == "Shader" {
            body = body.child(self.shader_tools(cx));
        }
        if page.name == graph::TITLE {
            body = body.child(self.graph_panel(window, cx));
        }
        if !page.actions.is_empty() {
            let mut buttons = div().flex_none().flex().flex_wrap().gap_2();
            for &op in &page.actions {
                if op == Operation::ApplyMaterial {
                    continue;
                }
                buttons =
                    buttons.child(frame::button(kit, op.label(), false).on_click(
                        cx.listener(move |_, _, _, cx| cx.emit(Action::Submit(Some(op)))),
                    ));
            }
            body = body.child(buttons);
            if page.actions.contains(&Operation::ApplyMaterial) {
                body = body.child(self.material_overrides(cx));
            }
        }
        let label = if self.graph.dirty {
            "Apply graph"
        } else if self.sheet.original.is_none() {
            "Add component"
        } else {
            "Apply"
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap_3()
            .text_size(px(13.))
            .when(self.busy(), |v| {
                v.child(div().flex_1().child(if self.authoring.baking {
                    "Baking normal map…"
                } else {
                    "Applying changes…"
                }))
            })
            .when(!self.busy(), |v| {
                v.child(div().flex_1().min_h_0().flex().child(tabs).child(body))
                    .when(!self.error.is_empty(), |v| {
                        v.child(
                            div()
                                .id("scene-tool-error")
                                .max_h(px(64.))
                                .list_scroll_y(window, cx)
                                .text_color(kit.c("danger"))
                                .child(self.error.clone()),
                        )
                    })
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .justify_end()
                            .gap_2()
                            .child(
                                frame::button(kit, "Cancel", false)
                                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Action::Close))),
                            )
                            .when(page.actions.is_empty(), |v| {
                                v.child(frame::button(kit, label, true).on_click(
                                    cx.listener(|_, _, _, cx| cx.emit(Action::Submit(None))),
                                ))
                            }),
                    )
            })
    }
}
