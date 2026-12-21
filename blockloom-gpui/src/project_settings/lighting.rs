use super::*;
use crate::assets::references;

#[derive(Default)]
pub(super) struct Picker {
    pub query: String,
    results: Option<Result<Vec<String>, String>>,
    load: Option<Task<()>>,
}

fn name(path: &str) -> String {
    std::path::Path::new(path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Scene lighting")
        .to_owned()
}

impl Settings {
    fn browse_lighting(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.lighting.take().is_none() {
            let folder = self.folder.clone();
            let listing = cx.background_executor().spawn(async move {
                references::files(&folder, "blocklighting")
                    .map(|files| files.into_iter().map(|f| f.path).collect())
            });
            self.inputs[index].update(cx, |field, cx| field.set_text("", cx));
            self.inputs[index].focus_handle(cx).focus(window, cx);
            let load = cx.spawn(async move |view, cx| {
                let result = listing.await;
                let _ = view.update(cx, |this, cx| {
                    if let Some(picker) = &mut this.lighting {
                        picker.results = Some(result);
                        picker.load = None;
                        cx.notify();
                    }
                });
            });
            self.lighting = Some(Picker {
                load: Some(load),
                ..Default::default()
            });
        }
        cx.notify();
    }

    pub(super) fn lighting_picker(
        &self,
        index: usize,
        setting: &Setting,
        input: &Input,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let kit = &self.kit;
        let hover = kit.c("hover");
        let selected = &setting.draft;
        let mut row = div()
            .flex_none()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(kit.c("textDim"))
                    .child("Lighting asset"),
            )
            .child(
                div()
                    .id("choose-lighting")
                    .role(Role::Button)
                    .tab_index(0)
                    .aria_label(format!("Choose lighting asset, {}", name(selected)))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .h(px(34.))
                    .rounded(px(5.))
                    .border_1()
                    .border_color(kit.c("border"))
                    .bg(kit.c("panelRaised"))
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .child(frame::icon(kit, "sun", 16., "textDim"))
                    .child(div().flex_1().min_w_0().truncate().child(name(selected)))
                    .child(frame::icon(
                        kit,
                        if self.lighting.is_some() {
                            "chevron-up"
                        } else {
                            "chevron-down"
                        },
                        14.,
                        "textDim",
                    ))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.browse_lighting(index, window, cx)
                    })),
            );
        if !selected.is_empty() {
            row = row.child(
                div()
                    .text_size(px(11.))
                    .truncate()
                    .text_color(kit.c("textDim"))
                    .child(selected.clone()),
            );
        }
        let Some(picker) = &self.lighting else {
            return row;
        };
        let mut list = div()
            .id("lighting-choices")
            .max_h(px(164.))
            .list_scroll_y(window, cx);
        let choice = |path: &str| {
            let value = path.to_owned();
            let active = path == selected;
            div()
                .id(SharedString::from(format!("lighting-{path}")))
                .role(Role::Button)
                .aria_label(if path.is_empty() {
                    name(path)
                } else {
                    path.to_owned()
                })
                .tab_index(0)
                .flex()
                .items_center()
                .gap_2()
                .px_2()
                .py_1()
                .rounded(px(4.))
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
                .when(active, |s| s.bg(kit.c("hover")))
                .child(frame::icon(
                    kit,
                    if active { "check" } else { "sun" },
                    14.,
                    "textDim",
                ))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .child(div().truncate().child(name(path)))
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(kit.c("textDim"))
                                .truncate()
                                .child(if path.is_empty() {
                                    "Keep current values in the scene".into()
                                } else {
                                    path.to_owned()
                                }),
                        ),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.pages[this.page].fields[index].draft = value.clone();
                    this.lighting = None;
                    this.error.clear();
                    cx.notify();
                }))
        };
        list = list.child(choice(""));
        let hint = match &picker.results {
            None => "Loading lighting assets…",
            Some(Err(e)) => e.as_str(),
            Some(Ok(files)) => {
                let mut count = 0;
                for path in files
                    .iter()
                    .filter(|p| p.to_lowercase().contains(&picker.query))
                {
                    list = list.child(choice(path));
                    count += 1;
                }
                if files.is_empty() {
                    "Create a lighting file in the Assets tray."
                } else if count == 0 {
                    "No matching lighting assets"
                } else {
                    ""
                }
            }
        };
        row.child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .p_1()
                .rounded(px(6.))
                .border_1()
                .border_color(kit.c("borderSoft"))
                .child(input.clone())
                .child(list)
                .when(!hint.is_empty(), |s| {
                    s.child(
                        div()
                            .text_size(px(12.))
                            .text_color(kit.c("textDim"))
                            .child(hint.to_string()),
                    )
                }),
        )
    }
}
