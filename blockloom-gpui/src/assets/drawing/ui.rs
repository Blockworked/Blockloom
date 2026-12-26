use super::*;
use crate::{frame, workspace::tool};
use blockstitch_gpui::list_scroll::ListScroll;

const SWATCHES: [&str; 21] = [
    "#FFFFFF", "#D9DFE8", "#98A6B9", "#64748B", "#384252", "#1D3557", "#101010", "#FA6756",
    "#F4994A", "#FFC052", "#49B69B", "#4C97FF", "#AD83EA", "#EC73A7", "#B72B44", "#A97252",
    "#E4C68F", "#2B8458", "#2158C7", "#7041B5", "#B83981",
];

fn row() -> Div {
    div().flex().flex_none().items_center().gap_1()
}

fn label(text: impl Into<SharedString>) -> Div {
    div()
        .flex_none()
        .text_size(px(13.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(text.into())
}

fn chip(kit: &Kit, color: Option<&str>) -> Div {
    let view = div()
        .size(px(16.))
        .rounded(px(3.))
        .border_1()
        .border_color(kit.c("border"));
    if let Some(value) = color.and_then(document::color) {
        view.bg(rgb(value))
    } else {
        view.child(frame::icon(kit, "x", 14., "textDim"))
    }
}

impl Drawing {
    fn header(&self, compact: bool, cx: &Context<Self>) -> Div {
        let kit = &self.kit;
        let mut bar = row()
            .h(px(50.))
            .px_2()
            .gap_2()
            .border_b_1()
            .border_color(kit.c("borderSoft"));
        if self.discard {
            return bar
                .child(label("Discard drawing changes?"))
                .child(div().flex_1())
                .child(
                    frame::button(kit, "Keep editing", true).on_click(cx.listener(
                        |this, _, window, cx| {
                            this.focus.focus(window, cx);
                            this.cancel(cx);
                        },
                    )),
                )
                .child(
                    frame::button(kit, "Discard", false)
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(ArtEvent::Close))),
                );
        }
        bar = bar
            .when(!compact, |b| {
                b.child(frame::icon(kit, "brush", 17., "text"))
                    .child(label("Drawing"))
            })
            .child(self.name.clone())
            .child(div().flex_1());
        for (redo, label, icon, enabled) in [
            (
                false,
                "Undo",
                "undo-2",
                !self.edit.undo.is_empty() || !self.edit.corners.is_empty(),
            ),
            (
                true,
                "Redo",
                "redo-2",
                !self.edit.redo.is_empty() && self.edit.corners.is_empty(),
            ),
        ] {
            bar = bar.child(
                tool(kit, label, icon, false, !compact)
                    .when(!enabled, |s| s.opacity(0.38).cursor(CursorStyle::Arrow))
                    .when(enabled, |s| {
                        s.tab_index(0)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.focus.focus(window, cx);
                                this.history(redo, cx);
                            }))
                    }),
            );
        }
        let renamed = self.existing && text(&self.name, cx) != self.initial_name;
        let save_label = if self.exporting.is_some() {
            "Encoding…"
        } else if self.use_on_actor {
            "Save and use"
        } else if renamed {
            "Save copy"
        } else {
            "Save image"
        };
        bar.child(
            tool(kit, "Export SVG", "download", false, !compact)
                .tab_index(0)
                .on_click(cx.listener(|this, _, _, cx| this.export_svg(cx))),
        )
        .child(
            frame::button(kit, "Cancel", false)
                .on_click(cx.listener(|this, _, _, cx| this.cancel(cx))),
        )
        .child(
            frame::action_button(kit, "save-drawing", save_label, true, !self.blocked())
                .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
        )
    }

    fn tools(&self, compact: bool, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let kit = &self.kit;
        let mut rail = div()
            .id("drawing-tools")
            .w(px(if compact { 48. } else { 126. }))
            .flex_none()
            .list_scroll_y(window, cx)
            .p_2()
            .border_r_1()
            .border_color(kit.c("borderSoft"));
        for (kind, title, glyph, key) in [
            (Tool::Select, "Select", "mouse-pointer-click", "V"),
            (Tool::Draw(Kind::Brush), "Brush", "brush", "B"),
            (Tool::Draw(Kind::Line), "Line", "pencil", "L"),
            (Tool::Draw(Kind::Rect), "Rectangle", "square", "R"),
            (Tool::Draw(Kind::Ellipse), "Ellipse", "disc", "O"),
            (Tool::Draw(Kind::Polygon), "Polygon", "pentagon", "P"),
            (Tool::Reshape, "Reshape", "spline", "A"),
            (Tool::Erase, "Eraser", "eraser", "E"),
            (Tool::Sample, "Pick color", "pipette", "I"),
            (Tool::Pan, "Pan", "hand", "H"),
        ] {
            let selected = self.edit.tool == kind;
            rail = rail.child(
                tool(kit, title, glyph, selected, !compact)
                    .tab_index(0)
                    .mb_1()
                    .h(px(32.))
                    .when(!compact, |s| {
                        s.justify_start()
                            .child(div().flex_1())
                            .child(div().text_color(kit.c("textDim")).child(key))
                    })
                    .when(selected, |s| {
                        s.bg(kit.c("selection"))
                            .border_1()
                            .border_color(kit.c("accent"))
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.focus.focus(window, cx);
                        this.choose(kind, cx);
                    })),
            );
        }
        rail
    }

    fn controls(&self, compact: bool, stacked: bool, cx: &Context<Self>) -> Div {
        let kit = &self.kit;
        let mut bar = row();
        let board = &self.edit.current.board;
        if self.background.is_none() {
            bar = bar
                .child(self.dimensions[0].clone())
                .child("×")
                .child(self.dimensions[1].clone())
                .when(!compact, |b| b.child("px"))
                .child(
                    frame::button(kit, "Resize", false)
                        .px_2()
                        .h(px(27.))
                        .text_size(px(12.))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.focus.focus(window, cx);
                            this.resize(cx);
                        })),
                );
        } else {
            bar = bar.child(format!("{} × {} px", board.width, board.height));
        }
        let zoom = row()
            .child(
                tool(kit, "Zoom out", "zoom-out", false, false)
                    .tab_index(0)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.stage.zoom(&this.edit.current.board, -1, None);
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .w(px(40.))
                    .text_center()
                    .child(self.stage.label(board)),
            )
            .child(
                tool(kit, "Zoom in", "zoom-in", false, false)
                    .tab_index(0)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.stage.zoom(&this.edit.current.board, 1, None);
                        cx.notify();
                    })),
            )
            .child(
                tool(kit, "Fit", "scan", false, !compact)
                    .tab_index(0)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.stage.fit();
                        cx.notify();
                    })),
            );
        row()
            .px_2()
            .border_t_1()
            .border_color(kit.c("borderSoft"))
            .when(stacked, |s| s.flex_col().h(px(67.)).justify_center())
            .when(!stacked, |s| s.h(px(41.)).justify_between())
            .child(bar)
            .child(zoom)
    }

    fn palette(&self, cx: &Context<Self>) -> Div {
        let kit = &self.kit;
        let style = self.edit.style();
        let accent = kit.c("accent");
        let border = kit.c("border");
        let mut tabs = row();
        for (fill, title, color) in [
            (true, "Fill", style.fill.as_deref()),
            (false, "Stroke", style.stroke.as_deref()),
        ] {
            let enabled = !fill || self.edit.can_fill();
            let active = fill == self.fill;
            tabs = tabs.child(
                row()
                    .id(title)
                    .h(px(30.))
                    .px_2()
                    .flex_1()
                    .gap_2()
                    .rounded(px(5.))
                    .border_1()
                    .border_color(if active { accent } else { border })
                    .role(Role::Button)
                    .aria_label(title)
                    .when(active, |s| s.bg(kit.c("selection")))
                    .when(!enabled, |s| s.opacity(0.38))
                    .when(enabled, |s| {
                        s.cursor_pointer()
                            .tab_index(0)
                            .hover(move |s| s.border_color(accent))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.focus.focus(window, cx);
                                this.fill = fill;
                                this.sync_style(cx);
                            }))
                    })
                    .child(chip(kit, if enabled { color } else { None }))
                    .child(title),
            );
        }
        let selected = if self.fill {
            &style.fill
        } else {
            &style.stroke
        };
        let mut colors = div().flex().flex_col().flex_none().gap_1();
        for swatches in SWATCHES.chunks(7) {
            let mut line = row();
            for &hex in swatches {
                let active = selected
                    .as_ref()
                    .is_some_and(|s| s.eq_ignore_ascii_case(hex));
                line = line.child(
                    div()
                        .id(hex)
                        .size(px(24.))
                        .flex_none()
                        .rounded(px(5.))
                        .role(Role::Button)
                        .aria_label(hex)
                        .tab_index(0)
                        .cursor_pointer()
                        .border_1()
                        .border_color(if active { accent } else { border })
                        .hover(move |s| s.border_color(accent))
                        .focus_visible(move |s| s.border_color(accent))
                        .when(active, |s| s.p(px(2.)))
                        .child(
                            div()
                                .size_full()
                                .rounded(px(3.))
                                .bg(rgb(color(hex).unwrap())),
                        )
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.focus.focus(window, cx);
                            this.apply_color(Some(hex.into()), cx);
                        })),
                );
            }
            colors = colors.child(line);
        }
        let can_clear = if self.fill {
            style.stroke.is_some()
        } else {
            self.edit.can_fill() && style.fill.is_some()
        };
        let mut panel = div()
            .flex()
            .flex_col()
            .flex_none()
            .gap_2()
            .child(tabs)
            .child(colors)
            .child(
                row().gap_2().child(self.hex.clone()).child(
                    frame::action_button(kit, "drawing-clear", "None", false, can_clear)
                        .w(px(68.))
                        .h(px(27.))
                        .text_size(px(12.))
                        .when(can_clear, |s| {
                            s.on_click(cx.listener(|this, _, _, cx| this.apply_color(None, cx)))
                        }),
                ),
            );
        for (i, title) in ["Stroke width (px)", "Opacity (%)"].into_iter().enumerate() {
            panel = panel.child(
                div()
                    .flex_none()
                    .child(div().text_color(kit.c("textDim")).child(title))
                    .child(
                        row()
                            .child(self.sliders[i].clone())
                            .child(self.values[i].clone()),
                    ),
            );
        }
        panel
    }

    fn layers(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let kit = &self.kit;
        let selected = self.edit.current.selected;
        let layers = &self.edit.current.board.shapes;
        let mut buttons = row().child(label("Layers")).child(div().flex_1());
        #[derive(Clone, Copy)]
        enum Action {
            Forward,
            Backward,
            Duplicate,
            Delete,
        }
        for (action, title, glyph, enabled) in [
            (
                Action::Forward,
                "Bring forward",
                "chevron-up",
                selected.is_some_and(|i| i + 1 < layers.len()),
            ),
            (
                Action::Backward,
                "Send backward",
                "chevron-down",
                selected.is_some_and(|i| i > 0),
            ),
            (Action::Duplicate, "Duplicate", "copy", selected.is_some()),
            (Action::Delete, "Delete", "trash-2", selected.is_some()),
        ] {
            buttons = buttons.child(
                tool(kit, title, glyph, false, false)
                    .w(px(26.))
                    .when(!enabled, |s| s.opacity(0.38).cursor(CursorStyle::Arrow))
                    .when(enabled, |s| {
                        s.tab_index(0)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.focus.focus(window, cx);
                                this.error = None;
                                match action {
                                    Action::Forward => this.edit.reorder(true),
                                    Action::Backward => this.edit.reorder(false),
                                    Action::Duplicate => this.error = this.edit.duplicate().err(),
                                    Action::Delete => this.edit.remove(),
                                }
                                this.sync_style(cx);
                            }))
                    }),
            );
        }
        let mut transforms = row().mb_1();
        for (title, op) in [
            ("Flip X", document::TransformShape::FlipX),
            ("Flip Y", document::TransformShape::FlipY),
            ("Rotate", document::TransformShape::Rotate),
        ] {
            transforms = transforms.child(
                frame::action_button(kit, title, title, false, selected.is_some())
                    .flex_1()
                    .h(px(26.))
                    .text_size(px(12.))
                    .px_1()
                    .when(selected.is_some(), |s| {
                        s.on_click(cx.listener(move |this, _, window, cx| {
                            this.focus.focus(window, cx);
                            this.edit.transform(op);
                            cx.notify();
                        }))
                    }),
            );
        }
        let panel = div()
            .mt_2()
            .pt_2()
            .border_t_1()
            .border_color(kit.c("borderSoft"))
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(175.))
            .child(buttons)
            .child(transforms);
        let count = layers.len() + usize::from(self.background.is_some());
        if count == 0 {
            return panel.child(
                div()
                    .text_color(kit.c("textDim"))
                    .child("Draw a shape to add a layer."),
            );
        }
        let list = uniform_list(
            "drawing-layers",
            count,
            cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                range.map(|index| this.layer(index, cx)).collect()
            }),
        );
        panel.child(
            blockstitch_gpui::list_scroll::vertical_list(list, &self.layer_scroll, window, cx)
                .flex_1()
                .min_h_0()
                .w_full(),
        )
    }

    fn layer(&self, index: usize, cx: &Context<Self>) -> AnyElement {
        let kit = &self.kit;
        let layers = &self.edit.current.board.shapes;
        let item = row().w_full().h(px(28.)).px_2().gap_2();
        let Some(i) = layers.len().checked_sub(index + 1) else {
            return item
                .text_color(kit.c("textDim"))
                .child(frame::icon(kit, "lock", 16., "textDim"))
                .child("Original image")
                .into_any_element();
        };
        let shape = &layers[i];
        let title = format!("{} {}", shape.kind.label(), i + 1);
        let color = shape
            .style
            .fill
            .as_deref()
            .or(shape.style.stroke.as_deref());
        let hover = kit.c("hover");
        item.id(("drawing-layer", i))
            .cursor_pointer()
            .rounded(px(4.))
            .tab_index(0)
            .role(Role::Button)
            .aria_label(title.clone())
            .when(self.edit.current.selected == Some(i), |s| {
                s.bg(kit.c("selection"))
            })
            .hover(move |s| s.bg(hover))
            .child(chip(kit, color))
            .child(title)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.focus.focus(window, cx);
                if !this.finish_polygon(cx) {
                    return;
                }
                this.edit.choose(Tool::Select);
                this.edit.select(Some(i));
                this.sync_style(cx);
            }))
            .into_any_element()
    }

    fn hint(&self) -> &'static str {
        match self.edit.tool {
            Tool::Select => {
                "Drag a shape to move it or drag a corner to resize. Use the arrow keys to nudge."
            }
            Tool::Draw(Kind::Brush) => "Drag to paint. Use Select to move or recolor a stroke.",
            Tool::Draw(Kind::Rect) => "Drag to draw a rectangle. Hold Shift for a square.",
            Tool::Draw(Kind::Ellipse) => "Drag to draw an ellipse. Hold Shift for a circle.",
            Tool::Draw(Kind::Line) => "Drag to draw a line. Hold Shift to snap to 45 degrees.",
            Tool::Draw(Kind::Polygon) => {
                "Click to add corners. Click the first point or press Enter to finish."
            }
            Tool::Reshape => {
                "Drag a point. Click a polygon edge to add a corner. Alt-click a point to remove it."
            }
            Tool::Erase => "Click or drag to remove whole shapes. The original image stays intact.",
            Tool::Sample => "Click a color on the canvas to use it for the active fill or stroke.",
            Tool::Pan => "Drag to pan. Hold Ctrl and scroll to zoom around the pointer.",
        }
    }
}

