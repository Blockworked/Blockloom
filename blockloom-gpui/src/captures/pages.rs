//! The panel drawn: its bar, its lists, and what each page shows.
use super::*;

/// What becomes of a piece when it is put in the scene, in words, and
/// whether it can be made anew all the same.
const CHANGES: [(&str, &str, bool); 8] = [
    ("Added", "New", false),
    ("Updated", "Brought up to date", false),
    ("Merged", "Up to date but for what you changed", true),
    ("Same", "Stays the same", false),
    ("Deleted", "You deleted it, so it stays out", true),
    ("Removed", "Leaves the scene", false),
    ("Kept", "Left out, but you changed it, so it stays", false),
    ("Unseen", "Not seen this time, so it stays", false),
];

fn percent(value: &Value) -> f64 {
    value.as_f64().unwrap_or_default() * 100.
}

impl CapturesPanel {
    fn tab(
        &self,
        id: &'static str,
        label: &'static str,
        glyph: &str,
        page: Page,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let on = self.page == page;
        tool_with_id(&self.kit, id, label, glyph, on, self.width >= 620.)
            .tab_index(0)
            .on_click(cx.listener(move |this, _, _, cx| this.go(page, cx)))
    }

    fn bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let all = self.captures();
        let picker = (!all.is_empty()).then(|| {
            let open = self.open.clone().unwrap_or_default();
            self.combo("open", "Which capture", &open, all, 170., window, cx)
        });
        let undo = self.read["canUndo"] == true;
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .h(px(34.))
            .px_2()
            .border_b_1()
            .border_color(self.kit.c("borderSoft"))
            .child(self.tab(
                "captures-shots",
                "Photos and size",
                "camera",
                Page::Shots,
                cx,
            ))
            .child(self.tab("captures-pieces", "Pieces", "boxes", Page::Pieces, cx))
            .child(self.tab("captures-check", "Check", "list-checks", Page::Check, cx))
            .child(self.tab(
                "captures-adopt",
                "Put in the scene",
                "import",
                Page::Adopt,
                cx,
            ))
            .child(div().flex_1())
            .when(undo, |d| {
                d.child(
                    self.button("captures-undo", "Take back", "undo-2", cx, |this, cx| {
                        this.inputs.clear();
                        this.queue.clear();
                        this.ask_open("undo_capture", json!({}), Some(Wait::Change), cx);
                    }),
                )
            })
            .children(picker)
            .child(self.button("captures-new", "New capture", "plus", cx, Self::create))
    }

    fn create(&mut self, cx: &mut Context<Self>) {
        self.finish_fields(cx);
        let args = json!({"name": "Capture"});
        self.ask("create_capture", args, Some(Wait::Made), cx);
    }

    /// One line of a list.
    fn item(
        &self,
        key: usize,
        label: String,
        pick: Pick,
        dot: Option<&'static str>,
        dim: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let (kit, hover) = (&self.kit, self.kit.c("hover"));
        div()
            .id(("captures-item", key))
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
            .when(self.pick == pick, |d| d.bg(kit.c("selection")))
            .when(dim, |d| d.text_color(kit.c("textDim")))
            .hover(move |d| d.bg(hover))
            .child(div().flex_1().min_w_0().truncate().child(label))
            .children(dot.map(|tone| {
                div()
                    .size(px(6.))
                    .flex_none()
                    .rounded_full()
                    .bg(kit.c(tone))
            }))
            .on_click(cx.listener(move |this, _, _, cx| this.take(pick.clone(), true, cx)))
    }

    fn list(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let mut out: Vec<AnyElement> = vec![];
        let doc = &self.read["document"];
        let head = |text: String| self.head(text).px_2().into_any_element();
        if self.page == Page::Shots {
            let bad = !self.read["allowed"].is_null()
                || ["size", "up"]
                    .iter()
                    .any(|c| self.read["calibration"][c]["holds"] != true);
            let dot = bad.then_some("warning");
            out.push(
                self.item(0, "The whole capture".into(), Pick::Whole, dot, false, cx)
                    .into_any_element(),
            );
            let marks = doc["marks"].as_array().cloned().unwrap_or_default();
            if !marks.is_empty() {
                out.push(head(format!("Marks {}", marks.len())));
            }
            for (n, mark) in marks.iter().enumerate() {
                let few = mark["seen"].as_array().map_or(0, Vec::len) < 2;
                let name = form::title(&mark["name"], &mark["id"]);
                let pick = Pick::Mark(text(&mark["id"]));
                let dot = few.then_some("warning");
                out.push(
                    self.item(1000 + n, name, pick, dot, false, cx)
                        .into_any_element(),
                );
            }
            let shots = doc["shots"].as_array().cloned().unwrap_or_default();
            if !shots.is_empty() {
                out.push(head(format!("Shots {}", shots.len())));
            }
            for (n, shot) in shots.iter().enumerate() {
                let mut name = text(&shot["id"]);
                if shot["held"] == true {
                    name += " (to check with)";
                }
                let pick = Pick::Shot(text(&shot["id"]));
                let dot = shot["pose"].is_null().then_some("warning");
                let dim = shot["off"] == true;
                out.push(
                    self.item(2000 + n, name, pick, dot, dim, cx)
                        .into_any_element(),
                );
            }
            for scan in doc["scans"].as_array().into_iter().flatten() {
                out.push(
                    self.line(format!("Scan {}", text(&scan["id"])), "textDim")
                        .px_2()
                        .into_any_element(),
                );
            }
        } else {
            let pieces = self.report["pieces"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            for (n, piece) in pieces.iter().enumerate() {
                let name = form::title(&piece["name"], &piece["id"]);
                let dot = match piece["standing"].as_str() {
                    _ if piece["unsure"].is_array() => Some("danger"),
                    Some("Seen" | "Authored") => None,
                    _ => Some("warning"),
                };
                let dim = piece["skip"] == true;
                let pick = Pick::Piece(text(&piece["id"]));
                out.push(self.item(n, name, pick, dot, dim, cx).into_any_element());
            }
        }
        div()
            .id("captures-list")
            .flex()
            .flex_col()
            .size_full()
            .p_1()
            .list_scroll_y(window, cx)
            .children(out)
    }

    fn row(
        &mut self,
        key: usize,
        row: &Row,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match row {
            Row::Head(text) => self.head(text.clone()).into_any_element(),
            Row::Say(text) => self.line(text.clone(), "textDim").into_any_element(),
            Row::Warn(text) => self.line(text.clone(), "warning").into_any_element(),
            Row::Field(field) => {
                let control = self.field(field, 170., window, cx);
                self.labeled(field.label.into(), control).into_any_element()
            }
            Row::Numbers(label, fields) => {
                let wide = 170. / fields.len().min(3) as f32 - 3.;
                let mut all = div().flex().flex_wrap().w(px(176.)).gap_1();
                for field in fields {
                    all = all.child(self.field(field, wide, window, cx));
                }
                self.labeled((*label).into(), all).into_any_element()
            }
            Row::Do(label, change) => {
                let change = change.clone();
                let button = self.button(
                    ("captures-do", key),
                    label,
                    "pencil",
                    cx,
                    move |this, cx| {
                        this.finish_fields(cx);
                        this.inputs.clear();
                        this.change(change.clone(), cx);
                    },
                );
                div().flex().flex_none().child(button).into_any_element()
            }
        }
    }

    fn details(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let mut out = vec![];
        for (key, row) in self.rows().iter().enumerate() {
            out.push(self.row(key, row, window, cx));
        }
        match (self.page, self.pick.clone()) {
            (Page::Shots, Pick::Whole) => self.files(&mut out, window, cx),
            (_, Pick::Piece(id)) => {
                let like = self.likes();
                if !like.is_empty() {
                    let combo = self.combo("same", "Which piece it is", "", like, 170., window, cx);
                    out.insert(1, self.labeled("It is".into(), combo).into_any_element());
                }
                if let Some(actor) = self.made.get(&id).cloned() {
                    out.push(self.head("In the scene").into_any_element());
                    let (shown, used) = (actor.clone(), actor);
                    let show = self.button(
                        "captures-actor",
                        "Show its actor",
                        "eye",
                        cx,
                        move |this, cx| {
                            this.ask("select_actor", json!({"actorId": shown}), None, cx);
                        },
                    );
                    let machine = self.button(
                        "captures-machine",
                        "Use it in a machine",
                        "cog",
                        cx,
                        move |this, cx| {
                            this.use_in_machine(&used, cx);
                        },
                    );
                    out.push(
                        div()
                            .flex()
                            .flex_none()
                            .flex_wrap()
                            .gap_1()
                            .child(show)
                            .child(machine)
                            .into_any_element(),
                    );
                }
            }
            _ => {}
        }
        div()
            .id("captures-details")
            .flex()
            .flex_col()
            .size_full()
            .gap_1()
            .p_2()
            .list_scroll_y(window, cx)
            .children(out)
    }

    /// Makes a piece's actor part of the scene's first machine.
    fn use_in_machine(&mut self, actor: &str, cx: &mut Context<Self>) {
        match self.machine.clone() {
            Some(machine) => self.ask(
                "add_machine_part",
                json!({"actorId": machine, "actor": actor}),
                Some(Wait::Tell(
                    "It is a part now: say what it does under View, Machines",
                )),
                cx,
            ),
            None => {
                self.ask(
                    "create_machine",
                    json!({}),
                    Some(Wait::Tell(
                        "There was no machine, so one was begun: use it in that one now",
                    )),
                    cx,
                );
            }
        }
    }

    /// Bringing files in, and what they can't say themselves.
    fn files(&mut self, out: &mut Vec<AnyElement>, window: &mut Window, cx: &mut Context<Self>) {
        out.push(self.head("Bring more in").into_any_element());
        out.push(
            self.line(
                "Photos, 16-bit depth maps named like their photo with depth at the end, scans (PLY or OBJ), splats, and the camera list of the tool that placed them (COLMAP text or transforms.json).",
                "textDim",
            )
            .into_any_element(),
        );
        for (key, label, empty) in [
            ("focal", "Focal length", "In pixels, if no list says"),
            ("step", "One step is, metres", "0.001 for millimetres"),
            ("off", "Off by, a metre away", "0.004"),
        ] {
            let value = self.wish.get(key).cloned().unwrap_or_default();
            let input = self.input(
                &format!("wish:{key}"),
                label,
                &value,
                empty,
                170.,
                window,
                cx,
            );
            out.push(self.labeled(label.into(), input).into_any_element());
        }
        let busy = self.picking || self.waiting(|w| *w == Wait::Files);
        out.push(if busy {
            self.line("Bringing them in", "textDim").into_any_element()
        } else {
            let pick = self.button(
                "captures-files",
                "Pick files",
                "folder-open",
                cx,
                Self::bring,
            );
            div().flex().flex_none().child(pick).into_any_element()
        });
        out.push(self.head("Done with it").into_any_element());
        let label = if self.sure {
            "Press again: its photos and scans go for good"
        } else {
            "Delete this capture"
        };
        let gone = self.button("captures-delete", label, "trash", cx, |this, cx| {
            if std::mem::replace(&mut this.sure, true) {
                this.sure = false;
                this.ask_open("delete_capture", json!({}), Some(Wait::Change), cx);
            }
            cx.notify();
        });
        out.push(div().flex().flex_none().child(gone).into_any_element());
        out.push(
            self.line("What you put in the scene stays.", "textDim")
                .into_any_element(),
        );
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

    // ── What a check says ───────────────────────────────────────────────

    fn checked(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let check = self.check.clone();
        let mut out: Vec<AnyElement> = vec![];
        if check.is_null() {
            out.push(
                self.line("Holding it against the shots that were kept out", "textDim")
                    .into_any_element(),
            );
        }
        let held = check["held"].as_array().cloned().unwrap_or_default();
        if !held.is_empty() {
            out.push(
                self.head("Against shots nothing was made from")
                    .into_any_element(),
            );
        }
        for shot in &held {
            let measured = shot["spots"].as_u64().unwrap_or_default() > 0;
            let ok =
                !measured || percent(&shot["right"]) >= 75. && percent(&shot["false_solid"]) <= 5.;
            let mut line = if measured {
                format!(
                    "{}: {:.0} percent is where it should be, half of it within {:.0} mm, {:.1} percent is solid where it was empty",
                    text(&shot["id"]),
                    percent(&shot["right"]),
                    shot["half"].as_f64().unwrap_or_default() * 1000.,
                    percent(&shot["false_solid"]),
                ) + &match percent(&shot["word"]) {
                    word if word < 1. => String::new(),
                    word => format!(
                        ", and {word:.0} percent is your word, half of it within {:.0} mm",
                        shot["word_half"].as_f64().unwrap_or_default() * 1000.
                    ),
                }
            } else {
                format!("{}: no depth to compare with", text(&shot["id"]))
            };
            if let Some(color) = shot["color"].as_f64().filter(|c| *c > 0.) {
                let blank = shot["blank"].as_f64().unwrap_or_default();
                line += &format!(", colors {color:.0} dB (a plain color gets {blank:.0})");
            }
            out.push(
                self.line(line, if ok { "text" } else { "warning" })
                    .into_any_element(),
            );
        }
        let ways = check["passages"].as_array().cloned().unwrap_or_default();
        let clear = ways
            .iter()
            .filter(|p| p["way"]["Clear"].is_object())
            .count();
        if !ways.is_empty() {
            out.push(self.head("Ways through").into_any_element());
            let line = format!("A body gets through {clear} of {} openings", ways.len());
            out.push(self.line(line, "text").into_any_element());
        }
        let troubles = check["troubles"].as_array().cloned().unwrap_or_default();
        if !troubles.is_empty() {
            out.push(self.head("Look at these").into_any_element());
        } else if !held.is_empty() {
            out.push(self.line("Nothing stands out.", "text").into_any_element());
        }
        for trouble in &troubles {
            out.push(self.line(text(trouble), "warning").into_any_element());
        }
        if let Some(splats) = check["splats"].as_object() {
            let why = splats["why"].as_str();
            let line = why.unwrap_or("The splats look like the photos that were kept out. They are only to look at: nothing stops a body there and no game carries them.");
            out.push(self.head("Splats").into_any_element());
            out.push(
                self.line(
                    line.to_string(),
                    if why.is_some() { "warning" } else { "text" },
                )
                .into_any_element(),
            );
        }
        let mut buttons = div().flex().flex_none().flex_wrap().gap_1().pt_1();
        if self.waiting(|w| *w == Wait::Try) {
            buttons = buttons.child(self.line("Walking through it", "textDim"));
        } else if !self.made.is_empty() {
            buttons = buttons.child(self.button(
                "captures-try",
                "Walk through it with real physics",
                "play",
                cx,
                |this, cx| {
                    (this.refused, this.walks) = (None, Value::Null);
                    this.ask_open("try_capture", json!({}), Some(Wait::Try), cx);
                },
            ));
        }
        if self.read["document"]["land"] == true {
            buttons = buttons.child(self.button(
                "captures-land",
                "Save its ground for a world graph",
                "mountain",
                cx,
                |this, cx| {
                    let told = Wait::Tell(
                        "Open it as a reference in a world graph, which can be matched to it:",
                    );
                    this.ask_open("capture_land_reference", json!({}), Some(told), cx);
                },
            ));
        }
        out.push(buttons.into_any_element());
        for walk in self.walks.as_array().into_iter().flatten() {
            let ok = walk["through"] == true;
            let line = match ok {
                true => format!(
                    "{}: walked through in {:.0} s",
                    text(&walk["name"]),
                    walk["seconds"].as_f64().unwrap_or_default()
                ),
                false => format!("{}: {}", text(&walk["name"]), text(&walk["why"])),
            };
            out.push(
                self.line(line, if ok { "text" } else { "danger" })
                    .into_any_element(),
            );
        }
        self.sheet("captures-check-page")
            .list_scroll_y(window, cx)
            .children(out)
    }

    // ── Putting it in the scene ─────────────────────────────────────────

    fn adopt(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let mut out: Vec<AnyElement> = vec![];
        let plan = self.plan.clone();
        if plan.is_null() {
            out.push(
                self.line("Seeing what would change", "textDim")
                    .into_any_element(),
            );
        }
        if plan["lines"].is_array() {
            let already = !self.made.is_empty();
            out.push(
                self.line(
                    "Each piece becomes an ordinary actor with its own model, Material and collider. What you changed or deleted in the scene stays that way.",
                    "textDim",
                )
                .into_any_element(),
            );
            if self.read["document"]["leave"]["share"] != true {
                out.push(
                    self.line(
                        "It isn't marked as allowed in shared games, so a build that has it is refused.",
                        "warning",
                    )
                    .into_any_element(),
                );
            }
            out.push(
                self.line(format!("{}.", text(&plan["summary"])), "text")
                    .into_any_element(),
            );
            let go = if plan["changes"] == true && !self.running {
                let label = if already {
                    "Bring the scene up to date"
                } else {
                    "Put it in the scene"
                };
                self.button("captures-put", label, "import", cx, |this, cx| {
                    let args = json!({"revision": this.read["revision"], "again": this.again});
                    this.ask_open("adopt_capture", args, Some(Wait::Adopt), cx);
                })
                .into_any_element()
            } else if self.running {
                self.line("Stop the game to put it in the scene.", "textDim")
                    .into_any_element()
            } else {
                self.line("The scene has all of it.", "text")
                    .into_any_element()
            };
            out.push(div().flex().flex_none().child(go).into_any_element());
        }
        for (n, line) in plan["lines"].as_array().into_iter().flatten().enumerate() {
            let key = text(&line["key"]);
            let change = CHANGES.iter().find(|c| line["change"] == c.0);
            let (said, anew) = change.map_or(("", false), |c| (c.1, c.2));
            let on = self.again.contains(&key);
            let mark = (anew || on).then(|| {
                let flip = key.clone();
                self.mark(
                    format!("again-{key}"),
                    "Make it anew",
                    on,
                    cx,
                    move |this, cx| {
                        if !this.again.remove(&flip) {
                            this.again.insert(flip.clone());
                        }
                        this.plan = Value::Null;
                        this.follow(cx);
                    },
                )
            });
            let yours = line["yours"].as_array().into_iter().flatten();
            let yours: Vec<String> = yours.map(text).collect();
            let said = match yours.is_empty() {
                true => said.to_string(),
                false => format!("{said}: {}", yours.join(", ")),
            };
            out.push(
                div()
                    .id(("captures-line", n))
                    .flex()
                    .flex_none()
                    .items_center()
                    .min_h(px(22.))
                    .gap_2()
                    .child(
                        div()
                            .w(px(150.))
                            .flex_none()
                            .truncate()
                            .child(text(&line["name"])),
                    )
                    .child(self.line(said, "textDim").flex_1().min_w_0())
                    .children(mark.map(|m| {
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap_1()
                            .child("Anew")
                            .child(m)
                    }))
                    .into_any_element(),
            );
        }
        self.sheet("captures-adopt-page")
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
            .child(self.line("There is no capture in this project.", "text"))
            .child(self.line(
                "A capture is a place you photographed or scanned, or were allowed to use. It is worked out into walls, ground and things that you put right, name and put in the scene as ordinary actors. The photos stay in the project and are never in a game.",
                "textDim",
            ))
            .child(div().flex().child(self.button(
                "captures-first",
                "New capture",
                "plus",
                cx,
                Self::create,
            )))
    }

    /// In place of a page, when nothing is worked out yet.
    fn unready(&self, cx: &Context<Self>) -> Option<Div> {
        if self.page == Page::Shots || self.fresh() {
            return None;
        }
        let sheet = div().flex().flex_col().flex_1().gap_2().p_3();
        if self.read.is_null() || self.waiting(|w| matches!(w, Wait::Work(_))) {
            let line =
                "Working it out. This can take a minute, and you can go on with other things.";
            return Some(sheet.child(self.line(line, "textDim")));
        }
        let calibration = &self.read["calibration"];
        let why = std::iter::once(&self.read["allowed"])
            .chain(
                ["size", "up"]
                    .iter()
                    .map(|c| &calibration[c])
                    .filter(|c| c["holds"] != true)
                    .map(|c| &c["why"]),
            )
            .find_map(Value::as_str);
        if self.read["document"]["shots"]
            .as_array()
            .is_none_or(Vec::is_empty)
            && self.read["document"]["scans"]
                .as_array()
                .is_none_or(Vec::is_empty)
        {
            let line = "It has no photos or scans yet: bring some in under Photos and size.";
            return Some(sheet.child(self.line(line, "textDim")));
        }
        let line = if self.report.is_null() {
            "It isn't worked out yet. Doing so changes nothing in the scene."
        } else {
            "What it is made from changed since it was worked out."
        };
        Some(sheet.child(self.line(line, "text")).child(match why {
            Some(why) => self.line(why.to_string(), "warning"),
            None => div().flex().child(self.button(
                "captures-work",
                "Work it out",
                "wand",
                cx,
                Self::work,
            )),
        }))
    }
}

impl Render for CapturesPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let wide = self.width >= WIDE;
        let bar = self.bar(window, cx);
        let soft = self.kit.c("borderSoft");
        let body = if self.open.is_none() {
            self.nothing(cx).into_any_element()
        } else if let Some(unready) = self.unready(cx) {
            unready.into_any_element()
        } else {
            match self.page {
                Page::Check => self.checked(window, cx).into_any_element(),
                Page::Adopt => self.adopt(window, cx).into_any_element(),
                Page::Shots | Page::Pieces => {
                    let stage = self.stage(window, cx);
                    let (list, details) = (self.list(window, cx), self.details(window, cx));
                    let list = div().flex_none().h_full().border_color(soft).child(list);
                    let details = div().h_full().border_color(soft).child(details);
                    if wide {
                        div()
                            .flex()
                            .flex_1()
                            .min_h_0()
                            .child(list.w(px(200.)).border_r_1())
                            .child(stage)
                            .child(details.w(px(330.)).flex_none().border_l_1())
                            .into_any_element()
                    } else {
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h_0()
                            .child(stage)
                            .child(
                                div()
                                    .flex()
                                    .flex_1()
                                    .min_h_0()
                                    .border_t_1()
                                    .border_color(soft)
                                    .child(list.w(px(150.)).border_r_1())
                                    .child(details.flex_1().min_w_0()),
                            )
                            .into_any_element()
                    }
                }
            }
        };
        let refused = self.refused.clone();
        let refused = refused.map(|why| self.line(why, "danger").px_2().py_1());
        let told = self.told.clone();
        let told = told.map(|what| self.line(what, "text").px_2().py_1());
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
            .children(told)
            .child(body)
    }
}
