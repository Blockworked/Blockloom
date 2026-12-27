use super::*;
use crate::assets::references;

#[derive(Default)]
pub(super) struct Picker {
    pub index: usize,
    pub query: String,
    results: Option<Result<Vec<String>, String>>,
    load: Option<Task<()>>,
}

fn name(path: &str, empty: &str) -> String {
    std::path::Path::new(path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(empty)
        .to_owned()
}

impl Settings {
    fn browse_asset(
        &mut self,
        index: usize,
        kind: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.picker.take().is_none_or(|p| p.index != index) {
            let folder = self.folder.clone();
            let audio = matches!(self.settings_fields(self.page)[index].kind, Kind::Audio(_));
            let listing = cx.background_executor().spawn(async move {
                references::files(&folder, kind).map(|files| {
                    files
                        .into_iter()
                        .map(|f| f.path)
                        .filter(|path| !audio || blockloom_core::assets::is_audio_asset(path))
                        .collect()
                })
            });
            self.inputs[index].update(cx, |field, cx| field.set_text("", cx));
            let load = cx.spawn(async move |view, cx| {
                let result = listing.await;
                let _ = view.update(cx, |this, cx| {
                    if let Some(picker) = &mut this.picker
                        && picker.index == index
                    {
                        picker.results = Some(result);
                        picker.load = None;
                        cx.notify();
                    }
                });
            });
            self.picker = Some(Picker {
                index,
                load: Some(load),
                ..Default::default()
            });
        }
        self.inputs[index].focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    pub(super) fn asset_picker(
        &self,
        index: usize,
        setting: &Setting,
        input: &Input,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let kit = &self.kit;
        let hover = kit.c("hover");
        let focus = kit.c("textDim");
        let selected = &setting.draft;
        let (kind, icon, empty, clear, missing) = match setting.kind {
            Kind::Audio(kind) => (
                kind,
                "volume-2",
                if setting.key == "reverb_impulse" {
                    "Simulated room"
                } else {
                    "Choose a sound"
                },
                "Use the room size, decay and damping settings",
                if kind == "wav" {
                    "Import a WAV file in the Assets tray."
                } else {
                    "Import a sound in the Assets tray."
                },
            ),
            _ => (
                "blocklighting",
                "sun",
                "Scene lighting",
                "Keep current values in the scene",
                "Create a lighting file in the Assets tray.",
            ),
        };
        let picker = self.picker.as_ref().filter(|p| p.index == index);
        let mut row = div()
            .flex_none()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(kit.c("textDim"))
                    .child(setting.label.clone()),
            )
            .child(
                div()
                    .id(("choose-asset", index))
                    .role(Role::Button)
                    .tab_index(0)
                    .when(picker.is_none(), |button| {
                        button.track_focus(&input.focus_handle(cx))
                    })
                    .aria_label(format!("{}, {}", setting.label, name(selected, empty)))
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
                    .focus_visible(move |s| s.border_color(focus))
                    .child(frame::icon(kit, icon, 16., "textDim"))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(name(selected, empty)),
                    )
                    .child(frame::icon(
                        kit,
                        if picker.is_some() {
                            "chevron-up"
                        } else {
                            "chevron-down"
                        },
                        14.,
                        "textDim",
                    ))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.browse_asset(index, kind, window, cx)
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
        let Some(picker) = picker else {
            return row;
        };
        let mut list = div()
            .id(("asset-choices", index))
            .max_h(px(164.))
            .list_scroll_y(window, cx);
        let choice = |path: &str| {
            let value = path.to_owned();
            let active = path == selected;
            div()
                .id(SharedString::from(format!("asset-{index}-{path}")))
                .role(Role::Button)
                .aria_label(if path.is_empty() {
                    name(path, empty)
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
                .focus_visible(move |s| s.bg(hover))
                .when(active, |s| s.bg(kit.c("hover")))
                .child(frame::icon(
                    kit,
                    if active { "check" } else { icon },
                    14.,
                    "textDim",
                ))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .child(div().truncate().child(name(path, empty)))
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(kit.c("textDim"))
                                .truncate()
                                .child(if path.is_empty() {
                                    clear.into()
                                } else {
                                    path.to_owned()
                                }),
                        ),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    if !this.picker.as_ref().is_some_and(|p| p.index == index) {
                        return;
                    }
                    this.setting_mut(index).draft = value.clone();
                    if this.pages[this.page].group == "soundscape" {
                        this.soundscape.refresh_row(cx);
                    }
                    this.picker = None;
                    this.inputs[index].focus_handle(cx).focus(window, cx);
                    this.error.clear();
                    cx.notify();
                }))
        };
        if matches!(setting.kind, Kind::Lighting) || setting.key == "reverb_impulse" {
            list = list.child(choice(""));
        }
        let hint = match &picker.results {
            None => "Loading project files",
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
                    missing
                } else if count == 0 {
                    "No matching files"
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
