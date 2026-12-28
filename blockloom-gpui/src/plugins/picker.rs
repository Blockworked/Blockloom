//! Keep the chooser inside its pane so the native game surface cannot cover it.
mod layout;
use super::{Control, ControlEvent, Field, Kit, StitchControl, frame, rows, text};
use crate::assets::{
    Drag,
    references::{accepts, files},
};
use blockstitch_gpui::property_form::{PropertyEdit, StitchPropertyForm};
use blockstitch_gpui::{access::AccessNode, dropdown, list_scroll::ListScroll};
use blockstitch_view::{
    controls::Slider,
    definition::COLOR_PRESETS,
    property_form::{PropertyForm, label_of},
};
use gpui::{prelude::*, *};
use serde_json::Value;
use std::{
    cell::Cell,
    path::{Path, PathBuf},
    rc::Rc,
};

fn label(field: &Value, index: usize) -> &str {
    let key = text(&field["options"][index]);
    field["labels"][index]
        .as_str()
        .or_else(|| field["ui"]["option_labels"].get(key)?.as_str())
        .filter(|name| !name.is_empty())
        .unwrap_or(match (key, text(&field["type"])) {
            ("", "actor") => "Nothing",
            ("", _) => "None",
            _ => key,
        })
}

fn display(field: &Value, value: &str) -> String {
    if let Some(i) = rows(&field["options"])
        .iter()
        .position(|entry| *entry == value)
    {
        return label(field, i).to_owned();
    }
    if !value.is_empty() {
        return value.to_owned();
    }
    match text(&field["type"]) {
        "actor" => "Nothing",
        "asset" => "Choose an asset",
        "color" => "Choose a color",
        _ => "Choose a value",
    }
    .into()
}

fn hex(value: &str) -> Option<&str> {
    let digits = value.strip_prefix('#')?;
    (matches!(digits.len(), 6 | 8) && digits.bytes().all(|b| b.is_ascii_hexdigit()))
        .then_some(value)
}

fn recolor(value: &str, preset: &str) -> String {
    let alpha = hex(value).and_then(|s| s.get(7..)).unwrap_or("");
    format!("{preset}{alpha}")
}

fn project_files(root: &Path, kind: &str) -> Result<Vec<String>, String> {
    files(root, kind).map(|files| files.into_iter().map(|file| file.path).collect())
}

fn asset_target(
    mut row: Stateful<Div>,
    picker: &Entity<Picker>,
    kind: &str,
    edit: PropertyEdit,
    kit: &Kit,
    cx: &App,
) -> Stateful<Div> {
    let root = &picker.read(cx).root;
    let accent = kit.c("accent");
    let danger = kit.c("danger");
    let selection = kit.c("selection");
    if Drag::current(cx).is_some_and(|drag| drag.read(cx).matches(root, kind, cx)) {
        row = row.border_color(accent);
    }
    let target = picker.clone();
    let accept = kind.to_owned();
    let picker = picker.clone();
    let kind = kind.to_owned();
    row.drag_over::<Drag>(move |style, drag, _, cx| {
        if drag.matches(&target.read(cx).root, &accept, cx) {
            style.border_2().border_color(accent).bg(selection)
        } else {
            style.border_2().border_color(danger)
        }
    })
    .on_drop(move |drag: &Drag, _, cx| {
        if let Some(path) = drag.reference(&picker.read(cx).root, &kind, cx) {
            edit.submit(path.into(), cx);
        }
    })
}

