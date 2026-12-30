//! The panel drawn: its bar, its lists, and what each page shows.
use super::*;

/// The locks a machine may use, by what a brief calls them.
const LOCKS: [(&str, &str); 6] = [
    ("lever", "A lever"),
    ("timer", "A button that times out"),
    ("order", "Buttons in order"),
    ("crate", "A crate on a plate"),
    ("charge", "Charge to pump up"),
    ("airlock", "One door at a time"),
];

impl MachinesPanel {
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
            if this.page == Page::Make && page != Page::Make {
                this.outline(None, cx);
            }
            (this.page, this.sorry) = (page, None);
            cx.notify();
        }))
    }

    fn bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let machines = self.machines();
        let picker = (!machines.is_empty()).then(|| {
            let open = self.open.clone().unwrap_or_default();
            self.combo("open", "Which machine", &open, machines, window, cx)
        });
        let soft = self.kit.c("borderSoft");
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .h(px(34.))
            .px_2()
            .border_b_1()
            .border_color(soft)
            .child(self.tab("machines-parts", "Parts", "cog", Page::Parts, cx))
            .child(self.tab("machines-make", "Work one out", "wand", Page::Make, cx))
            .child(self.tab("machines-check", "Check", "list-checks", Page::Check, cx))
            .child(self.tab("machines-live", "While playing", "activity", Page::Live, cx))
            .child(div().flex_1())
            .children(picker)
            .child(
                self.button("machines-new", "New machine", "plus", cx, |this, cx| {
                    this.finish_fields(cx);
                    this.ask("create_machine", json!({}), Some(Wait::Made), cx);
                }),
            )
    }

    /// The troubles of one part, wire or rule, or of the whole.
    fn troubles(&self, id: &str) -> Vec<(String, bool)> {
        let all = self.check["troubles"].as_array().into_iter().flatten();
        all.filter(|t| t["at"] == id)
            .map(|t| (text(&t["message"]), t["warning"] == true))
            .collect()
    }

    fn list(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let addable = self.addable();
        let adder = self.combo("add", "Add a part", "", addable, window, cx);
        let kit = self.kit.clone();
        let row = |this: &Self, group: Group, at: usize, cx: &Context<Self>| {
            let picked = this.pick == (group, at);
            let (hover, label) = (kit.c("hover"), form::title(&this.spec, group, at));
            let id = form::id_of(&this.spec, group, at);
            let fault = this
                .troubles(id)
                .into_iter()
                .map(|(_, warning)| !warning)
                .max();
            div()
                .id(("machines-item", group as usize * 100_000 + at))
                .role(Role::ListItem)
                .aria_label(label.clone())
                .tab_index(0)
                .flex()
                .flex_none()
                .items_center()
                .gap_1()
                .h(px(24.))
                .px_2()
                .rounded(px(4.))
                .cursor_pointer()
                .when(picked, |d| d.bg(kit.c("selection")))
                .hover(move |d| d.bg(hover))
                .child(div().flex_1().min_w_0().truncate().child(label))
                .children(fault.map(|fault| {
                    div()
                        .size(px(6.))
                        .flex_none()
                        .rounded_full()
                        .bg(kit.c(if fault { "danger" } else { "warning" }))
                }))
                .on_click(cx.listener(move |this, _, _, cx| this.pick(group, at, cx)))
        };
        let mut list = div()
            .id("machines-list")
            .flex()
            .flex_col()
            .p_1()
            .child(div().flex_none().p_1().child(adder))
            .child(row(self, Group::Machine, 0, cx));
        for group in Group::LISTS {
            let count = form::count(&self.spec, group);
            let add = match group {
                Group::Parts | Group::Wires => None,
                Group::Rules => Some("Add a rule"),
                Group::Places => Some("Add a place"),
                Group::Ways => Some("Add a way"),
                _ => Some("Add a crate"),
            };
            if count == 0 && add.is_none() {
                continue;
            }
            list = list.child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(px(26.))
                    .pl_2()
                    .mt_1()
                    .text_color(kit.c("textDim"))
                    .child(div().flex_1().child(match count {
                        0 => group.title().to_string(),
                        n => format!("{} {n}", group.title()),
                    }))
                    .children(add.map(|label| {
                        tool_with_id(
                            &kit,
                            ("machines-add", group as usize),
                            label,
                            "plus",
                            false,
                            false,
                        )
                        .h(px(22.))
                        .tab_index(0)
                        .on_click(cx.listener(move |this, _, _, cx| this.add(group, cx)))
                    })),
            );
            for at in 0..count {
                list = list.child(row(self, group, at, cx));
            }
        }
        list.list_scroll_y(window, cx)
    }

    fn row(
        &mut self,
        row: &Row,
        feeds: &mut usize,
        key: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match row {
            Row::Head(text) => self.head(text.clone()).into_any_element(),
            Row::Field(field) => self.field(field, window, cx).into_any_element(),
            Row::Feed {
                label,
                value,
                options,
                ..
            } => {
                let path = format!("feed:{feeds}");
                *feeds += 1;
                let combo = self.combo(&path, label, value, options.clone(), window, cx);
                self.labeled(label.clone().into(), combo).into_any_element()
            }
            Row::Do(label, act) => {
                let act = act.clone();
                div()
                    .flex()
                    .flex_none()
                    .child(
                        self.button(("machines-do", key), label, "plus", cx, move |this, cx| {
                            this.act(&act, cx)
                        }),
                    )
                    .into_any_element()
            }
            Row::Go(label, at) => {
                let (at, hover) = (*at, self.kit.c("hover"));
                div()
                    .id(("machines-go", key))
                    .role(Role::Button)
                    .aria_label(format!("Go to {label}"))
                    .tab_index(0)
                    .flex_none()
                    .px_1()
                    .py(px(2.))
                    .rounded(px(4.))
                    .cursor_pointer()
                    .hover(move |d| d.bg(hover))
                    .child(label.clone())
                    .on_click(cx.listener(move |this, _, _, cx| this.pick(Group::Parts, at, cx)))
                    .into_any_element()
            }
            Row::Card(rows, cut) => {
                let mut inside = vec![];
                for (n, row) in rows.iter().enumerate() {
                    inside.push(self.row(row, feeds, key * 100 + n, window, cx));
                }
                let cut = cut.clone();
                let bin = tool_with_id(
                    &self.kit,
                    ("machines-cut", key),
                    "Take it away",
                    "trash",
                    false,
                    false,
                )
                .h(px(22.))
                .tab_index(0)
                .on_click(cx.listener(move |this, _, _, cx| this.act(&cut, cx)));
                div()
                    .flex()
                    .flex_none()
                    .gap_1()
                    .p_1p5()
                    .rounded(px(5.))
                    .border_1()
                    .border_color(self.kit.c("borderSoft"))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .children(inside),
                    )
                    .child(bin)
                    .into_any_element()
            }
        }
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

    fn details(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let (group, at) = self.pick;
        let (mut out, mut feeds) = (vec![], 0);
        for (key, row) in self.rows().iter().enumerate() {
            out.push(self.row(row, &mut feeds, key, window, cx));
        }
        let title = form::title(&self.spec, group, at);
        let said = self.troubles(form::id_of(&self.spec, group, at));
        let said = said.into_iter().map(|(message, warning)| {
            self.line(message, if warning { "warning" } else { "danger" })
        });
        let bold = div()
            .flex_none()
            .font_weight(FontWeight::SEMIBOLD)
            .child(title);
        let sheet = self
            .sheet("machines-details")
            .list_scroll_y(window, cx)
            .child(bold)
            .when(!group.hint().is_empty(), |d| {
                d.child(self.line(group.hint(), "textDim"))
            })
            .children(said)
            .children(out);
        if group == Group::Machine {
            return sheet;
        }
        let mut last = div().flex().flex_none().flex_wrap().gap_1().pt_1();
        last = last.child(self.button("machines-remove", "Remove", "trash", cx, Self::remove));
        if group == Group::Parts && self.spec.parts.get(at).is_some_and(|p| !p.actor.is_empty()) {
            last = last.child(self.button(
                "machines-remove-actor",
                "Remove it and its actor",
                "trash",
                cx,
                move |this, cx| {
                    if let Some(part) = this.spec.parts.get(at) {
                        let args = json!({"part": part.id, "andActor": true});
                        this.inputs.clear();
                        this.ask_open("remove_machine_part", args, Some(Wait::Change), cx);
                    }
                },
            ));
        }
        sheet.child(last)
    }

    // ── Working one out ─────────────────────────────────────────────────

    fn make(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let mut out: Vec<AnyElement> = vec![
            self.line(
                "Pick two actors with a wall, a gap or a climb between them. Whole machines that get a player across are built, checked and played through on a copy, and shown in the scene before anything is added.",
                "textDim",
            )
            .into_any_element(),
        ];
        let count = self.wish.places.len();
        for n in 0..count {
            let label = match n {
                0 => "From",
                n if n + 1 == count => "To",
                _ => "By way of",
            };
            let (value, options) = (self.wish.places[n].clone(), self.places("Pick an actor"));
            let combo = self.combo(
                &format!("wish:place{n}"),
                label,
                &value,
                options,
                window,
                cx,
            );
            out.push(self.labeled(label.into(), combo).into_any_element());
        }
        let more = div()
            .flex()
            .flex_none()
            .gap_1()
            .when(count < 8, |d| {
                d.child(self.button(
                    "machines-place-more",
                    "One more place",
                    "plus",
                    cx,
                    |this, cx| {
                        this.wish.places.push(String::new());
                        cx.notify();
                    },
                ))
            })
            .when(count > 2, |d| {
                d.child(self.button(
                    "machines-place-less",
                    "One place fewer",
                    "minus",
                    cx,
                    |this, cx| {
                        this.wish.places.pop();
                        cx.notify();
                    },
                ))
            });
        out.push(more.into_any_element());
        out.push(
            self.head("Held shut by (none ticked is any)")
                .into_any_element(),
        );
        for (lock, label) in LOCKS {
            let on = self.wish.locks.contains(lock);
            let mark = self.mark(format!("lock-{lock}"), label, on, cx, move |this, cx| {
                if !this.wish.locks.remove(lock) {
                    this.wish.locks.insert(lock);
                }
                cx.notify();
            });
            out.push(self.labeled(label.into(), mark).into_any_element());
        }
        for (path, label, value) in [
            ("wish:steps", "Steps at least", self.wish.steps.to_string()),
            (
                "wish:seed",
                "Another try (number)",
                self.wish.seed.to_string(),
            ),
        ] {
            let input = self.input(path, label, &value, "", window, cx);
            out.push(self.labeled(label.into(), input).into_any_element());
        }
        let busy = self.waiting(|w| *w == Wait::Offers);
        out.push(if busy {
            self.line("Working them out", "textDim").into_any_element()
        } else {
            let go = self.button("machines-offer", "Work some out", "wand", cx, |this, cx| {
                this.finish_fields(cx);
                (this.sorry, this.offers) = (None, vec![]);
                let brief = json!({
                    "places": this.wish.places,
                    "locks": this.wish.locks,
                    "steps": this.wish.steps,
                    "seed": this.wish.seed,
                    "offers": 3,
                });
                this.ask(
                    "offer_machines",
                    json!({"brief": brief}),
                    Some(Wait::Offers),
                    cx,
                );
                cx.notify();
            });
            div().flex().flex_none().child(go).into_any_element()
        });
        out.extend(
            self.sorry
                .clone()
                .map(|why| self.line(why, "danger").into_any_element()),
        );
        for (n, offer) in self.offers.clone().iter().enumerate() {
            out.push(self.offer(n, offer, cx).into_any_element());
        }
        self.sheet("machines-make-page")
            .list_scroll_y(window, cx)
            .children(out)
    }

    fn offer(&self, n: usize, offer: &Value, cx: &Context<Self>) -> Div {
        let id = text(&offer["id"]);
        let shown = self.outlined.as_ref() == Some(&id);
        let seconds = offer["seconds"].as_f64().unwrap_or_default();
        let (look, take) = (id.clone(), id);
        let (label, glyph) = if shown {
            ("Hide it", "eye-off")
        } else {
            ("Show in the scene", "eye")
        };
        div()
            .flex()
            .flex_none()
            .flex_col()
            .gap_1()
            .p_1p5()
            .rounded(px(5.))
            .border_1()
            .border_color(self.kit.c(if shown { "accent" } else { "borderSoft" }))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(text(&offer["about"])),
            )
            .child(self.line(way(&offer["steps"]), "text"))
            .child(self.line(
                format!(
                    "About {seconds:.0} s. {} actors. Nobody can get stuck in it.",
                    offer["actors"]
                ),
                "textDim",
            ))
            .child(
                div()
                    .flex()
                    .gap_1()
                    .child(
                        self.button(("machines-show", n), label, glyph, cx, move |this, cx| {
                            let next = Some(look.clone()).filter(|_| !shown);
                            this.outline(next, cx);
                        }),
                    )
                    .child(self.button(
                        ("machines-take", n),
                        "Add to the scene",
                        "plus",
                        cx,
                        move |this, cx| {
                            let args = json!({"offer": take});
                            this.ask("take_machine_offer", args, Some(Wait::Made), cx);
                        },
                    )),
            )
    }

    // ── What a check says ───────────────────────────────────────────────

    fn checked(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let check = self.check.clone();
        let mut out: Vec<AnyElement> = vec![];
        let mut say = |line: Div| out.push(line.into_any_element());
        if check.is_null() {
            say(self.line("Looking through every state it can get into", "textDim"));
        } else {
            let steps = check["steps"].as_array().map_or(0, Vec::len);
            let seconds = check["seconds"].as_f64().unwrap_or_default();
            match check["through"].as_str() {
                Some("yes") => {
                    say(self.line(format!("It can be got through in {steps} steps, about {seconds:.0} s."), "text"));
                    say(self.line(way(&check["steps"]), "textDim"));
                }
                Some("no") => say(self.line("Nobody can get through it.", "danger")),
                _ if self.spec.goal.is_empty() => say(self.line(
                    "It has no goal, so there is nothing to get through. Set one under The whole machine.",
                    "textDim",
                )),
                _ => say(self.line("Nobody can say whether it can be got through.", "warning")),
            }
            match check["neverStuck"].as_str() {
                Some("yes") => say(self.line(
                    "Whatever a player does, they can still get through.",
                    "text",
                )),
                Some("no") => say(self.line(
                    format!("Stuck for good after: {}", way(&check["trap"])),
                    "warning",
                )),
                _ => {}
            }
            if let Some(states) = check["states"].as_u64().filter(|n| *n > 1) {
                let all = if check["complete"] == true {
                    "all of them"
                } else {
                    "not all of them"
                };
                say(self.line(format!("{states} states looked at, {all}."), "textDim"));
            }
        }
        for (n, trouble) in check["troubles"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            let tone = if trouble["warning"] == true {
                "warning"
            } else {
                "danger"
            };
            let to = form::find(&self.spec, trouble["at"].as_str().unwrap_or_default());
            let row = self
                .line(text(&trouble["message"]), tone)
                .id(("machines-trouble", n));
            out.push(match to {
                Some((group, at)) => row
                    .cursor_pointer()
                    .tab_index(0)
                    .on_click(cx.listener(move |this, _, _, cx| this.pick(group, at, cx)))
                    .into_any_element(),
                None => row.into_any_element(),
            });
        }
        let through = check["through"] == "yes";
        let bad = !check.is_null() && (check["ok"] != true || check["neverStuck"] == "no");
        let mut buttons = div().flex().flex_none().flex_wrap().gap_1().pt_1();
        if self.waiting(|w| matches!(w, Wait::Repairs | Wait::Try)) {
            buttons = buttons.child(self.line("Trying things out", "textDim"));
        } else {
            if bad && !self.spec.goal.is_empty() {
                buttons = buttons.child(self.button(
                    "machines-repair",
                    "Look for repairs",
                    "wrench",
                    cx,
                    |this, cx| {
                        this.sorry = None;
                        this.ask_open("repair_machine", json!({}), Some(Wait::Repairs), cx);
                        cx.notify();
                    },
                ));
            }
            if through {
                buttons = buttons.child(self.button(
                    "machines-try",
                    "Try it with real physics",
                    "play",
                    cx,
                    |this, cx| {
                        (this.sorry, this.tried) = (None, Value::Null);
                        this.ask_open("try_machine", json!({}), Some(Wait::Try), cx);
                        cx.notify();
                    },
                ));
            }
        }
        out.push(buttons.into_any_element());
        out.extend(
            self.sorry
                .clone()
                .map(|why| self.line(why, "danger").into_any_element()),
        );
        if let Some(repairs) = self.repairs.clone() {
            let head = match repairs.len() {
                0 => "It needs no repair",
                _ => "Any one of these puts it right",
            };
            out.push(self.head(head).into_any_element());
            for (n, repair) in repairs.iter().enumerate() {
                let use_it = self.button(
                    ("machines-use", n),
                    "Do this",
                    "wrench",
                    cx,
                    move |this, cx| {
                        let args = json!({"repair": n});
                        this.inputs.clear();
                        this.ask_open("use_machine_repair", args, Some(Wait::Change), cx);
                    },
                );
                let about = div().flex_1().min_w_0().child(text(&repair["about"]));
                let row = div().flex().flex_none().items_center().gap_2();
                out.push(row.child(about).child(use_it).into_any_element());
            }
        }
        if !self.tried.is_null() {
            let done = self.tried["through"] == true;
            let head = if done {
                let seconds = self.tried["seconds"].as_f64().unwrap_or_default();
                format!("Someone walked through it in {seconds:.0} s")
            } else {
                text(&self.tried["why"])
            };
            out.push(
                self.line(head, if done { "text" } else { "danger" })
                    .pt_1p5()
                    .into_any_element(),
            );
            for step in self.tried["steps"].as_array().into_iter().flatten() {
                let ok = step["ok"] == true;
                let seconds = step["seconds"].as_f64().unwrap_or_default();
                let line = format!("{}, {seconds:.1} s", text(&step["step"]));
                out.push(
                    self.line(line, if ok { "textDim" } else { "danger" })
                        .into_any_element(),
                );
            }
        }
        self.sheet("machines-check-page")
            .list_scroll_y(window, cx)
            .children(out)
    }

    // ── While the game runs ─────────────────────────────────────────────

    fn live(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let mut out: Vec<AnyElement> = vec![];
        match &self.report {
            None if self.running => out.push(
                self.line("Waiting for the game to say", "textDim")
                    .into_any_element(),
            ),
            None => out.push(
                self.line(
                    "Press Play, and each part's state and why it waits shows here.",
                    "textDim",
                )
                .into_any_element(),
            ),
            Some(report) => {
                if !report.view.trouble.is_empty() {
                    out.push(
                        self.line(format!("It doesn't run: {}", report.view.trouble), "danger")
                            .into_any_element(),
                    );
                }
                for part in &report.view.parts {
                    let state = if part.state.is_empty() {
                        "in place"
                    } else {
                        &part.state
                    };
                    let tone = match state {
                        "unknown" | "gone" | "stuck" => "warning",
                        _ => "text",
                    };
                    let row = div()
                        .flex()
                        .flex_none()
                        .gap_2()
                        .child(
                            div()
                                .w(px(150.))
                                .flex_none()
                                .truncate()
                                .child(part.title.clone()),
                        )
                        .child(self.line(state.to_string(), tone).w(px(80.)))
                        .child(self.line(part.why.clone(), "textDim").flex_1().min_w_0());
                    out.push(row.into_any_element());
                }
                if !report.log.is_empty() {
                    out.push(self.head("Lately").into_any_element());
                    let lines = report.log.iter().rev().take(20);
                    out.extend(
                        lines.map(|line| self.line(line.clone(), "textDim").into_any_element()),
                    );
                }
            }
        }
        self.sheet("machines-live-page")
            .list_scroll_y(window, cx)
            .children(out)
    }

    fn nothing(&self, cx: &Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .flex_1()
            .gap_2()
            .p_3()
            .child(self.line("There is no machine in this scene.", "text"))
            .child(self.line(
                "A machine joins doors, lifts, levers, plates and stores that are ordinary actors. Work one out between two places, or begin an empty one and add parts.",
                "textDim",
            ))
            .child(
                div()
                    .flex()
                    .gap_1()
                    .child(self.button("machines-first-make", "Work one out", "wand", cx, |this, cx| {
                        this.page = Page::Make;
                        cx.notify();
                    }))
                    .child(self.button("machines-first-new", "New machine", "plus", cx, |this, cx| {
                        this.ask("create_machine", json!({}), Some(Wait::Made), cx);
                    })),
            )
    }
}

