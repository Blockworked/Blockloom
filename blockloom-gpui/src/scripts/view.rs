use super::*;
use blockstitch_gpui::list_scroll::ListScroll;
use blockstitch_view::measure::TextMeasure;
const FONT: f64 = 13.;
fn row() -> Div {
    div().flex().items_center().flex_none().gap_2().w_full()
}

impl Scripts {
    fn line_height(&self) -> f64 {
        self.kit.painter().font_in(true, FONT, 400).height.ceil()
    }

    pub(super) fn resize(&self, text: &str, cx: &mut Context<Self>) {
        let (width, lines, _) = self.kit.measure.text_box(text, FONT, 400, true);
        let size = (
            (width + 32.).max(self.width - 46.),
            lines * self.line_height() + 20.,
        );
        self.source.update(cx, |field, cx| {
            field.size = Some(size);
            cx.notify();
        });
    }

    fn selection(&self, window: &mut Window, cx: &mut Context<Self>) -> usize {
        self.source.update(cx, |field, cx| {
            field.selected_text_range(false, window, cx).map_or(0, |s| {
                if s.reversed {
                    s.range.start
                } else {
                    s.range.end
                }
            })
        })
    }

    pub(super) fn reveal(&self, window: &mut Window, cx: &mut Context<Self>) {
        let end = self.selection(window, cx);
        let text = self.source.read(cx).text().unwrap_or_default();
        let prefix = String::from_utf16_lossy(&text.encode_utf16().take(end).collect::<Vec<_>>());
        let last = prefix.rsplit('\n').next().unwrap_or_default();
        let x = self.kit.measure.text_box(last, FONT, 400, true).0 + 54.;
        let line = self.line_height();
        let y = prefix.matches('\n').count() as f64 * line + 6.;
        let scroll = self.scroll.clone();
        let view = cx.entity_id();
        window.on_next_frame(move |_, cx| {
            let bounds = scroll.bounds();
            let offset = scroll.offset();
            let show = |value: f64, size: Pixels, offset: Pixels, gap: f64| {
                let start = -f64::from(offset);
                let visible = f64::from(size);
                let next = if value < start {
                    value - 8.
                } else if value + gap > start + visible {
                    value + gap - visible
                } else {
                    start
                };
                px(-next.max(0.) as f32)
            };
            let next = point(
                show(x, bounds.size.width, offset.x, 18.),
                show(y, bounds.size.height, offset.y, line + 8.),
            );
            if next != offset {
                scroll.set_offset(next);
                cx.notify(view);
            }
        });
    }

    pub(super) fn jump(
        &self,
        line: usize,
        column: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.source.update(cx, |field, cx| {
            let pos = model::caret(&field.text().unwrap_or_default(), line, column);
            field.focus_handle(cx).focus(window, cx);
            field.set_selected_text_range(pos..pos, window, cx);
        });
        self.reveal(window, cx);
    }

    pub(super) fn clear_suggestions(&mut self) {
        self.complete_token = None;
        self.reveal_completion = false;
        self.suggestions.clear();
        self.prefix = None;
        self.selected = 0;
        self.help.clear();
        self.hover = None;
    }