pub(crate) fn form(
    picker: &Entity<Picker>,
    kit: Rc<Kit>,
    form: PropertyForm,
    width: f64,
) -> StitchPropertyForm {
    let mut view = StitchPropertyForm::new(kit.clone(), form, width);
    for kind in ["actor", "asset", "choice", "color"] {
        let picker = picker.clone();
        let kit = kit.clone();
        view = view.with_editor(kind, 30., move |target, edit, _, cx| {
            let value = text(&target.value);
            let name = display(&target.field, value);
            let accent = kit.c("accent");
            let region = Rc::new(Cell::new(Bounds::default()));
            let measured = region.clone();
            let mut row = div()
                .id(SharedString::from(target.key()))
                .relative()
                .child(
                    canvas(|_, _, _| (), move |bounds, _, _, _| measured.set(bounds))
                        .absolute()
                        .inset_0()
                        .size_full(),
                )
                .size_full()
                .flex()
                .items_center()
                .gap_2()
                .px_2()
                .rounded(px(5.))
                .border_1()
                .border_color(kit.c("border"))
                .bg(kit.c("field"))
                .cursor_pointer()
                .tab_index(0)
                .role(Role::Button)
                .aria_label(format!("{}  {name}", label_of(&target.field)))
                .hover(move |s| s.border_color(accent))
                .focus_visible(move |s| s.border_color(accent));
            if kind == "asset" {
                row = asset_target(
                    row,
                    &picker,
                    text(&target.field["kind"]),
                    edit.clone(),
                    &kit,
                    cx,
                );
            }
            if kind == "color"
                && let Some(rgb) = hex(value)
            {
                row = row.child(swatch(&kit, rgb));
            }
            let picker = picker.clone();
            let field = target.field.clone();
            let value = value.to_owned();
            row.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.))
                    .child(name),
            )
            .child(frame::icon(&kit, "chevron-down", 14., "textDim"))
            .on_click(move |_, window, cx| {
                picker.update(cx, |picker, cx| {
                    picker.open(&field, &value, edit.clone(), region.get(), window, cx)
                });
            })
        });
    }
    view
}

fn swatch(kit: &Kit, value: &str) -> Div {
    // Plugin colors end in alpha, unlike the alpha-first colors in Blockstitch.
    div()
        .flex_none()
        .size(px(20.))
        .rounded(px(4.))
        .border_1()
        .border_color(kit.c("border"))
        .bg(blockstitch_gpui::color(&value[..7], 1.))
}

struct Entry {
    label: String,
    value: String,
    search: String,
}

impl Entry {
    fn new(value: String, name: &str) -> Self {
        let label = if name.is_empty() {
            value.clone()
        } else {
            name.to_owned()
        };
        let search = if label == value {
            value.to_lowercase()
        } else {
            format!("{label} {value}").to_lowercase()
        };
        Self {
            label,
            value,
            search,
        }
    }
}

const CHANNELS: [&str; 4] = ["Red", "Green", "Blue", "Alpha"];

fn components(value: &str) -> [u8; 4] {
    let rgb = hex(value).unwrap_or("#FFFFFF");
    std::array::from_fn(|i| {
        rgb.get(1 + i * 2..3 + i * 2)
            .and_then(|digits| u8::from_str_radix(digits, 16).ok())
            .unwrap_or(255)
    })
}

fn set_channel(value: &str, index: usize, number: u8) -> String {
    let mut channels = components(value);
    channels[index] = number;
    let [r, g, b, a] = channels;
    if a != 255 || value.len() == 9 {
        format!("#{r:02X}{g:02X}{b:02X}{a:02X}")
    } else {
        format!("#{r:02X}{g:02X}{b:02X}")
    }
}

struct Active {
    trigger: Bounds<Pixels>,
    search: bool,
    label_width: f32,
    edit: PropertyEdit,
    previous: Option<FocusHandle>,
    field: Value,
    value: String,
    input: Entity<StitchControl>,
    sliders: Vec<Entity<StitchControl>>,
    entries: Vec<Entry>,
    matches: Vec<usize>,
    selected: usize,
    scroll: UniformListScrollHandle,
    loading: Option<Task<()>>,
    error: Option<String>,
}

impl Active {
    fn filter(&mut self, query: &str) {
        let wanted = query.trim().to_lowercase();
        self.matches = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, row)| {
                wanted
                    .split_whitespace()
                    .all(|word| row.search.contains(word))
            })
            .map(|(i, _)| i)
            .collect();
        self.selected = self
            .matches
            .iter()
            .position(|&i| {
                let row = &self.entries[i];
                if wanted.is_empty() {
                    row.value == self.value
                } else {
                    row.label.eq_ignore_ascii_case(&wanted)
                        || row.value.eq_ignore_ascii_case(&wanted)
                }
            })
            .unwrap_or(0);
        self.scroll
            .scroll_to_item(self.selected, ScrollStrategy::Center);
    }

    fn pick(&self, i: usize) -> Option<String> {
        Some(self.entries[*self.matches.get(i)?].value.clone())
    }

    fn accept(&self, query: &str) -> Option<String> {
        match text(&self.field["type"]) {
            "color" => hex(query.trim()).map(str::to_owned),
            "asset"
                if self.matches.is_empty() && accepts(text(&self.field["kind"]), query.trim()) =>
            {
                Some(query.trim().to_owned())
            }
            _ => self.pick(self.selected),
        }
    }
}

