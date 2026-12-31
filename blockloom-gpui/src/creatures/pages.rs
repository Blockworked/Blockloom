//! The panel drawn: its bar, its lists, its pictures and what each page
//! shows.
use super::*;
use blockloom_core::creature::propose::Measure;
use blockloom_core::creature::starters::Starter as Body;

/// What a button does.
type Pressed = Box<dyn Fn(&mut CreaturesPanel, &mut Context<CreaturesPanel>)>;

fn hex(color: &str) -> Hsla {
    let n = u32::from_str_radix(color.trim_start_matches('#'), 16).unwrap_or(0x888888);
    rgb(n).into()
}

impl CreaturesPanel {
    // ── Small pieces ────────────────────────────────────────────────────

    fn wide(&self) -> f32 {
        if self.width >= WIDE { 230. } else { 180. }
    }

    fn labeled(&self, label: impl Into<SharedString>, control: impl IntoElement) -> Div {
        let label = div()
            .w(px(170.))
            .flex_none()
            .text_color(self.kit.c("textDim"))
            .child(label.into());
        div()
            .flex()
            .flex_none()
            .items_center()
            .min_h(px(26.))
            .gap_2()
            .child(label)
            .child(control)
    }

    fn line(&self, text: impl Into<SharedString>, tone: &str) -> Div {
        div()
            .flex_none()
            .max_w(px(560.))
            .text_color(self.kit.c(tone))
            .child(text.into())
    }

    fn head(&self, text: impl Into<SharedString>) -> Div {
        div()
            .flex_none()
            .pt_1p5()
            .text_color(self.kit.c("textDim"))
            .child(text.into())
    }