impl Render for Drawing {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let kit = &self.kit;
        let width = f64::from(window.viewport_size().width) - 2. * frame::inset(window);
        let compact = width < 920.;
        let root = div()
            .id("drawing")
            .size_full()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(kit.c("panel"))
            .text_color(kit.c("text"))
            .text_size(px(12.))
            .child(self.header(compact, cx));
        if let Some(error) = self.fatal {
            return root.child(div().p_2().text_color(kit.c("danger")).child(error));
        }
        root.child(
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .relative()
                .child(self.tools(compact, window, cx))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .child(self.canvas(cx))
                        .child(self.controls(compact, width < 730., cx)),
                )
                .child(
                    div()
                        .id("drawing-inspector")
                        .list_scroll_y(window, cx)
                        .flex_none()
                        .w(px(220.))
                        .border_l_1()
                        .border_color(kit.c("borderSoft"))
                        .p_3()
                        .flex()
                        .flex_col()
                        .child(self.palette(cx).flex_none())
                        .child(self.layers(window, cx)),
                )
                .when(self.blocked(), |s| {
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
                .text_color(kit.c(if self.error.is_some() {
                    "danger"
                } else {
                    "textDim"
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(self.error.unwrap_or_else(|| self.hint())),
                )
                .when(!self.edit.corners.is_empty(), |row| {
                    row.child(
                        frame::action_button(
                            kit,
                            "finish-polygon",
                            "Finish",
                            true,
                            self.edit.corners.len() >= 3,
                        )
                        .h(px(24.))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.focus.focus(window, cx);
                            this.finish_polygon(cx);
                        })),
                    )
                    .child(
                        tool(kit, "Cancel polygon", "x", false, false)
                            .h(px(24.))
                            .on_click(cx.listener(|this, _, _, cx| this.cancel(cx))),
                    )
                }),
        )
    }
}
