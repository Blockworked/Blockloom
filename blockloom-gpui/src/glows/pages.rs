//! The panel drawn: the body and its brushes, the time and the places to look
//! from, the list of glows and what is picked of them.
use super::*;

impl GlowsPanel {
    fn button(
        &self,
        id: impl Into<ElementId>,
        label: &'static str,
        glyph: &str,
        on: bool,
        cx: &Context<Self>,
        run: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        tool_with_id(&self.kit, id, label, glyph, on, true)
            .tab_index(0)
            .when(!on, |d| d.bg(self.kit.c("panelRaised")))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.focus.focus(window, cx);
                run(this, cx);
            }))
    }

    fn line(&self, text: impl Into<SharedString>, tone: &str) -> Div {
        div()
            .flex_none()
            .text_color(self.kit.c(tone))
            .child(text.into())
    }

    fn labeled(&self, label: impl Into<SharedString>, control: impl IntoElement) -> Div {
        div()
            .flex()
            .flex_none()
            .items_center()
            .min_h(px(26.))
            .gap_2()
            .child(self.line(label, "textDim").w(px(165.)))
            .child(control)
    }

    fn strip(&self) -> Div {
        div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap_1()
            .min_h(px(34.))
            .px_2()
            .py(px(3.))
            .border_b_1()
            .border_color(self.kit.c("borderSoft"))
    }

    fn bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let round = self.round();
        let open = self.open.clone().unwrap_or_default();
        let picker = (!round.is_empty())
            .then(|| self.combo("own:open", "Which body", &open, round, window, cx));
        let width = self.view.width.to_string();
        let width = self.input("own:width", "Brush width", &width, 56., window, cx);
        let mut strip = self.strip().children(picker);
        if self.event().is_some() && !self.running {
            let brushes = [
                (GlowBrush::Paint, "Paint", "brush"),
                (GlowBrush::Erase, "Erase", "eraser"),
                (GlowBrush::Points, "Move points", "spline"),
            ];
            for (i, (brush, label, glyph)) in brushes.into_iter().enumerate() {
                let on = self.brushing && self.view.brush == brush;
                let button =
                    self.button(("glows-brush", i), label, glyph, on, cx, move |this, cx| {
                        this.brush(brush, cx)
                    });
                strip = strip.child(button);
            }
            strip = strip.child(width).child(self.line("° wide", "textDim"));
        }
        strip
    }

    fn preview(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let slider = self.slider(window, cx);
        let clock = self.view.clock;
        let typed = clock.map_or_else(String::new, |c| c.to_string());
        let typed = self.input("own:clock", "Seconds on the clock", &typed, 76., window, cx);
        let hottest = self.button(
            "glows-hottest",
            "All at their hottest",
            "flame",
            clock.is_none(),
            cx,
            |this, cx| this.set_clock(None, cx),
        );
        let mut strip = self
            .strip()
            .child(self.line("Time", "textDim"))
            .child(slider)
            .child(typed)
            .child(self.line("s", "textDim"))
            .child(hottest)
            .child(self.line("Look from", "textDim").ml_2())
            .child(
                self.button("glows-orbit", "Orbit", "orbit", false, cx, |this, cx| {
                    this.look(None, cx)
                }),
            );
        let sites: Vec<_> = self.actors.iter().filter(|a| a.site).cloned().collect();
        for (i, site) in sites.into_iter().enumerate() {
            let (hover, id) = (self.kit.c("hover"), site.id);
            strip = strip.child(
                div()
                    .id(("glows-site", i))
                    .role(Role::Button)
                    .aria_label(format!("Look from {}", site.name))
                    .tab_index(0)
                    .px_2()
                    .py(px(3.))
                    .rounded(px(4.))
                    .bg(self.kit.c("panelRaised"))
                    .hover(move |d| d.bg(hover))
                    .cursor_pointer()
                    .child(site.name)
                    .on_click(cx.listener(move |this, _, _, cx| this.look(Some(id.clone()), cx))),
            );
        }
        strip
    }

    fn list(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let events = self.body().map(|b| b.events.clone()).unwrap_or_default();
        let kit = self.kit.clone();
        let mut list = div().id("glows-list").flex().flex_col().p_1().gap(px(1.));
        for (i, event) in events.into_iter().enumerate() {
            let (hover, id) = (kit.c("hover"), event.id);
            let on = id == self.pick;
            list = list.child(
                div()
                    .id(("glows-item", i))
                    .role(Role::ListItem)
                    .aria_label(event.name.clone())
                    .tab_index(0)
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .h(px(24.))
                    .px_2()
                    .rounded(px(4.))
                    .cursor_pointer()
                    .when(on, |d| d.bg(kit.c("selection")))
                    .hover(move |d| d.bg(hover))
                    .child(swatch(&event.color).size(px(10.)).rounded_full())
                    .child(div().flex_1().min_w_0().truncate().child(event.name))
                    .on_click(cx.listener(move |this, _, _, cx| this.choose(id.clone(), cx))),
            );
        }
        let mut more = div().flex().flex_none().flex_wrap().gap_1().p_1();
        for (kind, label, glyph) in [
            ("impact", "Add an impact", "circle-dot"),
            ("fissure", "Add a fissure", "zap"),
            ("patch", "Add a patch", "brush"),
        ] {
            let add = self.button(kind, label, glyph, false, cx, move |this, cx| {
                this.add(kind, cx)
            });
            more = more.child(add);
        }
        list.child(more).list_scroll_y(window, cx)
    }

    fn field(&mut self, field: &Field, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (path, label) = (field.path, field.label);
        match field.kind {
            Kind::Toggle => {
                let on = field.value == "true";
                self.labeled(label, self.tick(path, label, on, cx))
            }
            Kind::Choice(all) => {
                let options = all.iter().map(|(k, l)| (k.to_string(), l.to_string()));
                let combo = self.combo(path, label, &field.value, options.collect(), window, cx);
                self.labeled(label, combo)
            }
            Kind::Color => {
                let input = self.input(path, label, &field.value, 92., window, cx);
                let mut row = self
                    .labeled(label, swatch(&field.value).size(px(18.)).rounded(px(4.)))
                    .child(input);
                // Lava, embers, a cold fire and two lamps.
                for (i, color) in ["#FF7A2E", "#FF4A14", "#FFC46B", "#7FB4FF", "#9CFFB0"]
                    .into_iter()
                    .enumerate()
                {
                    row = row.child(
                        swatch(color)
                            .id((path, i))
                            .role(Role::Button)
                            .aria_label(format!("{label} {color}"))
                            .tab_index(0)
                            .size(px(14.))
                            .rounded(px(3.))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.finish_fields(cx);
                                this.put(path, color, cx);
                            })),
                    );
                }
                row
            }
            _ => {
                let input = self.input(path, label, &field.value, 180., window, cx);
                self.labeled(label, input)
            }
        }
    }

    fn tick(
        &self,
        path: &'static str,
        label: &'static str,
        on: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let accent = self.kit.c("accent");
        div()
            .id(path)
            .role(Role::CheckBox)
            .aria_label(label)
            .tab_index(0)
            .cursor_pointer()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(18.))
            .rounded(px(4.))
            .border_1()
            .border_color(if on { accent } else { self.kit.c("textDim") })
            .when(on, |d| {
                d.bg(accent)
                    .child(frame::icon(&self.kit, "check", 12., "window"))
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.finish_fields(cx);
                this.put(path, if on { "false" } else { "true" }, cx);
            }))
    }

    /// How it cools, over time. Once it is drawn by hand its points move.
    fn curve(&self, event: &GlowEvent, cx: &Context<Self>) -> Div {
        const HIGH: f32 = 92.;
        let shown = self.held.as_ref().map_or(event, |(_, held)| held);
        let by_hand = !shown.cooling.is_empty();
        let trace = form::trace(shown, 120);
        let span = form::chart_span(shown);
        let (chart, accent) = (self.chart.clone(), self.kit.c("accent"));
        let line = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                chart.set(bounds);
                let mut path = PathBuilder::stroke(px(2.));
                for (i, (x, y)) in trace.iter().enumerate() {
                    let at = point(
                        bounds.left() + bounds.size.width * *x,
                        bounds.top() + bounds.size.height * (1. - *y),
                    );
                    if i == 0 {
                        path.move_to(at);
                    } else {
                        path.line_to(at);
                    }
                }
                if let Ok(path) = path.build() {
                    window.paint_path(path, accent);
                }
            },
        );
        let knobs = shown.cooling.iter().enumerate().map(|(i, [after, share])| {
            let held = self.held.as_ref().is_some_and(|(h, _)| *h == i);
            div()
                .absolute()
                .left(relative(((after + shown.rise) / span).clamp(0., 1.)))
                .top(relative(1. - share))
                .ml(px(-4.))
                .mt(px(-4.))
                .size(px(8.))
                .rounded_full()
                .border_1()
                .border_color(accent)
                .bg(if held { accent } else { self.kit.c("panel") })
        });
        let area = div()
            .id("glows-curve")
            .relative()
            .h(px(HIGH))
            .w_full()
            .max_w(px(520.))
            .rounded(px(4.))
            .border_1()
            .border_color(self.kit.c("borderSoft"))
            .bg(self.kit.c("panelRaised"))
            .child(line.absolute().size_full())
            .children(knobs)
            .when(by_hand, |d| {
                d.cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, e, _, cx| this.press_curve(e, cx)),
                    )
                    .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                        if this.held.is_some() {
                            this.drag_curve(e.position, e.pressed_button.is_none(), cx);
                        }
                    }))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, e: &MouseUpEvent, _, cx| {
                            this.drag_curve(e.position, true, cx)
                        }),
                    )
            });
        let (label, glyph) = if by_hand {
            ("Back to a half-life", "undo-2")
        } else {
            ("Draw the cooling by hand", "spline")
        };
        let flip = self.button("glows-by-hand", label, glyph, false, cx, |this, cx| {
            this.finish_fields(cx);
            if let Some(event) = this.event() {
                let points = if event.cooling.is_empty() {
                    form::drawn(event)
                } else {
                    vec![]
                };
                this.change(json!({ "cooling": points }), cx);
            }
        });
        let said = if by_hand {
            format!(
                "{span:.0} s across. Press to add a point, drag to move it, twice to remove it."
            )
        } else {
            format!("{span:.0} s across")
        };
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap_1()
            .child(area)
            .child(self.line(said, "textDim"))
            .child(div().flex().child(flip))
    }

    fn strokes(
        &mut self,
        event: &GlowEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut out = vec![];
        if event.strokes.is_empty() {
            let none = "Nothing is drawn yet: take Paint and draw on the body in the scene.";
            out.push(self.line(none, "warning").into_any_element());
        }
        for (i, stroke) in event.strokes.iter().enumerate() {
            let what = match (stroke.erase, stroke.points.len()) {
                (true, _) => "Taken away".to_string(),
                (_, 1) => "Spot".into(),
                (_, n) => format!("Line, {n} points"),
            };
            let width = self.input(
                &format!("stroke:{i}/width"),
                "Degrees from its middle to its edge",
                &stroke.width.to_string(),
                56.,
                window,
                cx,
            );
            let taper = self.input(
                &format!("stroke:{i}/taper"),
                "How much narrower its ends are, 0 to 1",
                &stroke.taper.to_string(),
                56.,
                window,
                cx,
            );
            let cut = tool_with_id(
                &self.kit,
                ("glows-cut", i),
                "Take this stroke away",
                "trash",
                false,
                false,
            )
            .h(px(22.))
            .tab_index(0)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.inputs.clear();
                if let Some(event) = this.event() {
                    let mut strokes = event.strokes.clone();
                    strokes.remove(i);
                    this.change(json!({ "strokes": strokes }), cx);
                }
            }));
            let long = stroke.points.len() > 1;
            let row = self
                .labeled(what, width)
                .child(self.line("° wide", "textDim"))
                .when(long, |d| {
                    d.child(taper).child(self.line("thinner ends", "textDim"))
                })
                .child(cut);
            out.push(row.into_any_element());
        }
        out
    }

    fn details(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let sheet = div()
            .id("glows-details")
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .gap_1()
            .p_2()
            .list_scroll_y(window, cx);
        let Some(event) = self.event().cloned() else {
            let say = match (self.open.is_some(), self.actors.iter().any(|a| a.round)) {
                (true, _) => "Nothing glows on it yet. Add an impact, a fissure or a patch.",
                (_, true) => "Pick a sphere above, then add what glows on it.",
                _ => "Add a sphere to the scene first: that is the body things glow on.",
            };
            return sheet.child(self.line(say, "textDim"));
        };
        let mut out: Vec<AnyElement> = vec![];
        for (head, fields) in form::groups(&event) {
            if !head.is_empty() {
                out.push(self.line(head, "textDim").pt_1p5().into_any_element());
            }
            for field in &fields {
                out.push(self.field(field, window, cx).into_any_element());
            }
            match head {
                "Time" => out.push(self.curve(&event, cx).into_any_element()),
                "Shape" => out.extend(self.strokes(&event, window, cx)),
                _ => {}
            }
        }
        if let Some(body) = self.body() {
            let (period, phase) = (body.period.to_string(), body.phase.to_string());
            let saves = body.saves;
            out.push(
                self.line("The body, for all its glows", "textDim")
                    .pt_1p5()
                    .into_any_element(),
            );
            for (path, label, value) in [
                ("body:period", "One turn takes (s)", period),
                ("body:phase", "Turned at the start (°)", phase),
            ] {
                let input = self.input(path, label, &value, 180., window, cx);
                out.push(self.labeled(label, input).into_any_element());
            }
            let label = "Remember between runs";
            let tick = self.tick("body:saves", label, saves, cx);
            out.push(self.labeled(label, tick).into_any_element());
        }
        let last = div()
            .flex()
            .flex_none()
            .gap_1()
            .pt_1()
            .child(
                self.button("glows-copy", "Copy", "copy", false, cx, |this, cx| {
                    this.finish_fields(cx);
                    this.ask("copy_glow", json!({"glow": this.pick}), cx);
                }),
            )
            .child(
                self.button("glows-remove", "Remove", "trash", false, cx, |this, cx| {
                    this.inputs.clear();
                    this.ask("remove_glow", json!({"glow": this.pick}), cx);
                }),
            );
        sheet.children(out).child(last)
    }
}

fn swatch(color: &str) -> Div {
    let hex = color.trim_start_matches('#');
    let hex = u32::from_str_radix(hex, 16).unwrap_or(0x888888);
    div().flex_none().bg(rgb(hex))
}

impl Render for GlowsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let wide = self.width >= WIDE;
        let (bar, preview) = (self.bar(window, cx), self.preview(window, cx));
        let (list, details) = (self.list(window, cx), self.details(window, cx));
        let refused = self.refused.clone();
        let refused = refused.map(|why| self.line(why, "danger").px_2().py_1());
        let playing = (self.running).then(|| {
            self.line("Stop the game to change what glows.", "textDim")
                .px_2()
                .py_1()
        });
        div()
            .track_focus(&self.focus)
            .size_full()
            .bg(self.kit.c("panel"))
            .text_size(px(12.))
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(bar)
            .child(preview)
            .children(refused)
            .children(playing)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .when(!wide, |d| d.flex_col())
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .border_color(self.kit.c("borderSoft"))
                            .when(wide, |d| d.w(px(210.)).flex_none().h_full().border_r_1())
                            .when(!wide, |d| d.h(px(120.)).flex_none().w_full().border_b_1())
                            .child(list),
                    )
                    .child(details),
            )
    }
}
