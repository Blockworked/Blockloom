use super::{Confirm, Panel, document, frame, nodes};
use blockloom_core::simulation::{Fallback, MAX_NODES, Preset, Shape};
use blockloom_node_canvas::CanvasEdit;
use blockstitch_gpui::{controls::Kit, list_scroll::ListScroll};
use gpui::{prelude::*, *};

fn button(kit: &Kit, label: &'static str, enabled: bool) -> Stateful<Div> {
    frame::action_button(kit, label, label, false, enabled)
        .h(px(29.))
        .px_2()
}

fn row() -> Div {
    div().flex().flex_none().flex_wrap().items_center().gap_1()
}

fn column() -> Div {
    div().flex().flex_col().flex_none().gap_2()
}

fn label(text: impl Into<SharedString>) -> Div {
    div()
        .flex_none()
        .font_weight(FontWeight::SEMIBOLD)
        .child(text.into())
}

fn note(kit: &Kit, text: impl Into<SharedString>) -> Div {
    div()
        .flex_none()
        .text_size(px(12.))
        .text_color(kit.c("textDim"))
        .child(text.into())
}

impl Panel {
    fn toolbar(&self, cx: &mut Context<Self>) -> Div {
        let kit = &self.kit;
        let doc = &self.board.read(cx).doc;
        let (undo, redo) = doc.history();
        let can_add = doc.graph.nodes.len() < MAX_NODES;
        let can_show = self.source || (self.invalid().is_none() && self.preview.is_some());
        let toggle = if self.source {
            "Show graph"
        } else {
            "Show WGSL"
        };
        let mut presets = row().child(note(kit, "Presets").mr_1());
        for (name, preset) in [
            ("Fireflies", Preset::Fireflies),
            ("Ink", Preset::Ink),
            ("Islands", Preset::Islands),
        ] {
            presets = presets.child(
                button(kit, name, true)
                    .on_click(cx.listener(move |this, _, _, cx| this.preset(preset, cx))),
            );
        }
        row().justify_between().child(presets).child(
            row()
                .child(button(kit, toggle, can_show).when(can_show, |b| {
                    b.on_click(cx.listener(|this, _, _, cx| {
                        this.adding = false;
                        this.source = !this.source;
                        cx.notify();
                    }))
                }))
                .child(button(kit, "Add node", can_add).when(can_add, |b| {
                    b.child(frame::icon(kit, "plus", 14., "text"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.add_at = None;
                            this.adding = !this.adding;
                            this.source = false;
                            cx.notify();
                        }))
                }))
                .child(button(kit, "Undo", undo).when(undo, |b| {
                    b.on_click(cx.listener(|this, _, _, cx| {
                        this.edit(cx, |canvas, doc| {
                            canvas.undo(doc);
                            Ok(())
                        })
                    }))
                }))
                .child(button(kit, "Redo", redo).when(redo, |b| {
                    b.on_click(cx.listener(|this, _, _, cx| {
                        this.edit(cx, |canvas, doc| {
                            canvas.redo(doc);
                            Ok(())
                        })
                    }))
                }))
                .child(
                    button(kit, "Fit", true).on_click(cx.listener(|this, _, _, cx| {
                        this.source = false;
                        this.edit(cx, |canvas, _| {
                            canvas.fit();
                            Ok(())
                        });
                        cx.notify();
                    })),
                ),
        )
    }

    fn catalog(&self, cx: &mut Context<Self>) -> Div {
        let kit = &self.kit;
        let hover = kit.c("hover");
        let help = "Drag a new source to an input. Operations take the current output when the types match.";
        let mut choices = column()
            .child(row().justify_between().child(label("Add node")).child(
                button(kit, "Back", true).on_click(cx.listener(|this, _, _, cx| {
                    this.adding = false;
                    cx.notify();
                })),
            ))
            .child(note(kit, help));
        for (i, (kind, op)) in nodes::catalog().into_iter().enumerate() {
            if matches!(i, 0 | 3) {
                choices = choices.child(label(if i == 0 { "Points" } else { "Grids" }));
            }
            choices = choices.child(
                div()
                    .id(kind)
                    .role(Role::Button)
                    .tab_index(0)
                    .aria_label(nodes::title(op))
                    .cursor_pointer()
                    .flex_none()
                    .border_t_1()
                    .border_color(kit.c("borderSoft"))
                    .py_1()
                    .px_1()
                    .hover(move |s| s.bg(hover))
                    .child(nodes::title(op))
                    .child(note(kit, nodes::hint(op)))
                    .on_click(cx.listener(move |this, _, _, cx| this.add(kind, op, cx))),
            );
        }
        choices
    }

    fn inspector(&self, cx: &mut Context<Self>) -> Div {
        let kit = &self.kit;
        let doc = &self.board.read(cx).doc;
        let Some(node) = self.selected.as_deref().and_then(|id| doc.node(id)) else {
            return column().child(label("Node settings")).child(note(
                kit,
                "Select a node to change its values or make it the output.",
            ));
        };
        let endpoint = document::outlet(node);
        let output = doc.graph.output == node.id;
        let mut editor = column()
            .child(label(format!("{}  {}", nodes::title(node.op), node.id)))
            .child(note(kit, nodes::hint(node.op)));
        for input in &self.fields {
            editor = editor.child(
                row()
                    .justify_between()
                    .child(input.param.name)
                    .child(input.field.clone()),
            );
        }
        editor.child(
            row()
                .child(
                    button(
                        kit,
                        if output {
                            "Current output"
                        } else {
                            "Use as output"
                        },
                        !output,
                    )
                    .when(!output, |b| {
                        b.on_click(cx.listener(move |this, _, _, cx| {
                            this.edit(cx, |canvas, doc| {
                                canvas.apply(
                                    doc,
                                    CanvasEdit::SetOutputs(vec![endpoint.clone()]),
                                    Some(endpoint.node.clone()),
                                )
                            });
                        }))
                    }),
                )
                .child(
                    button(kit, "Remove node", true).on_click(cx.listener(|this, _, _, cx| {
                        this.edit(cx, |canvas, doc| canvas.remove_selected(doc))
                    })),
                ),
        )
    }

    fn reference(&self, cx: &mut Context<Self>) -> Div {
        let kit = &self.kit;
        let mut body = column()
            .pt_2()
            .border_t_1()
            .border_color(kit.c("borderSoft"));
        if let Some(issue) = self.invalid().or(self.issue.as_deref()) {
            return body
                .child(label("Check this draft"))
                .child(div().text_color(kit.c("danger")).child(issue.to_owned()));
        }
        let Some(preview) = &self.preview else {
            return body.child(note(
                kit,
                "Checking the graph and preparing the CPU preview...",
            ));
        };
        let plan = &preview.plan;
        let image = preview.image.clone();
        let rect = std::rc::Rc::new(std::cell::Cell::new(Bounds::<Pixels>::default()));
        let painted = rect.clone();
        let sample = self.sample.and_then(|index| preview.inspect(index));
        let position = sample.as_ref().map(|(xy, _)| *xy);
        let tick = preview.frame.next.tick();
        let shape = match plan.shape {
            Shape::Particles { count: 1 } => "1 point".into(),
            Shape::Particles { count } => format!("{count} points"),
            Shape::Grid { width, height } => format!("{width} x {height} grid"),
        };
        body = body
            .child(
                row()
                    .justify_between()
                    .child(label("CPU preview"))
                    .child(note(kit, shape)),
            )
            .child(
                div()
                    .id("simulation-preview")
                    .w_full()
                    .aspect_ratio(16. / 9.)
                    .flex_none()
                    .overflow_hidden()
                    .cursor(CursorStyle::Crosshair)
                    .child(
                        canvas(
                            |_, _, _| (),
                            move |bounds, _, window, _| {
                                painted.set(bounds);
                                let _ = window.paint_image(
                                    bounds,
                                    bounds,
                                    px(5.).into(),
                                    image,
                                    0,
                                    false,
                                );
                                if let Some([x, y]) = position {
                                    let center = bounds.origin
                                        + point(bounds.size.width * x, bounds.size.height * y);
                                    for (radius, color) in
                                        [(6., rgb(0x16202f)), (5., rgb(0xffffff))]
                                    {
                                        let r = px(radius);
                                        let bounds =
                                            Bounds::new(center - point(r, r), size(r * 2., r * 2.));
                                        window.paint_quad(quad(
                                            bounds,
                                            r,
                                            transparent_black(),
                                            px(1.),
                                            color,
                                            BorderStyle::Solid,
                                        ));
                                    }
                                }
                            },
                        )
                        .size_full(),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                            if let Some(reference) = &this.preview {
                                let bounds = rect.get();
                                let at = e.position - bounds.origin;
                                this.sample = reference
                                    .pick(at.x / bounds.size.width, at.y / bounds.size.height);
                                cx.notify();
                            }
                        }),
                    ),
            )
            .child(note(
                kit,
                sample.map_or_else(
                    || "Click to inspect a cell or point.".to_owned(),
                    |(_, text)| text,
                ),
            ));
        if plan.has_delay() {
            let mut controls = row().child(note(kit, format!("Step {tick}")).mr_1());
            for (label, count) in [("Step", 1), ("10 steps", 10), ("Reset", 0)] {
                let enabled = !self.checking && (count != 0 || tick > 1);
                controls = controls.child(button(kit, label, enabled).when(enabled, |b| {
                    b.on_click(cx.listener(move |this, _, _, cx| this.step(count, cx)))
                }));
            }
            body = body.child(controls);
        }
        let budget = plan.budget;
        let dispatch = if budget.dispatches == 1 {
            "dispatch"
        } else {
            "dispatches"
        };
        body.child(label("GPU cost per step"))
            .child(note(
                kit,
                format!(
                    "{} {dispatch}, {} invocations",
                    budget.dispatches, budget.invocations
                ),
            ))
            .child(note(
                kit,
                format!(
                    "{} B storage, {} B upload, {} B readback",
                    budget.storage_bytes, budget.upload_bytes, budget.readback_bytes
                ),
            ))
            .child(note(kit, format!("Revision {}", &plan.revision[..12])))
            .child(note(
                kit,
                "Play checks GPU results on the CPU. See Run log for the active path.",
            ))
    }

    fn workspace(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.source
            && self.invalid().is_none()
            && let Some(preview) = &self.preview
        {
            let kit = &self.kit;
            let plan = &preview.plan;
            let mut list = column().p_2().child(label("Generated WGSL")).child(note(
                kit,
                "Each numbered node writes a new buffer. A delay reads the previous step.",
            ));
            for stage in &plan.stages {
                let reads: Vec<_> = stage
                    .inputs
                    .iter()
                    .map(|&i| plan.resource_ids[i].to_string())
                    .collect();
                let caption = if reads.is_empty() {
                    format!("Node {}", stage.node)
                } else {
                    format!("Node {} reads {}", stage.node, reads.join(", "))
                };
                let source = stage.kernel.source.clone();
                list = list
                    .child(
                        row()
                            .child(label(caption))
                            .child(note(kit, format!("Workgroups {}", stage.groups[0])))
                            .child(
                                frame::action_button(
                                    kit,
                                    format!("copy-stage-{}", stage.node),
                                    "Copy",
                                    false,
                                    true,
                                )
                                .h(px(26.))
                                .on_click(cx.listener(
                                    move |_, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            source.clone(),
                                        ))
                                    },
                                )),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(12.))
                            .font_family("monospace")
                            .whitespace_nowrap()
                            .child(stage.kernel.source.clone()),
                    );
            }
            return div()
                .id("simulation-source")
                .size_full()
                .overflow_scroll()
                .rounded(px(6.))
                .bg(kit.c("canvas"))
                .child(list)
                .into_any_element();
        }
        self.board.clone().into_any_element()
    }

    fn execution(&self, cx: &mut Context<Self>) -> Div {
        let kit = &self.kit;
        let graph = &self.board.read(cx).doc.graph;
        let cpu = graph.fallback == Fallback::Cpu;
        let mut controls = row();
        for (name, on, gpu) in [
            ("Allow GPU", graph.gpu, true),
            ("Allow CPU fallback", cpu, false),
        ] {
            controls = controls.child(
                button(kit, name, true)
                    .role(Role::CheckBox)
                    .aria_toggled(on.into())
                    .child(frame::icon(
                        kit,
                        if on { "square-check" } else { "square" },
                        14.,
                        if on { "accent" } else { "textDim" },
                    ))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.change(cx, |graph| {
                            if gpu {
                                graph.gpu = !graph.gpu;
                            } else {
                                graph.fallback = if cpu { Fallback::Hide } else { Fallback::Cpu };
                            }
                        })
                    })),
            );
        }
        let text = match (graph.gpu, cpu) {
            (true, true) => "Use CPU if GPU execution fails or is unavailable.",
            (true, false) => "Hide the effect when GPU execution is unavailable.",
            (false, true) => "CPU only. This can be faster for small effects.",
            (false, false) => "Effect off. Keep the graph for later.",
        };
        column().gap_1().child(controls).child(note(kit, text))
    }

    fn footer(&self, cx: &mut Context<Self>) -> Div {
        let kit = &self.kit;
        let can_apply = self.preview.is_some() && self.invalid().is_none() && !self.checking;
        let mut controls = row();
        if self.target.original.is_some() {
            controls = controls.child(frame::button(kit, "Remove graph", false).on_click(
                cx.listener(|this, _, _, cx| {
                    this.confirm = Some(Confirm::Remove);
                    cx.notify();
                }),
            ));
        }
        controls = controls
            .child(
                frame::button(kit, "Cancel", false)
                    .on_click(cx.listener(|this, _, _, cx| this.cancel(cx))),
            )
            .child(
                frame::action_button(kit, "apply-simulation", "Apply graph", true, can_apply)
                    .when(can_apply, |b| {
                        b.on_click(cx.listener(|this, _, _, cx| this.apply(cx)))
                    }),
            );
        row()
            .justify_between()
            .border_t_1()
            .border_color(kit.c("borderSoft"))
            .pt_2()
            .child(self.execution(cx))
            .child(controls)
    }
}