    fn button(
        &self,
        id: impl Into<ElementId>,
        label: &'static str,
        glyph: &str,
        cx: &Context<Self>,
        run: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        tool_with_id(&self.kit, id, label, glyph, false, true)
            .tab_index(0)
            .bg(self.kit.c("panelRaised"))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.focus.focus(window, cx);
                run(this, cx);
            }))
    }

    fn sheet(&self, id: &'static str) -> Stateful<Div> {
        div()
            .id(id)
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .gap_1()
            .p_2()
    }

    fn mark(
        &self,
        id: String,
        label: SharedString,
        on: bool,
        cx: &Context<Self>,
        flip: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let accent = self.kit.c("accent");
        div()
            .id(SharedString::from(id))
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
                flip(this, cx);
            }))
    }

    fn input(
        &mut self,
        path: &str,
        label: &str,
        value: &str,
        empty: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<StitchControl> {
        let (kit, owner, width) = (self.kit.clone(), self.owner(), self.wide());
        let key = path.to_string();
        let input = self.inputs.entry(key.clone()).or_insert_with(|| {
            let control = cx.new(|cx| {
                let field = TextField {
                    enabled: true,
                    font_size: Some(12.),
                    placeholder_text: empty.into(),
                    ..Default::default()
                };
                let mut field = StitchControl::new(Control::Field(field), kit, window, cx);
                field.size = Some((width.into(), 26.));
                field.set_accessible_name(Some(label.into()), cx);
                field
            });
            cx.subscribe_in(
                &control,
                window,
                move |this, _, event: &ControlEvent, window, cx| {
                    let accepted = matches!(event, ControlEvent::Accepted);
                    if accepted || matches!(event, ControlEvent::EditingFinished) {
                        this.finish_field(&key, cx);
                    }
                    if accepted {
                        this.focus.focus(window, cx);
                    }
                },
            )
            .detach();
            Input {
                control,
                owner: owner.clone(),
                value: String::new(),
            }
        });
        if input.owner != owner || input.value != value {
            input.owner = owner;
            input.value = value.into();
            let control = input.control.clone();
            control.update(cx, |field, cx| field.set_text(value, cx));
        }
        input.control.clone()
    }

    /// A list to choose from. What was chosen goes to [`Self::chosen`].
    fn combo(
        &mut self,
        path: &str,
        label: &str,
        value: &str,
        mut options: form::Options,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<StitchControl> {
        let at = options.iter().position(|(v, _)| v == value);
        let index = at.unwrap_or_else(|| {
            options.push((value.into(), format!("{value} (missing)")));
            options.len() - 1
        });
        let next = Combo {
            enabled: true,
            model: options.iter().map(|(_, label)| label.clone()).collect(),
            current_index: index,
            font_size: Some(12.),
            ..Default::default()
        };
        let (kit, owner, width) = (self.kit.clone(), self.owner(), self.wide());
        let key = path.to_string();
        let input = self.inputs.entry(key.clone()).or_insert_with(|| {
            let control = cx.new(|cx| {
                let mut view = StitchControl::new(Control::Combo(next.clone()), kit, window, cx);
                view.set_accessible_name(Some(label.into()), cx);
                view.size = Some((width.into(), 26.));
                view
            });
            cx.subscribe(&control, move |this, _, event: &ControlEvent, cx| {
                if let ControlEvent::Selected(index) = event {
                    this.chosen(&key, *index, cx);
                }
            })
            .detach();
            Input {
                control,
                owner: owner.clone(),
                value: String::new(),
            }
        });
        input.owner = owner;
        let stale = matches!(&input.control.read(cx).control, Control::Combo(old)
            if old.model != next.model || old.current_index != next.current_index);
        if stale {
            input.control.update(cx, |view, cx| {
                view.control = Control::Combo(next);
                cx.notify();
            });
        }
        input.control.clone()
    }

    fn starters() -> form::Options {
        let mut out = vec![(String::new(), "New family".to_string())];
        out.extend(Body::ALL.map(|k| (k.name().to_string(), k.name().to_string())));
        out
    }

    fn measures(none: Option<&str>) -> form::Options {
        let none = none.map(|none| (String::new(), none.to_string()));
        let all = Measure::ALL.map(|m| {
            let unit = match m {
                Measure::Height | Measure::Width | Measure::Length => ", mm",
                Measure::Speed => ", mm a second",
                _ => "",
            };
            (m.word().to_string(), format!("{}{unit}", m.word()))
        });
        none.into_iter().chain(all).collect()
    }

    fn ways() -> form::Options {
        [
            ("sample", "Anywhere in the ranges"),
            ("nudge", "A few small changes"),
        ]
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .to_vec()
    }

    /// Acts on the choice `index` of the list at `path`.
    fn chosen(&mut self, path: &str, index: usize, cx: &mut Context<Self>) {
        let nth = |options: &form::Options| options.get(index).map(|(value, _)| value.clone());
        match path {
            "open" => {
                if let Some(id) = nth(&self.families).filter(|id| Some(id) != self.open.as_ref()) {
                    self.finish_fields(cx);
                    self.show(Some(id), cx);
                    self.look_again(cx);
                }
            }
            "new" => {
                if let Some(starter) = nth(&Self::starters()).filter(|k| !k.is_empty()) {
                    self.finish_fields(cx);
                    self.ask(
                        "create_creature_family",
                        json!({"starter": starter}),
                        Some(Wait::Made),
                        cx,
                    );
                }
            }
            "wish:how" | "wish:measure" | "wish:prefer" => {
                let options = match path {
                    "wish:how" => Self::ways(),
                    "wish:measure" => Self::measures(None),
                    _ => Self::measures(Some("The first that fit")),
                };
                if let Some(value) = nth(&options) {
                    self.wish_for(&path[5..], &value, cx);
                }
            }
            _ => {
                let rows = self.rows();
                let field = form::fields(&rows).into_iter().find(|f| f.path == path);
                if let Some(Kind::Choice(options)) = field.map(|f| f.kind.clone())
                    && let Some(value) = nth(&options)
                {
                    self.finish_fields(cx);
                    self.inputs.clear();
                    self.put(path, &value, cx);
                }
            }
        }
    }

    /// Paints a body: every part as a flat shape, the furthest first. What
    /// isn't there is only outlined.
    fn body_picture(&self, outlines: Vec<Outline>, height: f32) -> Div {
        let (dim, back) = (self.kit.c("textDim"), self.kit.c("panelRaised"));
        let paint = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let all = || outlines.iter().flat_map(|o| o.points.iter());
                let (mut low, mut high) = ([f32::MAX; 2], [f32::MIN; 2]);
                for p in all() {
                    for axis in 0..2 {
                        low[axis] = low[axis].min(p[axis]);
                        high[axis] = high[axis].max(p[axis]);
                    }
                }
                if low[0] > high[0] {
                    return;
                }
                let (w, h): (f32, f32) = (bounds.size.width.into(), bounds.size.height.into());
                let span = [(high[0] - low[0]).max(0.01), (high[1] - low[1]).max(0.01)];
                let scale = ((w - 16.) / span[0]).min((h - 16.) / span[1]).max(1.);
                let at = |p: &[f32; 2]| {
                    let x = w / 2. + (p[0] - (low[0] + high[0]) / 2.) * scale;
                    let y = h / 2. - (p[1] - (low[1] + high[1]) / 2.) * scale;
                    bounds.origin + point(px(x), px(y))
                };
                for outline in &outlines {
                    let Some(first) = outline.points.first() else {
                        continue;
                    };
                    let around = |mut path: PathBuilder| {
                        path.move_to(at(first));
                        outline.points[1..].iter().for_each(|p| path.line_to(at(p)));
                        path.close();
                        path.build().ok()
                    };
                    let color = hex(&outline.color);
                    if !outline.missing
                        && let Some(path) = around(PathBuilder::fill())
                    {
                        window.paint_path(path, color);
                    }
                    if let Some(path) = around(PathBuilder::stroke(px(1.))) {
                        let line = if outline.missing {
                            dim.opacity(0.5)
                        } else {
                            hsla(0., 0., 0., 0.35)
                        };
                        window.paint_path(path, line);
                    }
                }
            },
        )
        .size_full();
        div()
            .flex_none()
            .w_full()
            .h(px(height))
            .rounded(px(5.))
            .overflow_hidden()
            .bg(back)
            .child(paint)
    }

    // ── The bar and the list ────────────────────────────────────────────

    fn tab(
        &self,
        id: &'static str,
        label: &'static str,
        glyph: &str,
        page: Page,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        tool_with_id(
            &self.kit,
            id,
            label,
            glyph,
            self.page == page,
            self.width >= WIDE,
        )
        .tab_index(0)
        .on_click(cx.listener(move |this, _, _, cx| {
            this.finish_fields(cx);
            (this.page, this.refused, this.said) = (page, None, None);
            cx.notify();
        }))
    }

    fn bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let families = self.families.clone();
        let picker = (!families.is_empty()).then(|| {
            let open = self.open.clone().unwrap_or_default();
            self.combo("open", "Which family", &open, families, window, cx)
        });
        let new = self.combo("new", "New family", "", Self::starters(), window, cx);
        div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap_1()
            .min_h(px(34.))
            .px_2()
            .border_b_1()
            .border_color(self.kit.c("borderSoft"))
            .child(self.tab("creatures-family", "Family", "dna", Page::Family, cx))
            .child(self.tab("creatures-variants", "Variants", "wand", Page::Variants, cx))
            .child(self.tab(
                "creatures-alive",
                "While playing",
                "activity",
                Page::Alive,
                cx,
            ))
            .child(div().flex_1())
            .children(picker)
            .child(new)
    }

    fn list(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let kit = self.kit.clone();
        let row = |this: &Self, group: Group, at: usize, cx: &Context<Self>| {
            let picked = this.pick == (group, at);
            let (hover, label) = (kit.c("hover"), form::title(&this.family, group, at));
            div()
                .id(("creatures-item", group as usize * 100_000 + at))
                .role(Role::ListItem)
                .aria_label(label.clone())
                .tab_index(0)
                .flex()
                .flex_none()
                .items_center()
                .h(px(24.))
                .px_2()
                .rounded(px(4.))
                .cursor_pointer()
                .when(picked, |d| d.bg(kit.c("selection")))
                .hover(move |d| d.bg(hover))
                .child(div().flex_1().min_w_0().truncate().child(label))
                .on_click(cx.listener(move |this, _, _, cx| this.pick(group, at, cx)))
        };
        let turn = tool_with_id(&kit, "creatures-turn", "Turn it", "rotate-cw", false, false)
            .absolute()
            .right_1()
            .top_1()
            .tab_index(0)
            .on_click(cx.listener(|this, _, _, cx| {
                this.turn = (this.turn + TURN) % 360.;
                cx.notify();
            }));
        let picture = div()
            .relative()
            .flex_none()
            .p_1()
            .child(self.body_picture(self.picture(), 170.))
            .child(turn);
        let mut list = div()
            .id("creatures-list")
            .flex()
            .flex_col()
            .p_1()
            .child(picture)
            .child(row(self, Group::Family, 0, cx));
        for group in Group::LISTS {
            let count = form::count(&self.family, group);
            let add = tool_with_id(
                &kit,
                ("creatures-add", group as usize),
                group.add(),
                "plus",
                false,
                false,
            )
            .h(px(22.))
            .tab_index(0)
            .on_click(cx.listener(move |this, _, _, cx| this.add(group, cx)));
            list = list.child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(px(26.))
                    .pl_2()
                    .mt_1()
                    .text_color(kit.c("textDim"))
                    .child(div().flex_1().child(format!("{} {count}", group.title())))
                    .child(add),
            );
            for at in 0..count {
                list = list.child(row(self, group, at, cx));
            }
        }
        list.list_scroll_y(window, cx)
    }

    // ── The family ──────────────────────────────────────────────────────

    fn field(&mut self, field: &Field, window: &mut Window, cx: &mut Context<Self>) -> Div {
        match &field.kind {
            Kind::Toggle => {
                let on = field.value == "true";
                let path = field.path.clone();
                let mark = self.mark(path.clone(), field.label.into(), on, cx, move |this, cx| {
                    this.put(&path, if on { "false" } else { "true" }, cx);
                });
                self.labeled(field.label, mark)
            }
            Kind::Choice(options) => {
                let (path, value) = (&field.path, &field.value);
                let combo = self.combo(path, field.label, value, options.clone(), window, cx);
                self.labeled(field.label, combo)
            }
            _ => {
                let (path, value) = (&field.path, &field.value);
                let input = self.input(path, field.label, value, field.empty, window, cx);
                self.labeled(field.label, input)
            }
        }
    }

    fn row(
        &mut self,
        row: &Row,
        key: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match row {
            Row::Head(text) => self.head(text.clone()).into_any_element(),
            Row::Field(field) => self.field(field, window, cx).into_any_element(),
            Row::Do(label, act) => {
                let act = act.clone();
                let run = move |this: &mut Self, cx: &mut Context<Self>| this.act(&act, cx);
                let button = self.button(("creatures-do", key), label, "plus", cx, run);
                div().flex().flex_none().child(button).into_any_element()
            }
            Row::Card(rows, cut) => {
                let mut inside = vec![];
                for (n, row) in rows.iter().enumerate() {
                    inside.push(self.row(row, key * 100 + n, window, cx));
                }
                let cut = cut.clone();
                let bin = tool_with_id(
                    &self.kit,
                    ("creatures-cut", key),
                    "Take it away",
                    "trash",
                    false,
                    false,
                )
                .h(px(22.))
                .tab_index(0)
                .on_click(cx.listener(move |this, _, _, cx| this.act(&cut, cx)));
                let inside = div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .children(inside);
                self.card(false)
                    .flex_row()
                    .child(inside)
                    .child(bin)
                    .into_any_element()
            }
        }
    }

    fn card(&self, lit: bool) -> Div {
        div()
            .flex()
            .flex_none()
            .flex_col()
            .gap_1()
            .p_1p5()
            .rounded(px(5.))
            .border_1()
            .border_color(self.kit.c(if lit { "accent" } else { "borderSoft" }))
    }

    fn details(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let (group, at) = self.pick;
        let mut out = vec![];
        for (key, row) in self.rows().iter().enumerate() {
            out.push(self.row(row, key, window, cx));
        }
        if group == Group::Family {
            out.extend(self.about(cx));
        } else {
            let gone = self.button("creatures-remove", "Remove", "trash", cx, Self::remove);
            out.push(
                div()
                    .flex()
                    .flex_none()
                    .pt_1()
                    .child(gone)
                    .into_any_element(),
            );
        }
        let title = div()
            .flex_none()
            .font_weight(FontWeight::SEMIBOLD)
            .child(form::title(&self.family, group, at));
        let id = match group {
            Group::Parts => self.family.recipe.parts.get(at).map(|p| p.id.clone()),
            Group::Genes => self.family.recipe.genes.get(at).map(|g| g.id.clone()),
            _ => None,
        };
        self.sheet("creatures-details")
            .list_scroll_y(window, cx)
            .child(title)
            .children(id.map(|id| self.line(format!("Its id is {id}"), "textDim")))
            .child(self.line(group.hint(), "textDim"))
            .children(out)
    }

    /// What a check says of the whole family, and what can be done with it.
    fn about(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let check = self.check.clone();
        let mut out = vec![self.head("What it comes to").into_any_element()];
        for (list, tone) in [("problems", "danger"), ("warnings", "warning")] {
            for message in check[list].as_array().into_iter().flatten() {
                out.push(self.line(text(message), tone).into_any_element());
            }
        }
        out.push(self.measured(&check["measures"]).into_any_element());
        out.extend(self.findings(&check["findings"]));
        let busy = self.waiting(|w| *w == Wait::Tried(None));
        let mut can = div().flex().flex_none().flex_wrap().gap_1().pt_1();
        if busy {
            can = can.child(self.line("Trying it on real physics", "textDim"));
        } else {
            can = can.child(self.button(
                "creatures-try",
                "Try it on real physics",
                "play",
                cx,
                |this, cx| {
                    this.try_out(None, cx);
                },
            ));
        }
        can = can
            .child(self.button(
                "creatures-place",
                "Put one in the scene",
                "plus",
                cx,
                |this, cx| {
                    this.place(None, cx);
                },
            ))
            .child(self.button(
                "creatures-gone",
                "Remove this family",
                "trash",
                cx,
                |this, cx| {
                    let args = json!({"id": this.open});
                    this.inputs.clear();
                    this.ask("remove_creature_family", args, None, cx);
                },
            ));
        out.push(can.into_any_element());
        out
    }

    fn measured(&self, measures: &Value) -> Div {
        self.line(super::form::measured(measures), "textDim")
    }

    fn findings(&self, findings: &Value) -> Vec<AnyElement> {
        let all = findings.as_array().into_iter().flatten();
        all.map(|finding| {
            let (glyph, tone) = match finding["is"].as_str() {
                Some("pass") => ("check", "accent"),
                Some("fail") => ("x", "danger"),
                _ => ("circle-help", "warning"),
            };
            let words = format!("{}: {}", text(&finding["what"]), text(&finding["why"]));
            div()
                .flex()
                .flex_none()
                .gap_1p5()
                .items_center()
                .child(frame::icon(&self.kit, glyph, 13., tone))
                .child(self.line(words, "text"))
                .into_any_element()
        })
        .collect()
    }

    // ── Variants ────────────────────────────────────────────────────────

    fn variants(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let mut out: Vec<AnyElement> = vec![];
        let intro = "Other bodies this recipe can make. Look at them, change them, try them and turn them down. The family stays as it is until you take one.";
        out.push(self.line(intro, "textDim").into_any_element());
        let wish = self.wish.clone();
        for (path, label, value, options) in [
            ("wish:how", "Look", &wish.how, Self::ways()),
            (
                "wish:prefer",
                "Best first by",
                &wish.prefer,
                Self::measures(Some("The first that fit")),
            ),
            (
                "wish:measure",
                "Keep within limits",
                &wish.measure,
                Self::measures(None),
            ),
        ] {
            let combo = self.combo(path, label, value, options, window, cx);
            out.push(self.labeled(label, combo).into_any_element());
        }
        for (path, label, value, empty) in [
            ("wish:least", "At least", wish.least.clone(), "No limit"),
            ("wish:most", "At most", wish.most.clone(), "No limit"),
            ("wish:count", "How many", wish.count.to_string(), ""),
            (
                "wish:seed",
                "Another try (number)",
                wish.seed.to_string(),
                "",
            ),
        ] {
            let input = self.input(path, label, &value, empty, window, cx);
            out.push(self.labeled(label, input).into_any_element());
        }
        let genes: Vec<(String, String, bool)> = (self.family.recipe.genes.iter())
            .map(|g| (g.id.clone(), g.title().to_string(), g.locked))
            .collect();
        out.push(self.head("Leave alone").into_any_element());
        let mut keep = div().flex().flex_none().flex_wrap().gap_2();
        for (id, title, locked) in genes {
            let on = locked || self.wish.keep.contains(&id);
            let label = SharedString::from(title);
            let mark = self.mark(
                format!("keep-{id}"),
                label.clone(),
                on,
                cx,
                move |this, cx| {
                    if locked {
                        return;
                    }
                    if on {
                        this.wish.keep.retain(|k| *k != id);
                    } else {
                        this.wish.keep.push(id.clone());
                    }
                    cx.notify();
                },
            );
            keep = keep.child(div().flex().items_center().gap_1().child(mark).child(label));
        }
        out.push(keep.into_any_element());
        out.push(if self.waiting(|w| *w == Wait::Offers) {
            self.line("Looking", "textDim").into_any_element()
        } else {
            let go = self.button(
                "creatures-propose",
                "Show me some",
                "wand",
                cx,
                Self::propose,
            );
            div().flex().flex_none().child(go).into_any_element()
        });
        if let Some(why) = &self.failed {
            out.push(self.line(why.clone(), "warning").into_any_element());
        }
        for (n, offer) in self.offers.clone().iter().enumerate() {
            out.push(self.offer(n, offer, window, cx).into_any_element());
        }
        self.sheet("creatures-variants-page")
            .list_scroll_y(window, cx)
            .children(out)
    }

    fn offer(
        &mut self,
        n: usize,
        offer: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let id = text(&offer["id"]);
        let open = self.editing.as_ref() == Some(&id);
        let shapes = Vec::<Outline>::deserialize(&offer["outlines"]).unwrap_or_default();
        let title = |gene: &str| {
            let found = self.family.recipe.genes.iter().find(|g| g.id == gene);
            found.map_or(gene.to_string(), |g| g.title().to_string())
        };
        let changes: Vec<String> = (offer["changes"].as_array().into_iter().flatten())
            .map(|c| format!("{} {} to {}", title(&text(&c[0])), c[1], c[2]))
            .collect();
        let edited = if offer["edited"] == true {
            " (changed by you)"
        } else {
            ""
        };
        let words = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap_1()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("Variant {}{edited}", n + 1)),
            )
            .child(self.line(changes.join(", "), "text"))
            .child(self.measured(&offer["measures"]))
            .children(self.findings(&offer["findings"]));
        let picture = div()
            .w(px(180.))
            .flex_none()
            .child(self.body_picture(shapes, 150.));
        let mut card = self
            .card(open)
            .child(div().flex().gap_2().child(picture).child(words));
        if open {
            let genes = self.family.recipe.genes.clone();
            for gene in genes.iter().filter(|g| !g.locked) {
                let value = offer["genes"][&gene.id]
                    .as_i64()
                    .unwrap_or(gene.value)
                    .to_string();
                let label = format!("{} ({} to {})", gene.title(), gene.least, gene.most);
                let input = self.input(
                    &format!("gene:{}", gene.id),
                    gene.title(),
                    &value,
                    "",
                    window,
                    cx,
                );
                card = card.child(self.labeled(label, input));
            }
        }
        let trying = Wait::Tried(Some(id.clone()));
        let fits = offer["fits"] == true;
        let act = |label: &'static str, glyph: &str, key: &'static str, run: Pressed| {
            self.button((key, n), label, glyph, cx, run)
        };
        let of = |id: &String| id.clone();
        let mut can = div().flex().flex_wrap().gap_1();
        if fits {
            let (one, two) = (of(&id), of(&id));
            can = can
                .child(act(
                    "Take it",
                    "check",
                    "creatures-take",
                    Box::new(move |this, cx| {
                        this.finish_fields(cx);
                        this.ask(
                            "adopt_creature_variant",
                            json!({"variant": one}),
                            Some(Wait::Taken),
                            cx,
                        );
                    }),
                ))
                .child(act(
                    "Make it a new family",
                    "git-branch",
                    "creatures-branch",
                    Box::new(move |this, cx| {
                        this.finish_fields(cx);
                        let name = format!("{} kin", this.family.title());
                        let args = json!({"variant": two, "name": name});
                        this.ask("adopt_creature_variant", args, Some(Wait::Taken), cx);
                    }),
                ));
        }
        let (edit, place, gone, tried) = (of(&id), of(&id), of(&id), of(&id));
        can = can.child(act(
            if open { "Done" } else { "Change its genes" },
            "pencil",
            "creatures-edit",
            Box::new(move |this, cx| {
                this.finish_fields(cx);
                this.inputs.retain(|path, _| !path.starts_with("gene:"));
                this.editing = (!open).then(|| edit.clone());
                cx.notify();
            }),
        ));
        can = if self.waiting(|w| *w == trying) {
            can.child(self.line("Trying it on real physics", "textDim"))
        } else {
            can.child(act(
                "Try it",
                "play",
                "creatures-try-one",
                Box::new(move |this, cx| {
                    this.try_out(Some(tried.clone()), cx);
                }),
            ))
        };
        can = can
            .child(act(
                "Put it in the scene",
                "plus",
                "creatures-place-one",
                Box::new(move |this, cx| {
                    this.place(Some(place.clone()), cx);
                }),
            ))
            .child(act(
                "Turn it down",
                "x",
                "creatures-reject",
                Box::new(move |this, cx| {
                    let wait = Some(Wait::Gone(gone.clone()));
                    this.ask(
                        "reject_creature_variant",
                        json!({"variant": gone}),
                        wait,
                        cx,
                    );
                }),
            ));
        card.child(can)
    }

    // ── While the game runs ─────────────────────────────────────────────

    fn alive(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut left: Vec<AnyElement> = vec![];
        if !self.running {
            let words =
                "Press Play to see who is alive, what they do and what became of their line.";
            return div().flex_1().p_2().child(self.line(words, "textDim"));
        }
        if self.lines.is_empty() {
            left.push(
                self.line("Waiting for the living world", "textDim")
                    .into_any_element(),
            );
        }
        for family in self.lines.clone() {
            let name = self.families.iter().find(|(id, _)| *id == family.id);
            let name = name.map_or(family.id.clone(), |(_, name)| name.clone());
            left.push(self.head(name).into_any_element());
            let mut words = format!(
                "{} alive of {} ever, generation {}",
                family.alive, family.ever, family.generation
            );
            if family.versions.len() > 1 {
                let each = family.versions.iter().enumerate();
                let each: Vec<String> = each
                    .map(|(n, many)| format!("{many} of version {}", n + 1))
                    .collect();
                words += &format!(", {}", each.join(", "));
            }
            if family.waiting > 0 {
                words += &format!(", {} waiting for a real body", family.waiting);
            }
            left.push(self.line(words, "textDim").into_any_element());
            for why in &family.plain {
                let words = format!("Shows plain shapes for {why}");
                left.push(self.line(words, "warning").into_any_element());
            }
            for (n, member) in family.members.iter().enumerate() {
                left.push(self.member(("creatures-one", n + 1000 * left.len()), member, cx));
            }
        }
        let list = div()
            .id("creatures-alive-list")
            .flex()
            .flex_col()
            .p_2()
            .gap_px()
            .children(left)
            .list_scroll_y(window, cx);
        let wide = self.width >= WIDE;
        let side = if wide {
            list.w(px(300.)).h_full().flex_none().border_r_1()
        } else {
            list.w_full().max_h(relative(0.45)).flex_none().border_b_1()
        };
        let body = self.one(window, cx);
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .when(!wide, |d| d.flex_col())
            .child(side.border_color(self.kit.c("borderSoft")))
            .child(body)
    }

    fn member(
        &self,
        key: impl Into<ElementId>,
        member: &blockloom_core::living::view::MemberLine,
        cx: &Context<Self>,
    ) -> AnyElement {
        let id = member.id.clone();
        let hover = self.kit.c("hover");
        let does = match (member.gone, member.mood.is_empty()) {
            (true, _) => "gone".to_string(),
            (_, true) => member.place.clone(),
            _ => member.mood.clone(),
        };
        let words = format!("{}, {}%, {does}", member.name, member.grown);
        div()
            .id(key)
            .role(Role::ListItem)
            .aria_label(words.clone())
            .tab_index(0)
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .h(px(24.))
            .px_1()
            .rounded(px(4.))
            .cursor_pointer()
            .when(self.whom == id, |d| d.bg(self.kit.c("selection")))
            .hover(move |d| d.bg(hover))
            .child(div().flex_1().min_w_0().truncate().child(words))
            .when(!member.trouble.is_empty(), |d| {
                d.child(
                    div()
                        .size(px(6.))
                        .flex_none()
                        .rounded_full()
                        .bg(self.kit.c("warning")),
                )
            })
            .on_click(cx.listener(move |this, _, _, cx| this.look_at(id.clone(), cx)))
            .into_any_element()
    }

    /// One creature up close: its body, genes and line.
    fn one(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let sheet = self.sheet("creatures-one-page").list_scroll_y(window, cx);
        let Some(body) = self.body.clone() else {
            return sheet.child(self.line("Pick one to see its body and its line", "textDim"));
        };
        let line = &body.line;
        let mut out: Vec<AnyElement> = vec![];
        out.push(
            self.body_picture(body.outlines.clone(), 190.)
                .into_any_element(),
        );
        let title = div()
            .font_weight(FontWeight::SEMIBOLD)
            .child(line.name.clone());
        out.push(title.into_any_element());
        let words = format!(
            "Generation {}, recipe version {}, {} percent grown, {} young, in {}",
            line.generation, line.version, line.grown, body.young, line.place
        );
        out.push(self.line(words, "text").into_any_element());
        let (words, tone) = match (line.gone, line.trouble.is_empty(), line.sound) {
            (true, ..) => (String::new(), "textDim"),
            (_, false, _) => (format!("Its body: {}", line.trouble), "warning"),
            (_, _, true) => ("Physics holds every part it should have".into(), "accent"),
            _ => (
                "Nobody is near, so it has no body on screen".into(),
                "textDim",
            ),
        };
        if !words.is_empty() {
            out.push(self.line(words, tone).into_any_element());
        }
        if !body.waits.is_empty() {
            out.push(
                self.line(format!("It waits for {}", body.waits), "warning")
                    .into_any_element(),
            );
        }
        out.push(self.head("Genes").into_any_element());
        for (gene, value, recipe) in &body.genes {
            let words = if value == recipe {
                format!("{gene} {value}")
            } else {
                format!("{gene} {value}, the recipe begins at {recipe}")
            };
            out.push(self.line(words, "text").into_any_element());
        }
        out.push(self.head("Parts").into_any_element());
        for part in &body.parts {
            let title = format!(
                "{} ({})",
                part.title,
                if part.path.is_empty() {
                    "first"
                } else {
                    &part.path
                }
            );
            let (words, tone) = match (part.number, part.trouble.is_empty(), part.lost) {
                (0, false, _) => (format!("{title}: {}", part.trouble), "warning"),
                (0, _, 0) => (format!("{title}: not grown yet"), "textDim"),
                (0, _, _) if part.left == 0 => (format!("{title}: lost for good"), "danger"),
                (0, _, _) => (format!("{title}: lost, may come back"), "warning"),
                (n, _, _) => (
                    format!(
                        "{title}: number {n}, health {} of {}",
                        part.health, part.most
                    ),
                    "text",
                ),
            };
            out.push(self.line(words, tone).into_any_element());
            if !part.plain.is_empty() {
                let words = format!("It shows its plain shape. {}", part.plain);
                out.push(self.line(words, "warning").into_any_element());
            }
        }
        for (label, kin) in [
            ("Parents", &body.parents),
            ("Young", &body.children),
            ("Its line, back to the first", &body.line_back),
        ] {
            if kin.is_empty() {
                continue;
            }
            out.push(self.head(label).into_any_element());
            for (n, one) in kin.iter().enumerate() {
                out.push(self.member((label, n), one, cx));
            }
        }
        sheet.children(out)
    }
}

