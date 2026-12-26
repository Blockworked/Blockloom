use super::*;
use crate::{frame, workspace::tool};
use blockstitch_gpui::list_scroll::ListScroll;

fn row() -> Div {
    div().flex().flex_none().items_center().gap_1()
}

fn title(label: impl Into<SharedString>) -> Div {
    div()
        .flex_none()
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(13.))
        .child(label.into())
}

fn swatch(hex: &str, side: f32) -> Div {
    div()
        .size(px(side))
        .flex_none()
        .rounded(px(4.))
        .bg(rgb(u32::from_str_radix(&hex[1..], 16).unwrap()))
        .border_1()
        .border_color(black().opacity(0.15))
}

impl ModelBuilder {
    fn button(
        &self,
        label: &'static str,
        enabled: bool,
        cx: &Context<Self>,
        click: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        frame::action_button(&self.kit, label, label, false, enabled)
            .h(px(28.))
            .px_2()
            .text_size(px(12.))
            .when(enabled, |button| {
                button.on_click(cx.listener(move |this, _, window, cx| {
                    window.focus(&this.focus, cx);
                    click(this, cx);
                }))
            })
    }

    fn header(&self, compact: bool, cx: &Context<Self>) -> Div {
        let kit = &self.kit;
        let header = row()
            .h(px(50.))
            .px_2()
            .gap_2()
            .border_b_1()
            .border_color(kit.c("borderSoft"));
        if self.discard {
            return header
                .child(title("Discard model changes?"))
                .child(div().flex_1())
                .child(
                    frame::button(kit, "Keep editing", true).on_click(cx.listener(
                        |this, _, window, cx| {
                            window.focus(&this.focus, cx);
                            this.cancel(cx);
                        },
                    )),
                )
                .child(
                    frame::button(kit, "Discard", false)
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(ArtEvent::Close))),
                );
        }
        let renamed = self.existing && self.initial_name != self.stem(cx);
        let can_save = self.invalid.is_none() && self.valid_name(cx);
        let save = frame::action_button(
            kit,
            "save-model",
            if self.use_on_actor {
                "Save and use"
            } else if renamed {
                "Save copy"
            } else {
                "Save model"
            },
            true,
            can_save,
        );
        let mut header = header
            .when(!compact, |s| {
                s.child(frame::icon(kit, "box", 17., "text"))
                    .child(title("Model builder"))
            })
            .child(self.name.clone())
            .child(div().flex_1());
        for (redo, label, glyph, enabled) in [
            (
                false,
                "Undo",
                "undo-2",
                !self.undo.is_empty() || self.invalid.is_some(),
            ),
            (
                true,
                "Redo",
                "redo-2",
                !self.redo.is_empty() && self.invalid.is_none(),
            ),
        ] {
            header = header.child(
                tool(kit, label, glyph, false, !compact)
                    .when(!enabled, |s| s.opacity(0.38).cursor(CursorStyle::Arrow))
                    .when(enabled, |s| {
                        s.tab_index(0)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                window.focus(&this.focus, cx);
                                this.history(redo, cx);
                            }))
                    }),
            );
        }
        header
            .child(
                frame::button(kit, "Cancel", false)
                    .on_click(cx.listener(|this, _, _, cx| this.cancel(cx))),
            )
            .child(save.when(can_save, |s| {
                s.on_click(cx.listener(|this, _, _, cx| this.save(cx)))
            }))
    }

    fn parts(&self, cx: &Context<Self>) -> Div {
        let kit = &self.kit;
        let parts = &self.draft.model.parts;
        let mut list = div().flex().flex_col().flex_none().gap_1().child(
            row()
                .h(px(28.))
                .justify_between()
                .child(title("Parts"))
                .child(
                    div()
                        .text_color(kit.c("textDim"))
                        .child(format!("{} / {LIMIT}", parts.len())),
                ),
        );
        for (i, part) in parts.iter().enumerate().rev() {
            let active = i == self.draft.selected;
            let name = format!("{} {}", part.kind.label(), i + 1);
            let hover = kit.c("hover");
            list = list.child(
                row()
                    .id(("model-part", i))
                    .role(Role::Button)
                    .aria_label(name.clone())
                    .aria_selected(active)
                    .tab_index(0)
                    .gap_2()
                    .h(px(30.))
                    .px_2()
                    .rounded(px(5.))
                    .cursor_pointer()
                    .when(active, |s| {
                        s.bg(kit.c("selection")).font_weight(FontWeight::SEMIBOLD)
                    })
                    .when(!active, |s| s.hover(move |s| s.bg(hover)))
                    .child(swatch(&part.color, 15.))
                    .child(name)
                    .when(active, |s| {
                        s.child(div().flex_1())
                            .child(frame::icon(kit, "check", 14., "text"))
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        window.focus(&this.focus, cx);
                        this.select(i, cx);
                    })),
            );
        }
        list
    }

    fn shape(&self, cx: &Context<Self>) -> Div {
        let kit = &self.kit;
        let mut choices = row();
        for (i, kind) in Shape::ALL.into_iter().enumerate() {
            let selected = self.draft.part().kind == kind;
            choices = choices.child(
                div()
                    .id(("change-shape", i))
                    .role(Role::Button)
                    .aria_label(format!("Change shape to {}", kind.label().to_lowercase()))
                    .aria_selected(selected)
                    .tab_index(0)
                    .cursor_pointer()
                    .px(px(6.))
                    .h(px(28.))
                    .rounded(px(5.))
                    .flex()
                    .items_center()
                    .border_1()
                    .border_color(kit.c("borderSoft"))
                    .when(selected, |s| {
                        s.bg(kit.c("selection")).border_color(kit.c("accent"))
                    })
                    .when(!selected, |s| s.hover(|s| s.bg(kit.c("hover"))))
                    .child(kind.label())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if this.draft.part().kind == kind || this.invalid.is_some() {
                            return;
                        }
                        window.focus(&this.focus, cx);
                        this.checkpoint();
                        this.draft.model.parts[this.draft.selected].kind = kind;
                        this.changed(cx);
                    })),
            );
        }
        choices
    }

    fn inspector(
        &self,
        compact: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let kit = &self.kit;
        let part = self.draft.part();
        let n = self.draft.model.parts.len();
        let mut inspector = div()
            .id("model-properties")
            .list_scroll_y(window, cx)
            .w(px(250.))
            .flex_none()
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .border_l_1()
            .border_color(kit.c("borderSoft"))
            .child(title(format!(
                "{} {}",
                part.kind.label(),
                self.draft.selected + 1
            )))
            .child(
                row()
                    .gap_2()
                    .child(self.button(
                        "Duplicate",
                        self.invalid.is_none() && n < LIMIT,
                        cx,
                        |this, cx| this.append(None, cx),
                    ))
                    .child(self.button(
                        "Delete",
                        self.invalid.is_none() && n > 1,
                        cx,
                        Self::delete,
                    )),
            )
            .child("Shape")
            .child(self.shape(cx));
        for (i, label) in GROUPS.into_iter().enumerate() {
            inspector =
                inspector
                    .child(row().justify_between().child(label).when(i == 2, |s| {
                        s.child(div().text_color(kit.c("textDim")).child("Degrees"))
                    }))
                    .child(row().gap_2().children(AXES.into_iter().enumerate().map(
                        |(j, axis)| {
                            div()
                                .flex()
                                .flex_col()
                                .flex_none()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(kit.c("textDim"))
                                        .child(axis),
                                )
                                .child(self.inputs[i * 3 + j].clone())
                        },
                    )));
        }
        let mut colors = row().gap_1();
        for color in COLORS {
            let selected = part.color.eq_ignore_ascii_case(color);
            colors = colors.child(
                div()
                    .id(color)
                    .role(Role::Button)
                    .aria_label(format!("Color {color}"))
                    .aria_selected(selected)
                    .tab_index(0)
                    .cursor_pointer()
                    .flex_none()
                    .p(px(2.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(if selected {
                        kit.c("text")
                    } else {
                        transparent_black()
                    })
                    .hover(|s| s.border_color(kit.c("textDim")))
                    .child(swatch(color, 18.))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        window.focus(&this.focus, cx);
                        this.inputs[9].update(cx, |f, cx| f.set_text(color, cx));
                        this.typing = None;
                        this.edit(9, cx);
                        this.typing = None;
                    })),
            );
        }
        inspector
            .child(
                row()
                    .gap_2()
                    .pt_1()
                    .child("Color")
                    .child(div().flex_1())
                    .child(swatch(&part.color, 22.))
                    .child(self.inputs[9].clone()),
            )
            .child(colors)
            .when(compact, |s| s.child(self.parts(cx)))
    }

    fn viewport(&self, compact: bool, cx: &Context<Self>) -> Div {
        let kit = &self.kit;
        let mut tools = row().px_2().py_1().flex_wrap();
        let add = self.invalid.is_none() && self.draft.model.parts.len() < LIMIT;
        if !compact {
            tools = tools.child(div().mr_1().text_color(kit.c("textDim")).child("Add"));
        }
        for kind in Shape::ALL {
            tools = tools.child(self.button(kind.label(), add, cx, move |this, cx| {
                this.append(Some(kind), cx)
            }));
        }
        tools = tools.child(div().flex_1());
        for (mode, label, icon) in [(false, "Orbit", "rotate-cw"), (true, "Move", "move")] {
            tools = tools.child(
                tool(kit, label, icon, self.move_mode == mode, !compact)
                    .aria_selected(self.move_mode == mode)
                    .when(self.move_mode == mode, |s| {
                        s.bg(kit.c("selection"))
                            .border_1()
                            .border_color(kit.c("accent"))
                    })
                    .tab_index(0)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        window.focus(&this.focus, cx);
                        this.move_mode = mode;
                        cx.notify();
                    })),
            );
        }
        let mut view = row()
            .px_2()
            .h(px(41.))
            .border_t_1()
            .border_color(kit.c("borderSoft"));
        for (label, yaw, pitch) in [("Front", 0., 0.), ("Side", 90., 0.), ("Top", 0., 90.)] {
            view = view.child(self.button(label, true, cx, move |this, cx| {
                this.camera = Camera::new(&this.draft.model);
                this.camera.yaw = yaw;
                this.camera.pitch = pitch;
                cx.notify();
            }));
        }
        let reset = tool(kit, "Reset view", "scan", false, !compact)
            .tab_index(0)
            .on_click(cx.listener(|this, _, _, cx| {
                this.camera = Camera::new(&this.draft.model);
                cx.notify();
            }));
        let mut zoom = row().gap_1();
        for (factor, label, icon) in [(0.8, "Zoom out", "zoom-out"), (1.25, "Zoom in", "zoom-in")] {
            if factor > 1. && !compact {
                zoom = zoom.child(
                    div()
                        .text_size(px(11.))
                        .text_color(kit.c("textDim"))
                        .child(format!("{:.0}%", self.camera.zoom * 100.)),
                );
            }
            zoom = zoom.child(
                tool(kit, label, icon, false, false)
                    .tab_index(0)
                    .on_click(cx.listener(move |this, _, _, cx| this.zoom(factor, cx))),
            );
        }
        let stage = div()
            .id("model-view")
            .role(Role::Group)
            .aria_label("Model preview")
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .bg(kit.c("canvas"))
            .cursor(if self.move_mode {
                CursorStyle::Crosshair
            } else {
                CursorStyle::OpenHand
            })
            .child(self.preview.draw(
                &self.draft.model,
                self.draft.selected,
                self.camera,
                self.drag.as_ref().is_some_and(|d| d.changed) || self.typing.is_some(),
                kit,
            ))
            .when(!compact, |s| s.child(self.camera.axes(kit)))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press))
            .on_mouse_move(cx.listener(Self::moved))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::release))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::release))
            .on_scroll(cx.listener(|this, event: &ScrollEvent, window, cx| {
                let dy = f32::from(event.delta.pixel_delta(window.line_height()).y);
                this.zoom((dy * 0.005).exp(), cx);
                cx.stop_propagation();
            }));
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(tools.border_b_1().border_color(kit.c("borderSoft")))
            .child(stage)
            .child(view.child(div().flex_1()).child(zoom).child(reset))
    }

    fn hint(&self) -> &'static str {
        if self.discard {
            "Keep editing or discard your changes."
        } else if self.drag.is_some() {
            "Release to finish or press Escape to cancel."
        } else if self.move_mode {
            "Drag a part to move it. Use Front, Side or Top to move along two axes."
        } else {
            "Click a part to select it. Drag to orbit, Shift-drag to pan, or scroll to zoom."
        }
    }
}