impl Render for Panel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let kit = &self.kit;
        let root = div()
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .text_size(px(13.));
        if self.pending.is_some() {
            return root
                .justify_center()
                .items_center()
                .child("Applying the simulation graph...");
        }
        if let Some(confirm) = self.confirm {
            let (question, action) = match confirm {
                Confirm::Discard => ("Discard your edits to this graph?", "Discard edits"),
                Confirm::Remove => (
                    "Remove the graph from this project and discard your draft?",
                    "Remove graph",
                ),
            };
            return root
                .justify_center()
                .items_center()
                .child(label(question))
                .child(
                    row()
                        .child(
                            frame::button(kit, "Keep editing", false)
                                .on_click(cx.listener(|this, _, _, cx| this.cancel(cx))),
                        )
                        .child(
                            frame::button(kit, action, true)
                                .on_click(cx.listener(|this, _, _, cx| this.apply(cx))),
                        ),
                );
        }

        let (width, height) = Self::size(window);
        let stacked = width < 700.;
        let scroll = stacked || height < 400.;
        let settings = if self.adding {
            self.catalog(cx)
        } else {
            column().child(self.inspector(cx)).child(self.reference(cx))
        };
        let settings = div()
            .id(if self.adding {
                "add-simulation-node"
            } else {
                "simulation-settings"
            })
            .flex_none()
            .min_h_0()
            .when(stacked, |d| d.w_full())
            .when(!stacked, |d| {
                d.w(px(290.)).h_full().pr_2().list_scroll_y(window, cx)
            })
            .child(settings);
        let content = div()
            .flex()
            .gap_3()
            .min_h_0()
            .when(stacked, |d| d.flex_col().flex_none())
            .when(!stacked && scroll, |d| d.flex_none().h(px(345.)))
            .when(!scroll, |d| d.flex_1())
            .child(
                div()
                    .min_w_0()
                    .min_h_0()
                    .when(stacked, |d| d.flex_none().h(px(280.)))
                    .when(!stacked, |d| d.flex_1().h_full())
                    .child(self.workspace(cx)),
            )
            .child(settings);

        let placement = if self.target.three {
            "6.4 x 3.6 m at the origin, facing +Z"
        } else {
            "640 x 360 px at the origin, z = -1"
        };
        let help =
            format!("Decoration for all scenes. {placement}. Drag from an output to an input.");
        let mut body = div()
            .flex()
            .flex_col()
            .gap_2()
            .min_h_0()
            .when(scroll, |d| d.flex_none())
            .when(!scroll, |d| d.flex_1())
            .child(self.toolbar(cx))
            .child(note(kit, help))
            .child(content);
        if let Some(error) = &self.error {
            body = body.child(div().text_color(kit.c("danger")).child(error.clone()));
        }
        body = body
            .child(note(
                kit,
                "With a graph attached, gameplay reads zero scene luminance and exposure uses manual EV.",
            ))
            .child(note(
                kit,
                "To work in an older editor, remove the graph in a separate copy.",
            ))
            .child(self.footer(cx));
        root.child(
            div()
                .id("simulation-editor")
                .flex()
                .flex_col()
                .min_h_0()
                .flex_1()
                .when(scroll, |d| d.list_scroll_y(window, cx))
                .child(body),
        )
    }
}