impl Render for CreaturesPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bar = self.bar(window, cx);
        let wide = self.width >= WIDE;
        let page: AnyElement = if self.open.is_none() {
            let words = "Creatures are made-up animals and plants you design: a body that grows part by part, genes that are passed on with small changes, and a mind of a few moods. Pick a body to begin with under New family. A game without any runs none of this.";
            div()
                .flex_1()
                .p_2()
                .child(self.line(words, "textDim"))
                .into_any_element()
        } else {
            match self.page {
                Page::Family => {
                    let list = self.list(window, cx);
                    let side = if wide {
                        list.w(px(230.)).h_full().flex_none().border_r_1()
                    } else {
                        list.w_full().max_h(relative(0.45)).flex_none().border_b_1()
                    };
                    div()
                        .flex()
                        .flex_1()
                        .min_h_0()
                        .when(!wide, |d| d.flex_col())
                        .child(side.border_color(self.kit.c("borderSoft")))
                        .child(self.details(window, cx))
                        .into_any_element()
                }
                Page::Variants => self.variants(window, cx).into_any_element(),
                Page::Alive => self.alive(window, cx).into_any_element(),
            }
        };
        let note = (self.refused.clone().map(|why| (why, "danger")))
            .or_else(|| self.said.clone().map(|said| (said, "accent")));
        div()
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .size_full()
            .min_h_0()
            .text_size(px(12.))
            .text_color(self.kit.c("text"))
            .child(bar)
            .children(note.map(|(words, tone)| {
                div()
                    .flex_none()
                    .px_2()
                    .pt_1()
                    .child(self.line(words, tone))
            }))
            .child(page)
    }
}