pub(crate) struct Picker {
    pane: Rc<Cell<Bounds<Pixels>>>,
    kit: Rc<Kit>,
    root: PathBuf,
    active: Option<Active>,
}

impl Picker {
    pub(crate) fn new(kit: Rc<Kit>, state: &Value) -> Self {
        Self {
            kit,
            pane: Default::default(),
            root: text(&state["project_path"]).into(),
            active: None,
        }
    }

    fn open(
        &mut self,
        field: &Value,
        value: &str,
        edit: PropertyEdit,
        trigger: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active.as_ref().is_some_and(|a| a.trigger == trigger) {
            self.close(None, window, cx);
            return;
        }
        let kind = text(&field["type"]);
        let search = matches!(kind, "color" | "asset") || rows(&field["options"]).len() >= 10;
        let placeholder = match kind {
            "color" => "#RRGGBB or #RRGGBBAA".to_owned(),
            "actor" => "Search actors".to_owned(),
            "asset" => match text(&field["kind"]) {
                "" | "any" => "Search project files".to_owned(),
                kind => format!("Search {kind} files"),
            },
            _ => "Search values".to_owned(),
        };
        let input = cx.new(|cx| {
            let mut input = StitchControl::new(
                Control::Field(Field {
                    text: if kind == "color" {
                        value.to_owned()
                    } else {
                        String::new()
                    },
                    enabled: true,
                    placeholder_text: placeholder.clone(),
                    font_size: Some(13.),
                    left_padding: (kind != "color").then_some(31.),
                    ..Default::default()
                }),
                self.kit.clone(),
                window,
                cx,
            );
            input.set_accessible_name(Some(placeholder), cx);
            input
        });
        cx.subscribe_in(
            &input,
            window,
            |this, input, event: &ControlEvent, window, cx| {
                let Some(active) = this.active.as_mut().filter(|a| &a.input == input) else {
                    return;
                };
                match event {
                    ControlEvent::Edited(query) => {
                        if hex(query).is_some() && !active.sliders.is_empty() {
                            for (slider, component) in active.sliders.iter().zip(components(query))
                            {
                                slider.update(cx, |control, cx| {
                                    if let Control::Slider(s) = &mut control.control {
                                        s.set_value(component.into());
                                        cx.notify();
                                    }
                                });
                            }
                        }
                        active.filter(query);
                        cx.notify();
                    }
                    ControlEvent::Accepted => {
                        if let Some(value) =
                            active.accept(&input.read(cx).text().unwrap_or_default())
                        {
                            this.close(Some(value), window, cx);
                        }
                    }
                    _ => {}
                }
            },
        )
        .detach();
        let entries: Vec<_> = rows(&field["options"])
            .iter()
            .enumerate()
            .map(|(i, v)| Entry::new(text(v).to_owned(), label(field, i)))
            .collect();
        let label_width = entries
            .iter()
            .map(|entry| self.kit.painter().measure.advance(&entry.label, 13., 400) as f32)
            .fold(0., f32::max);
        let mut active = Active {
            trigger,
            search,
            label_width,
            edit,
            previous: window.focused(cx),
            field: field.clone(),
            value: value.into(),
            input: input.clone(),
            sliders: Vec::new(),
            entries,
            matches: vec![],
            selected: 0,
            scroll: UniformListScrollHandle::new(),
            loading: None,
            error: None,
        };
        if kind == "color" {
            for (i, component) in components(value).into_iter().enumerate() {
                let slider = cx.new(|cx| {
                    let mut control = StitchControl::new(
                        Control::Slider(Slider {
                            value: component.into(),
                            to: 255.,
                            step_size: 1.,
                            ..Default::default()
                        }),
                        self.kit.clone(),
                        window,
                        cx,
                    );
                    control.set_accessible_name(Some(CHANNELS[i].into()), cx);
                    control
                });
                cx.subscribe(&slider, move |this, source, event: &ControlEvent, cx| {
                    if let ControlEvent::Moved(n) = event
                        && let Some(active) = &this.active
                        && active.sliders.get(i) == Some(&source)
                    {
                        active.input.update(cx, |control, cx| {
                            let old = control.text().unwrap_or_default();
                            let value =
                                set_channel(hex(&old).unwrap_or(&active.value), i, *n as u8);
                            control.set_text(&value, cx);
                        });
                        cx.notify();
                    }
                })
                .detach();
                active.sliders.push(slider);
            }
        }
        active.filter("");
        if kind == "asset" {
            let root = self.root.clone();
            let accept = text(&field["kind"]).to_owned();
            let request = input.entity_id();
            let job = cx.background_executor().spawn(async move {
                project_files(&root, &accept).map(|files| {
                    files
                        .into_iter()
                        .map(|s| Entry::new(s, ""))
                        .collect::<Vec<_>>()
                })
            });
            active.loading = Some(cx.spawn(async move |picker, cx| {
                let result = job.await;
                let _ = picker.update(cx, |picker, cx| {
                    let Some(active) = picker
                        .active
                        .as_mut()
                        .filter(|a| a.input.entity_id() == request)
                    else {
                        return;
                    };
                    active.loading = None;
                    match result {
                        Ok(files) => {
                            active.entries = files;
                            active.filter(&active.input.read(cx).text().unwrap_or_default());
                        }
                        Err(error) => active.error = Some(error),
                    }
                    cx.notify();
                });
            }));
        }
        self.active = Some(active);
        input.update(cx, |input, cx| {
            input.focus_handle(cx).focus(window, cx);
            if kind == "color" {
                input.edit(blockstitch_gpui::controls::EditAction::SelectAll, cx);
            }
        });
        cx.notify();
    }