    fn complete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_suggestions();
        // Suggestions come from the Rust API and this project's Rust symbols.
        if !self.language().is_rust() {
            return;
        }
        let cursor = self.selection(window, cx);
        let prefix = model::prefix(&self.source.read(cx).text().unwrap_or_default(), cursor);
        self.prefix = Some(cursor - prefix.len()..cursor);
        let id = token();
        self.complete_token = Some(id);
        self.send("script_completions", json!({"prefix":prefix}), id, cx);
    }

    fn describe(&mut self, cx: &mut Context<Self>) {
        if let Some(item) = self.suggestions.get(self.selected) {
            let id = token();
            self.hover = Some(id);
            self.help = item.detail.clone();
            self.send("script_hover", json!({"symbol":item.label}), id, cx);
        }
    }

    pub(super) fn suggestion_reply(
        &mut self,
        id: u64,
        result: Result<Value, String>,
        cx: &mut Context<Self>,
    ) {
        if self.hover == Some(id) {
            self.hover = None;
            if let Ok(Value::String(text)) = result {
                self.help = text
            }
        } else {
            self.complete_token = None;
            self.reveal_completion = true;
            match result {
                Ok(v) => {
                    self.suggestions = serde_json::from_value(v).unwrap_or_default();
                    if self.suggestions.is_empty() {
                        self.note = "No matching symbols".into();
                    }
                    self.describe(cx);
                }
                Err(e) => self.error = e,
            }
        }
        cx.notify();
    }

    fn accept(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(range) = self.prefix.take() else {
            return;
        };
        if self.selection(window, cx) == range.end
            && let Some(item) = self.suggestions.get(index)
        {
            self.source.update(cx, |field, cx| {
                field.focus_handle(cx).focus(window, cx);
                field.replace_text_in_range(Some(range), &item.insert, window, cx);
            });
        }
        self.clear_suggestions();
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending.is_some() || self.confirm.is_some() || self.saved.is_none() {
            return;
        }
        let key = &event.keystroke;
        let command = if cfg!(target_os = "macos") {
            key.modifiers.platform
        } else {
            key.modifiers.control
        };
        let in_text = self.source.read(cx).focus_handle(cx).is_focused(window);
        if self.search_key(key, command, window, cx) {
            window.prevent_default();
            cx.stop_propagation();
            cx.notify();
            return;
        }
        match key.key.as_str() {
            "s" if command => self.save(Tool::Save, cx),
            "enter" if command => self.save(Tool::Check, cx),
            "space" if in_text && command => self.complete(window, cx),
            "escape" if !self.suggestions.is_empty() => self.clear_suggestions(),
            "up" | "down" if !self.suggestions.is_empty() => {
                self.selected = if key.key == "up" {
                    self.selected.saturating_sub(1)
                } else {
                    (self.selected + 1).min(self.suggestions.len() - 1)
                };
                self.describe(cx);
            }
            "enter" | "tab" if !self.suggestions.is_empty() => {
                self.accept(self.selected, window, cx)
            }
            "tab" if in_text && !key.modifiers.modified() => {
                self.source.update(cx, |field, cx| {
                    field.replace_text_in_range(None, "    ", window, cx)
                });
            }
            _ => {
                self.clear_suggestions();
                if in_text
                    && matches!(
                        key.key.as_str(),
                        "up" | "down" | "left" | "right" | "home" | "end"
                    )
                {
                    let weak = cx.weak_entity();
                    window.defer(cx, move |window, cx| {
                        let _ = weak.update(cx, |this, cx| this.reveal(window, cx));
                    });
                }
                cx.notify();
                return;
            }
        }
        window.prevent_default();
        cx.stop_propagation();
        cx.notify();
    }

    fn code(&self, cx: &mut Context<Self>) -> Div {
        let count = self
            .source
            .read(cx)
            .text()
            .unwrap_or_default()
            .matches('\n')
            .count()
            + 1;
        let mut gutter = div()
            .flex_none()
            .flex()
            .flex_col()
            .w(px(44.))
            .pt(px(6.))
            .pr_2()
            .font_family(blockstitch_gpui::label::mono_family())
            .text_size(px(12.))
            .line_height(px(self.line_height() as f32))
            .text_right()
            .text_color(self.kit.c("textDim"));
        let mut colors = vec!["textDim"; count];
        for item in &self.diagnostics {
            if let Some(c) = colors.get_mut((item.line as usize).wrapping_sub(1))
                && *c != "danger"
            {
                *c = if item.level == "error" {
                    "danger"
                } else {
                    "warning"
                };
            }
        }
        for (i, color) in colors.into_iter().enumerate() {
            gutter = gutter.child(
                div()
                    .flex_none()
                    .h(px(self.line_height() as f32))
                    .text_color(self.kit.c(color))
                    .child((i + 1).to_string()),
            );
        }
        div()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .w_full()
            .overflow_hidden()
            .rounded(px(6.))
            .border_1()
            .border_color(self.kit.c("border"))
            .bg(self.kit.c("field"))
            .child(
                div()
                    .id("script-scroll")
                    .size_full()
                    .overflow_scroll()
                    .track_scroll(&self.scroll)
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .child(gutter)
                            .child(div().flex_none().child(self.source.clone())),
                    ),
            )
    }

    fn results(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut body = div().w_full().flex_none().text_size(px(12.));
        let kit = &self.kit;
        if !self.suggestions.is_empty() {
            let first = self
                .selected
                .saturating_sub(1)
                .min(self.suggestions.len().saturating_sub(3));
            for (i, item) in self.suggestions.iter().enumerate().skip(first).take(3) {
                body = body.child(
                    div()
                        .id(("script-completion", i))
                        .px_2()
                        .py_1()
                        .when(i == self.selected, |b| b.bg(kit.c("selection")))
                        .cursor_pointer()
                        .truncate()
                        .child(item.label.clone())
                        .on_click(
                            cx.listener(move |this, _, window, cx| this.accept(i, window, cx)),
                        ),
                );
            }
            body = body.child(
                div()
                    .truncate()
                    .text_color(kit.c("textDim"))
                    .child(self.help.clone()),
            );
        } else if !self.diagnostics.is_empty() {
            let hover = kit.c("hover");
            let mut list = div()
                .id("script-diagnostics")
                .max_h(px(96.))
                .list_scroll_y(window, cx);
            for (i, item) in self.diagnostics.iter().enumerate() {
                let (line, column) = (item.line as usize, item.column as usize);
                list = list.child(
                    div()
                        .id(("script-error", i))
                        .px_2()
                        .py_1()
                        .text_color(kit.c(if item.level == "error" {
                            "danger"
                        } else {
                            "warning"
                        }))
                        .cursor_pointer()
                        .hover(move |r| r.bg(hover))
                        .child(format!("{line}:{column}  {}", item.message))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.jump(line, column, window, cx)
                        })),
                );
            }
            body = body.child(list);
        }
        body
    }

    fn toolbar(&self, cx: &Context<Self>) -> Div {
        let mut bar = row().flex_wrap();
        let kit = &self.kit;
        for (i, path) in self.target.paths.iter().enumerate() {
            let hover = kit.c("hover");
            bar = bar.child(
                div()
                    .id(("script-tab", i))
                    .rounded(px(5.))
                    .px_2()
                    .py_1()
                    .cursor_pointer()
                    .max_w(px(235.))
                    .truncate()
                    .hover(move |s| s.bg(hover))
                    .when(i == self.index, |b| {
                        b.bg(kit.c("hover"))
                            .border_color(kit.c("textDim"))
                            .text_color(kit.c("text"))
                    })
                    .child(path.trim_start_matches("assets/scripts/").to_string())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if i != this.index {
                            this.intent(Intent::Select(i), cx)
                        }
                    })),
            );
        }
        if self.target.running {
            return bar;
        }
        if !self.picking {
            return bar.child(
                frame::button(kit, "New script", false).on_click(cx.listener(|this, _, _, cx| {
                    this.picking = true;
                    cx.notify();
                })),
            );
        }
        bar = bar.child(div().text_color(kit.c("textDim")).child("New script in"));
        for &language in Language::every() {
            if language.is_prebuilt() {
                continue;
            }
            bar = bar.child(frame::button(kit, language.name(), false).on_click(
                cx.listener(move |this, _, _, cx| this.intent(Intent::New(language), cx)),
            ));
        }
        bar.child(
            frame::button(kit, "Cancel", false).on_click(cx.listener(|this, _, _, cx| {
                this.picking = false;
                cx.notify();
            })),
        )
    }

    fn footer(&self, cx: &Context<Self>) -> Div {
        let kit = &self.kit;
        let mut footer = row().flex_wrap();
        if let Some(intent) = self.confirm {
            let label = if intent == Intent::Detach {
                "Detach"
            } else {
                "Discard changes"
            };
            let message = match (intent, self.dirty) {
                (Intent::Detach, true) => "Discard edits and detach? The file stays on disk.",
                (Intent::Detach, false) => "Detach this script? The file stays on disk.",
                _ => "Discard unsaved edits?",
            };
            return footer
                .child(message)
                .child(div().flex_1())
                .child(frame::button(kit, "Cancel", false).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.confirm = None;
                        cx.notify();
                    },
                )))
                .child(
                    frame::button(kit, label, false)
                        .text_color(kit.c("danger"))
                        .on_click(cx.listener(move |this, _, _, cx| this.perform(intent, cx))),
                );
        }
        let loaded = self.saved.is_some();
        if !self.target.paths.is_empty() {
            if !self.target.running {
                if self.index > 0 {
                    footer =
                        footer.child(frame::button(kit, "Earlier", false).on_click(
                            cx.listener(|this, _, _, cx| this.reorder(this.index - 1, cx)),
                        ));
                }
                if self.index + 1 < self.target.paths.len() {
                    footer =
                        footer.child(frame::button(kit, "Later", false).on_click(
                            cx.listener(|this, _, _, cx| this.reorder(this.index + 1, cx)),
                        ));
                }
                footer = footer.child(
                    frame::button(kit, "Detach", false)
                        .on_click(cx.listener(|this, _, _, cx| this.intent(Intent::Detach, cx))),
                );
            }
            footer = footer.child(
                frame::button(kit, "Reload", false)
                    .on_click(cx.listener(|this, _, _, cx| this.intent(Intent::Reload, cx))),
            );
        }
        footer = footer.child(div().flex_1());
        for (tool, label) in [
            (Tool::Ide, "Open IDE"),
            (Tool::Format, "Format"),
            (Tool::Lint, "Clippy"),
            (Tool::Check, "Check"),
            (Tool::Save, "Save"),
        ] {
            // Clippy reads Rust only, and Kotlin has no formatter here.
            let language = self.language();
            if tool == Tool::Lint && !language.is_rust()
                || tool == Tool::Format && language == Language::Kotlin
            {
                continue;
            }
            if loaded || tool == Tool::Ide && !self.target.paths.is_empty() {
                footer = footer.child(
                    frame::button(kit, label, tool == Tool::Save)
                        .on_click(cx.listener(move |this, _, _, cx| this.save(tool, cx))),
                );
            }
        }
        footer
    }
}