impl Render for ModelBuilder {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let kit = &self.kit;
        let compact = f64::from(window.viewport_size().width) - 2. * frame::inset(window) < 920.;
        let error = self.invalid.or_else(|| {
            (!self.valid_name(cx))
                .then_some("Invalid name: enter a file name without slashes or a leading dot.")
        });
        div()
            .id("model-builder")
            .size_full()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(kit.c("panel"))
            .text_color(kit.c("text"))
            .text_size(px(12.))
            .child(self.header(compact, cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .when(!compact, |s| {
                        s.child(
                            div()
                                .id("model-parts")
                                .w(px(152.))
                                .flex_none()
                                .list_scroll_y(window, cx)
                                .border_r_1()
                                .border_color(kit.c("borderSoft"))
                                .p_2()
                                .child(self.parts(cx)),
                        )
                    })
                    .child(self.viewport(compact, cx))
                    .child(self.inspector(compact, window, cx))
                    .relative()
                    .when(self.discard, |s| {
                        s.child(
                            div()
                                .absolute()
                                .top_0()
                                .left_0()
                                .size_full()
                                .occlude()
                                .bg(kit.c("panel").opacity(0.52)),
                        )
                    }),
            )
            .child(
                row()
                    .h(px(30.))
                    .px_3()
                    .border_t_1()
                    .border_color(kit.c("borderSoft"))
                    .text_color(kit.c(if error.is_some() { "danger" } else { "textDim" }))
                    .child(error.unwrap_or_else(|| self.hint())),
            )
    }
}