    fn close(&mut self, value: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(active) = self.active.take() else {
            return;
        };
        if let Some(value) = value.filter(|value| *value != active.value) {
            active.edit.submit(value.into(), cx);
        }
        if let Some(focus) = active.previous {
            focus.focus(window, cx);
        }
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(active) = &mut self.active else {
            return;
        };
        match event.keystroke.key.as_str() {
            "escape" | "tab" => self.close(None, window, cx),
            "enter" | "space" if !active.search => {
                let chosen = active.pick(active.selected);
                self.close(chosen, window, cx);
            }
            key @ ("home" | "end") if !active.search && !active.matches.is_empty() => {
                active.selected = if key == "home" {
                    0
                } else {
                    active.matches.len() - 1
                };
                active
                    .scroll
                    .scroll_to_item(active.selected, ScrollStrategy::Nearest);
                cx.notify();
            }
            key @ ("up" | "down") if !active.matches.is_empty() => {
                active.selected = if key == "up" {
                    active.selected.saturating_sub(1)
                } else {
                    (active.selected + 1).min(active.matches.len() - 1)
                };
                active
                    .scroll
                    .scroll_to_item(active.selected, ScrollStrategy::Nearest);
                cx.notify();
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn row(&self, i: usize, cx: &Context<Self>) -> Stateful<Div> {
        let active = self.active.as_ref().unwrap();
        let row = &active.entries[active.matches[i]];
        let mut node = AccessNode::new(Role::ListBoxOption, row.label.clone());
        node.selected = Some(row.value == active.value);
        node.position = Some((i + 1, active.matches.len()));
        // A raw ID is only useful for distinguishing duplicate labels.
        let duplicate = row.label != row.value
            && active
                .entries
                .iter()
                .any(|other| row.label == other.label && row.value != other.value);
        let detail = duplicate.then(|| {
            div()
                .max_w(relative(0.45))
                .truncate()
                .text_size(px(11.))
                .text_color(self.kit.c("textDim"))
                .child(row.value.clone())
                .into_any_element()
        });
        let value = row.value.clone();
        let this = cx.entity().downgrade();
        let selected = value.clone();
        dropdown::row(
            &self.kit,
            node,
            i,
            row.label.clone(),
            active.selected == i,
            detail,
        )
        .on_a11y_action(AccessibleAction::Click, move |_, window, cx| {
            let _ = this.update(cx, |view, cx| {
                view.close(Some(selected.clone()), window, cx)
            });
        })
        .on_click(
            cx.listener(move |this, _, window, cx| this.close(Some(value.clone()), window, cx)),
        )
    }
}

impl Render for Picker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let area = self.pane.clone();
        let base = div().absolute().top_0().left_0().size_full().child(
            canvas(|_, _, _| (), move |b, _, _, _| area.set(b))
                .absolute()
                .size_full(),
        );
        let Some(active) = &self.active else {
            return base;
        };
        let kit = &self.kit;
        let kind = text(&active.field["type"]);
        let color = kind == "color";
        let query = active.input.read(cx).text().unwrap_or_default();
        let layout = layout::place(
            self.pane.get(),
            active.trigger,
            active.matches.len(),
            active.search,
            color,
            active.label_width,
        );
        let mut panel = dropdown::panel(kit, layout.width, layout.height)
            .id("plugin-picker")
            .absolute()
            .left(px(layout.left))
            .top(px(layout.top))
            .overflow_hidden()
            .gap(px(5.))
            .role(if color { Role::Group } else { Role::ListBox })
            .aria_label(label_of(&active.field))
            .capture_key_down(cx.listener(Self::key))
            .on_mouse_down_out(cx.listener(|this, event: &MouseDownEvent, _, cx| {
                // Let the same trigger toggle its own menu on click.
                if this
                    .active
                    .as_ref()
                    .is_some_and(|a| !a.trigger.contains(&event.position))
                {
                    this.active = None;
                    cx.notify();
                }
            }));
        if active.search {
            let reserve = match kind {
                "color" => 120.,
                "asset" => 70.,
                _ => 35.,
            };
            let size = Some((
                f64::from((layout.width - dropdown::FRAME - reserve).max(50.)),
                34.,
            ));
            if active.input.read(cx).size != size {
                active.input.update(cx, |input, cx| {
                    input.size = size;
                    cx.notify();
                });
            }
            let mut head = div()
                .h(px(34.))
                .flex_none()
                .flex()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_w_0()
                        .child(active.input.clone())
                        .when(!color, |field| {
                            field.child(
                                div()
                                    .absolute()
                                    .left(px(9.))
                                    .top(px(10.))
                                    .child(frame::icon(kit, "search", 14., "textDim")),
                            )
                        }),
                );
            if color {
                if let Some(c) = hex(query.trim()) {
                    let value = c.to_owned();
                    head = head.child(swatch(kit, c)).child(
                        frame::button(kit, "Apply", true)
                            .h(px(28.))
                            .px_2()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.close(Some(value.clone()), window, cx)
                            })),
                    );
                }
            } else if kind == "asset" {
                head = head.child(
                    crate::workspace::tool(kit, "Clear asset", "trash-2", false, false).on_click(
                        cx.listener(|this, _, window, cx| {
                            this.close(Some(String::new()), window, cx)
                        }),
                    ),
                );
            }
            head = head.child(
                crate::workspace::tool(kit, "Cancel", "x", false, false)
                    .on_click(cx.listener(|this, _, window, cx| this.close(None, window, cx))),
            );
            panel = panel.child(head);
        } else {
            panel = panel.track_focus(&active.input.focus_handle(cx));
        }
        if kind == "color" {
            let mut palette = div()
                .id("plugin-swatches")
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .list_scroll_y(window, cx)
                .gap(px(4.));
            let old = hex(query.trim()).unwrap_or(&active.value);
            let mut presets = div().flex().flex_none().flex_wrap().gap(px(4.));
            for (i, c) in COLOR_PRESETS
                .into_iter()
                .chain(["#FFFFFF", "#000000"])
                .enumerate()
            {
                let value = recolor(old, c);
                let accent = kit.c("accent");
                let selected = hex(&active.value).is_some_and(|v| v[..7].eq_ignore_ascii_case(c));
                presets = presets.child(
                    swatch(kit, c)
                        .id(("preset", i))
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(selected, |el| {
                            let [r, g, b, _] = components(c).map(u32::from);
                            let ink = if 299 * r + 587 * g + 114 * b > 135_000 {
                                "#151515"
                            } else {
                                "#FFFFFF"
                            };
                            el.child(frame::icon(kit, "check", 14., ink))
                        })
                        .role(Role::Button)
                        .aria_label(c)
                        .tab_index(0)
                        .cursor_pointer()
                        .hover(move |s| s.border_color(accent))
                        .focus_visible(move |s| s.border_color(accent))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.close(Some(value.clone()), window, cx)
                        })),
                );
            }
            let mut sliders = div().flex().flex_col().flex_none().gap(px(8.));
            let values = components(old);
            let size = Some((
                f64::from((layout.width - dropdown::FRAME - 74.).max(48.)),
                26.,
            ));
            for (i, slider) in active.sliders.iter().enumerate() {
                if slider.read(cx).size != size {
                    slider.update(cx, |slider, cx| {
                        slider.size = size;
                        cx.notify();
                    });
                }
                sliders = sliders.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .child(div().w(px(40.)).child(CHANNELS[i]))
                        .child(slider.clone())
                        .child(
                            div()
                                .w(px(26.))
                                .text_right()
                                .text_color(kit.c("textDim"))
                                .child(values[i].to_string()),
                        ),
                );
            }
            palette = palette.child(presets).child(sliders);
            panel = panel.child(palette);
            if hex(query.trim()).is_none() {
                panel = panel.child(
                    div()
                        .text_color(kit.c("warning"))
                        .child("Enter #RRGGBB or #RRGGBBAA."),
                );
            }
        } else if active.matches.is_empty() {
            let message = if active.loading.is_some() {
                "Loading project files…".to_owned()
            } else if let Some(error) = &active.error {
                error.clone()
            } else if kind == "asset" && active.accept(&query).is_some() {
                "Press Enter to use this project path.".to_owned()
            } else if !active.search || query.trim().is_empty() {
                if kind == "asset" {
                    "No matching files in this project.".to_owned()
                } else {
                    "No choices available.".to_owned()
                }
            } else {
                "No matches. Try another search.".to_owned()
            };
            panel = panel.child(div().text_color(kit.c("textDim")).child(message));
        } else {
            let rows = uniform_list(
                "plugin-values",
                active.matches.len(),
                cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                    range.map(|i| this.row(i, cx)).collect()
                }),
            );
            panel = panel.child(div().flex_1().min_h_0().child(dropdown::list(
                rows,
                &active.scroll,
                active.matches.len(),
                layout.list,
                kit,
                window,
                cx,
            )));
        }
        base.child(panel)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Path, PropertyForm, accepts, components, display, hex, project_files, recolor, set_channel,
    };
    use crate::plugins::plugin_choices;
    use blockstitch_view::property_form::{Input, Step, Target, What, zero_of};
    use serde_json::json;

    #[test]
    fn shape_choices_use_plain_labels_in_the_picker_and_button() {
        let field = json!({"type":"choice","options":["Rect","Tilemap","Image"],
            "ui":{"option_labels":{"Rect":"Rectangle","Tilemap":"Tile map"}}});
        assert_eq!(display(&field, "Rect"), "Rectangle");
        assert_eq!(super::label(&field, 1), "Tile map");
        assert_eq!(display(&field, "Image"), "Image");
        let optional = json!({"type":"choice","options":["","Walk"]});
        assert_eq!(display(&optional, ""), "None");
        assert_eq!(super::label(&optional, 0), "None");
    }

    #[test]
    fn nested_actor_and_sourced_choices_show_labels_and_write_ids() {
        let state = json!({
            "project":{"actors":[
                {"id":"hero","name":"Player"},
                {"id":"partner","name":"Player"},
                {"id":"lost"},
                {"name":"Missing ID"}
            ]},
            "plugins":{"choices":{
                "a":{"mode":[{"label":"Build","value":"add"}, "erase", {"invalid":1}]},
                "b":{"mode":["other"]}
            }}
        });
        let mut field = json!({"name":"rows","type":"list","item":{"type":"struct","fields":[
            {"name":"target","type":"actor"},
            {"name":"action","type":"choice","source":"mode","options":["offline"]}
        ]}});
        plugin_choices(&mut field, &state, "a");
        let actor = &field["item"]["fields"][0];
        assert_eq!(actor["options"], json!(["", "hero", "partner", "lost"]));
        assert_eq!(display(actor, "partner"), "Player");
        assert_eq!(display(actor, "lost"), "lost");
        assert_eq!(display(actor, "removed"), "removed");
        assert_eq!(display(actor, ""), "Nothing");
        let action = &field["item"]["fields"][1];
        assert_eq!(action["options"], json!(["add", "erase"]));
        assert_eq!(display(action, "add"), "Build");
        assert_eq!(zero_of(&field["item"]), json!({"target":"","action":"add"}));
        let mut form = PropertyForm::new(
            vec![field.clone()],
            json!({
                "rows":[{"target":"hero","action":"erase","other":true}],
                "future":42
            }),
        );
        let target = Target {
            steps: vec![
                Step::Field(field.clone()),
                Step::Item(0),
                Step::Field(actor.clone()),
            ],
            field: actor.clone(),
            value: json!("hero"),
            what: What::Host,
        };
        assert_eq!(
            form.input(&target, Input::Edited(actor["options"][2].clone()))
                .unwrap(),
            json!({
                "rows":[{"target":"partner","action":"erase","other":true}],
                "future":42
            })
        );
    }

    #[test]
    fn project_files_use_tray_kinds_and_plugin_extensions_without_following_links() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        std::fs::create_dir(root.join("assets")).unwrap();
        for name in [
            "project.blockloom",
            "assets/Sound.OGG",
            "assets/hill.blockworld",
            "assets/game.PNG",
            ".secret.png",
        ] {
            std::fs::write(root.join(name), "test").unwrap();
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(root, root.join("assets/back")).unwrap();
            std::os::unix::fs::symlink(root.join("assets/game.PNG"), root.join("link.png"))
                .unwrap();
        }
        assert_eq!(project_files(root, "image").unwrap(), ["assets/game.PNG"]);
        for kind in ["audio", "sound"] {
            assert_eq!(project_files(root, kind).unwrap(), ["assets/Sound.OGG"]);
        }
        assert_eq!(
            project_files(root, "blockworld").unwrap(),
            ["assets/hill.blockworld"]
        );
        assert_eq!(project_files(root, "any").unwrap().len(), 3);
        assert!(project_files(Path::new(""), "any").is_err());
        for path in ["", "dir/../outside", "x//y", "/abs", r"C:\win", "./x", "x/"] {
            assert!(!accepts("any", path));
        }
        assert!(!accepts("sound", "x.png"));
        assert!(accepts("image", "assets/deferred.png"));
    }

    #[test]
    fn swatches_keep_plugin_alpha_and_validate_typed_hex() {
        assert_eq!(recolor("#00FF003a", "#4C97FF"), "#4C97FF3a");
        assert_eq!(recolor("#FFAA11", "#FFFFFF"), "#FFFFFF");
        assert_eq!(recolor("#bogus", "#000000"), "#000000");
        assert_eq!(components("#F092C0"), [240, 146, 192, 255]);
        assert_eq!(components("#F092C014"), [240, 146, 192, 20]);
        assert_eq!(set_channel("#F092C014", 2, 127), "#F0927F14");
        assert_eq!(set_channel("#F092C0", 3, 0), "#F092C000");
        assert_eq!(set_channel("#F092C0", 1, 0), "#F000C0");
        assert_eq!(hex("#ABCdef"), Some("#ABCdef"));
        assert_eq!(hex("#ABCdef00"), Some("#ABCdef00"));
        for color in ["fff", "#123", "#1234567", "123456", "#zzzzzz", "#1234é"] {
            assert_eq!(hex(color), None);
        }
    }
}