impl Render for Scripts {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let locked = self.pending.is_some() || self.confirm.is_some();
        self.source.update(cx, |field, cx| {
            if let Control::Field(spec) = &mut field.control
                && spec.enabled == locked
            {
                spec.enabled = !locked;
                cx.notify();
            }
        });
        if locked && self.search.mode.is_some() {
            self.focus_editor = true;
        }
        if self.focus_editor && !locked {
            self.focus_editor = false;
            self.source.read(cx).focus_handle(cx).focus(window, cx);
        }
        // Completions shrink the source viewport. Reveal once after layout so
        // further scrolling stays under the user's control.
        if std::mem::take(&mut self.reveal_completion) {
            self.reveal(window, cx);
        }
        let kit = self.kit.clone();
        let mut body = div()
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .text_size(px(13.))
            .capture_key_down(cx.listener(Self::key))
            .child(
                div()
                    .id("script-tabs")
                    .max_h(px(80.))
                    .flex_none()
                    .list_scroll_y(window, cx)
                    .when(!locked, |r| r.child(self.toolbar(cx)))
                    .when(locked, |r| r.child(self.path().to_owned())),
            );
        if self.saved.is_some() {
            let status = if self.dirty {
                "Unsaved changes"
            } else {
                if self.language().is_rust() {
                    "Ctrl+Space for suggestions"
                } else {
                    ""
                }
            };
            body = body
                .child(
                    row()
                        .text_color(kit.c("textDim"))
                        .text_size(px(12.))
                        .child(status)
                        .when(!locked, |row| row.child(self.search_buttons(cx)))
                        .child(
                            div().flex_1().min_w_0().truncate().text_right().child(
                                self.guest_toolchain
                                    .clone()
                                    .unwrap_or_else(|| self.toolchain.clone()),
                            ),
                        ),
                )
                .when(!locked, |body| body.children(self.search_bar(cx)))
                .child(self.code(cx))
                .child(self.results(window, cx));
        } else {
            let message = if self.target.paths.is_empty() {
                if self.target.running {
                    "Stop the game before adding a script."
                } else {
                    "Create a script for this actor in Rust or another language. Scripts run alongside the actor’s blocks."
                }
            } else {
                ""
            };
            body = body.child(div().flex_1().min_h_0().p_2().child(message));
        }
        if !self.error.is_empty() || !self.note.is_empty() {
            body = body.child(
                div()
                    .id("script-message")
                    .flex_none()
                    .max_h(px(75.))
                    .list_scroll_y(window, cx)
                    .text_size(px(12.))
                    .text_color(kit.c(if !self.error.is_empty() {
                        "danger"
                    } else {
                        "textDim"
                    }))
                    .child(if self.error.is_empty() {
                        self.note.clone()
                    } else {
                        self.error.clone()
                    }),
            );
        }
        if let Some((_, job)) = &self.pending {
            body.child(row().child(job.label()))
        } else {
            body.child(self.footer(cx))
        }
    }
}