/// A way through in one line.
fn way(steps: &Value) -> String {
    let steps = steps.as_array().into_iter().flatten();
    let line = steps.map(text).collect::<Vec<_>>().join(", ");
    let mut chars = line.chars();
    chars.next().map_or(String::new(), |c| {
        c.to_uppercase().collect::<String>() + chars.as_str()
    })
}

impl Render for MachinesPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let wide = self.width >= WIDE;
        let bar = self.bar(window, cx);
        let empty = self.open.is_none() && self.page != Page::Make;
        let body = match self.page {
            _ if empty => self.nothing(cx).into_any_element(),
            Page::Make => self.make(window, cx).into_any_element(),
            Page::Check => self.checked(window, cx).into_any_element(),
            Page::Live => self.live(window, cx).into_any_element(),
            Page::Parts => {
                let (list, details) = (self.list(window, cx), self.details(window, cx));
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
                            .when(wide, |d| d.w(px(250.)).flex_none().h_full().border_r_1())
                            .when(!wide, |d| d.h(px(190.)).flex_none().w_full().border_b_1())
                            .child(list),
                    )
                    .child(details)
                    .into_any_element()
            }
        };
        let refused = self.refused.clone();
        let refused = refused.map(|why| self.line(why, "danger").px_2().py_1());
        div()
            .track_focus(&self.focus)
            .size_full()
            .bg(self.kit.c("panel"))
            .text_size(px(12.))
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(bar)
            .children(refused)
            .child(body)
    }
}
