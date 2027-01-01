//! The panel drawn: its bar, its lists, and what each page says.
use super::*;

pub(super) fn kinds() -> Options {
    [
        ("Height", "How high it is"),
        ("Turn", "How far it turns on its hinge"),
        ("Slide", "How far it slides"),
        ("Spring", "How far out it is on its spring"),
    ]
    .map(|(v, l)| (v.into(), l.into()))
    .into()
}

pub(super) fn bases() -> Options {
    [
        ("Unsaid", "Not said yet"),
        ("Own", "My own"),
        ("Allowed", "Somebody allowed it"),
        ("Synthetic", "Made up by a program"),
    ]
    .map(|(v, l)| (v.into(), l.into()))
    .into()
}

pub(super) fn roles() -> Options {
    [("Learn", "Learn from"), ("Check", "Keep to check with")]
        .map(|(v, l)| (v.into(), l.into()))
        .into()
}

/// Where a track came from, in words.
fn source(track: &Value) -> String {
    let made = &track["made"];
    match made["how"].as_str() {
        Some("Recorded") => format!(
            "Recorded from {} in {}, {} instants",
            text(&made["actor"]),
            text(&made["scene"]),
            track["samples"]
        ),
        Some("Brought") => format!(
            "From {}, {} instants",
            text(&made["file"]),
            track["samples"]
        ),
        Some("Filmed") => format!("Followed in a clip, {} instants", track["samples"]),
        _ => format!("Drawn by hand, {} points", track["samples"]),
    }
}

impl MotionsPanel {
    fn tab(
        &self,
        id: &'static str,
        label: &'static str,
        glyph: &str,
        page: Page,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let on = self.page == page;
        tool_with_id(&self.kit, id, label, glyph, on, self.width >= 480.)
            .tab_index(0)
            .on_click(cx.listener(move |this, _, _, cx| this.go(page, cx)))
    }

    fn bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let all = self.examples();
        let picker = (!all.is_empty()).then(|| {
            let open = self.open.clone().unwrap_or_default();
            self.combo("open", "Which example", &open, all, 170., window, cx)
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
            .child(self.tab("motions-example", "Example", "activity", Page::Example, cx))
            .child(self.tab("motions-match", "Match and apply", "wand", Page::Match, cx))
            .child(div().flex_1())
            .when(undo, |d| {
                d.child(
                    self.button("motions-undo", "Take back", "undo-2", cx, |this, cx| {
                        this.inputs.clear();
                        this.queue.clear();
                        this.ask_open("undo_motion", json!({}), Some(Wait::Change), cx);
                    }),
                )
            })
            .children(picker)
            .child(self.button("motions-new", "New example", "plus", cx, Self::create))
    }

    /// Begins an example for the selected actor, or the first that could
    /// have one.
    fn create(&mut self, cx: &mut Context<Self>) {
        self.finish_fields(cx);
        let own = self.props.iter().find(|p| p.0 == self.selected);
        let Some((actor, name)) = own.or(self.props.first()).cloned() else {
            self.refused = Some(
                "No actor of this scene is moved by physics: give one a Rigidbody first".into(),
            );
            cx.notify();
            return;
        };
        let args = json!({"name": format!("{name} motion"), "actor": actor});
        self.ask("create_motion", args, Some(Wait::Made), cx);
    }

    #[allow(clippy::too_many_arguments)]
    fn item(
        &self,
        id: impl Into<ElementId>,
        label: String,
        on: bool,
        dot: Option<&'static str>,
        dim: bool,
        cx: &Context<Self>,
        run: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let (kit, hover) = (&self.kit, self.kit.c("hover"));
        div()
            .id(id)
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
            .when(on, |d| d.bg(kit.c("selection")))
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
            .on_click(cx.listener(move |this, _, _, cx| run(this, cx)))
    }

    fn list(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let mut out: Vec<AnyElement> = vec![];
        if self.page == Page::Example {
            let bad = !self.read["allowed"].is_null() || !self.read["trouble"].is_null();
            let whole = self.item(
                "motions-whole",
                "The whole example".into(),
                self.trial.is_empty() && self.clip.is_empty(),
                bad.then_some("warning"),
                false,
                cx,
                |this, cx| {
                    this.finish_fields(cx);
                    this.trial.clear();
                    this.clip.clear();
                    this.inputs.clear();
                    cx.notify();
                },
            );
            out.push(whole.into_any_element());
            let trials = self.trials();
            out.push(
                self.head(format!("Trials {}", trials.len()))
                    .px_2()
                    .into_any_element(),
            );
            for (n, trial) in trials.iter().enumerate() {
                let id = text(&trial["id"]);
                let mut name = text(&trial["name"]);
                if trial["role"] == "Check" {
                    name += " (to check with)";
                }
                let trouble = self.read["trials"][&id]["case"]["trouble"].is_string();
                let own = id.clone();
                let item = self.item(
                    ("motions-trial", n),
                    name,
                    self.trial == id,
                    trouble.then_some("danger"),
                    trial["off"] == true,
                    cx,
                    move |this, cx| {
                        this.finish_fields(cx);
                        this.clip.clear();
                        this.trial.clone_from(&own);
                        this.inputs.clear();
                        this.graph.begin(cx);
                    },
                );
                out.push(item.into_any_element());
            }
            let clips = self.clips();
            if !clips.is_empty() {
                let head = self.head(format!("Clips {}", clips.len()));
                out.push(head.px_2().into_any_element());
            }
            for (n, clip) in clips.iter().enumerate() {
                let id = text(&clip["id"]);
                let own = &self.read["clips"][&id];
                let dot = if own["seen"].is_null() || own["stale"] == true {
                    Some("warning")
                } else {
                    clip["trial"]
                        .as_str()
                        .is_none_or(str::is_empty)
                        .then_some("danger")
                };
                let (on, name) = (self.clip == id, text(&clip["film"]["name"]));
                let item = self.item(
                    ("motions-clip", n),
                    name,
                    on,
                    dot,
                    false,
                    cx,
                    move |this, cx| {
                        this.take_clip(id.clone(), cx);
                    },
                );
                out.push(item.into_any_element());
            }
        } else {
            let all = self.found()["candidates"].as_array().cloned();
            for (n, one) in all.unwrap_or_default().iter().enumerate() {
                let id = text(&one["id"]);
                let held = one["learn"].as_array().into_iter().flatten();
                let good = held
                    .chain(one["check"].as_array().into_iter().flatten())
                    .all(passes);
                let own = id.clone();
                let item = self.item(
                    ("motions-candidate", n),
                    text(&one["name"]),
                    self.pick == id,
                    Some(if good { "accent" } else { "danger" }),
                    false,
                    cx,
                    move |this, cx| this.take(own.clone(), cx),
                );
                out.push(item.into_any_element());
            }
            if !self.tried.is_null() {
                let item = self.item(
                    "motions-tried",
                    "Your last try".into(),
                    self.pick == "tried",
                    Some(if self.tried["good"] == true {
                        "accent"
                    } else {
                        "danger"
                    }),
                    false,
                    cx,
                    |this, cx| this.take("tried".into(), cx),
                );
                out.push(item.into_any_element());
            }
            if out.is_empty() {
                let line = self.line("Nothing is matched yet.", "textDim");
                out.push(line.p_2().into_any_element());
            }
        }
        div()
            .id("motions-list")
            .flex()
            .flex_col()
            .size_full()
            .p_1()
            .list_scroll_y(window, cx)
            .children(out)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn row(
        &mut self,
        path: &str,
        label: &str,
        value: &str,
        empty: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let input = self.input(path, label, value, empty, 170., window, cx);
        self.labeled(label.to_string(), input).into_any_element()
    }

    // ── The example ─────────────────────────────────────────────────────

    fn whole(&mut self, out: &mut Vec<AnyElement>, window: &mut Window, cx: &mut Context<Self>) {
        let doc = self.read["document"].clone();
        if let Some(why) = self.read["trouble"].as_str() {
            out.push(self.line(format!("{why}."), "warning").into_any_element());
        }
        if let Some(why) = self.read["allowed"].as_str() {
            out.push(self.line(format!("{why}."), "warning").into_any_element());
        }
        let name = text(&doc["name"]);
        out.push(self.row("name", "Name", &name, "", window, cx));
        let (props, prop) = (self.props.clone(), text(&doc["prop"]["actor"]));
        let prop = self.combo("prop", "Prop", &prop, props, 170., window, cx);
        out.push(self.labeled("Prop", prop).into_any_element());
        if doc["trials"].as_array().is_none_or(Vec::is_empty) {
            let follows = text(&doc["follows"]);
            let kind = self.combo("follows", "It shows", &follows, kinds(), 170., window, cx);
            out.push(self.labeled("It shows", kind).into_any_element());
        }
        let unit = text(&self.read["unit"]);
        let near = match doc["near"].as_f64() {
            Some(_) => figure(&doc["near"]),
            None => String::new(),
        };
        let usual = format!("{} {unit}", figure(&self.read["near"]));
        out.push(self.row("near", "Off by at most", &near, &usual, window, cx));

        out.push(self.head("Show it how to move").into_any_element());
        let seconds = self.seconds.clone();
        out.push(self.row("seconds", "Seconds", &seconds, "4", window, cx));
        if self.waiting(|w| matches!(w, Wait::Trial | Wait::Clip)) || self.picking {
            out.push(self.line("Taking it in", "textDim").into_any_element());
        } else {
            let record = self.button(
                "motions-record",
                "Record the scene",
                "circle-dot",
                cx,
                |this, cx| this.record(json!({}), cx),
            );
            let bring = self.button("motions-files", "Add files", "folder-open", cx, Self::bring);
            let film = self.button("motions-film", "Add a clip", "video", cx, Self::bring_clip);
            out.push(
                div()
                    .flex()
                    .flex_none()
                    .flex_wrap()
                    .gap_1()
                    .child(record)
                    .child(bring)
                    .child(film)
                    .into_any_element(),
            );
        }
        out.push(
            self.line(
                "Record plays the scene from its start and keeps how the prop moved, whatever moved it: blocks, a cutscene or physics. Or draw it on the graph, or add a CSV with time, one of height, turn or out, and landed. A clip has to be from a camera that stood still: a video, a GIF, or one of a row of pictures.",
                "textDim",
            )
            .into_any_element(),
        );

        out.push(self.head("Whose it is").into_any_element());
        let basis = text(&doc["leave"]["basis"]);
        let basis = self.combo("basis", "Whose it is", &basis, bases(), 170., window, cx);
        out.push(self.labeled("It is", basis).into_any_element());
        let note = text(&doc["leave"]["note"]);
        out.push(self.row(
            "note",
            "Note",
            &note,
            "Who allowed it, for what",
            window,
            cx,
        ));
        let share = doc["leave"]["share"] == true;
        let mark = self.mark(
            "motions-share".into(),
            "Values from it may be in games others get",
            share,
            cx,
            move |this, cx| this.change(json!({"leave": {"share": !share}}), cx),
        );
        out.push(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap_2()
                .child(mark)
                .child("Values from it may be in games others get")
                .into_any_element(),
        );
        out.push(
            self.line(
                "What was seen stays in the project and is never in a game.",
                "textDim",
            )
            .into_any_element(),
        );
        out.push(self.head("Done with it").into_any_element());
        let label = if self.sure {
            "Press again: what was seen goes for good"
        } else {
            "Delete this example"
        };
        let gone = self.button("motions-delete", label, "trash", cx, |this, cx| {
            if std::mem::replace(&mut this.sure, true) {
                this.sure = false;
                this.ask_open("delete_motion", json!({}), Some(Wait::Change), cx);
            }
            cx.notify();
        });
        out.push(div().flex().flex_none().child(gone).into_any_element());
    }

    fn one_trial(
        &mut self,
        out: &mut Vec<AnyElement>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let trials = self.trials();
        let Some(trial) = trials.iter().find(|t| t["id"] == self.trial.as_str()) else {
            return;
        };
        let own = self.read["trials"][&self.trial].clone();
        if let Some(why) = own["case"]["trouble"].as_str() {
            out.push(self.line(format!("{why}."), "danger").into_any_element());
        }
        out.push(
            self.line(format!("{}.", source(&own["track"])), "textDim")
                .into_any_element(),
        );
        for note in own["case"]["notes"].as_array().into_iter().flatten() {
            out.push(
                self.line(format!("{}.", text(note)), "textDim")
                    .into_any_element(),
            );
        }
        if own["track"]["touches"]["known"] == "No" && self.read["document"]["follows"] == "Height"
        {
            out.push(
                self.line(
                    "Nobody wrote down when it landed, so that can't be checked.",
                    "warning",
                )
                .into_any_element(),
            );
        }
        let name = text(&trial["name"]);
        out.push(self.row("trial:name", "Name", &name, "", window, cx));
        let role = text(&trial["role"]);
        let role = self.combo("role", "It is for", &role, roles(), 170., window, cx);
        out.push(self.labeled("It is for", role).into_any_element());
        if trial["role"] == "Check" && trial["looked"].as_array().is_some_and(|l| !l.is_empty()) {
            out.push(
                self.line(
                    "A match was held against it already. If anything changes now, it can't surprise anybody any more.",
                    "textDim",
                )
                .into_any_element(),
            );
        }
        let off = trial["off"] == true;
        let mark = self.mark("motions-off".into(), "Use it", !off, cx, move |this, cx| {
            this.change_trial(|t| t["off"] = json!(!off), cx);
        });
        out.push(self.labeled("Use it", mark).into_any_element());

        out.push(self.head("How it was let go").into_any_element());
        let unit = text(&self.read["unit"]);
        let begins = format!("{} {unit}", figure(&own["case"]["start"]));
        let start = figure(&trial["start"]["at"]);
        out.push(self.row("trial:start", "From", &start, &begins, window, cx));
        let speed = figure(&trial["start"]["speed"]);
        let label = format!("Speed, {unit} a second");
        out.push(self.row("trial:speed", &label, &speed, "0", window, cx));
        let lift = figure(&trial["lift"]);
        out.push(self.row("trial:lift", "Add to all of it", &lift, "0", window, cx));

        out.push(self.head("A weight that hung on it").into_any_element());
        let mass = figure(&trial["load"]["mass"]);
        out.push(self.row("trial:mass", "Weight, kg", &mass, "None", window, cx));
        if !trial["load"].is_null() {
            let mut all = div().flex().w(px(176.)).gap_1();
            for (n, axis) in ["x", "y", "z"].into_iter().enumerate() {
                let value = figure(&trial["load"]["at"][n]);
                let path = format!("trial:{axis}");
                all = all.child(self.input(&path, axis, &value, "0", 54., window, cx));
            }
            out.push(self.labeled("Where on the prop", all).into_any_element());
        }
        let gone = self.button(
            "motions-trial-gone",
            "Take this trial out",
            "trash",
            cx,
            |this, cx| {
                let mut trials = this.trials();
                trials.retain(|t| t["id"] != this.trial.as_str());
                this.trial.clear();
                this.inputs.clear();
                this.change(json!({"trials": trials}), cx);
            },
        );
        out.push(
            div()
                .flex()
                .flex_none()
                .pt_2()
                .child(gone)
                .into_any_element(),
        );
    }

    // ── The match ───────────────────────────────────────────────────────

    /// What is looked for, and what somebody tries by hand.
    fn settings(&mut self, out: &mut Vec<AnyElement>, window: &mut Window, cx: &mut Context<Self>) {
        out.push(self.head("Settings to look for").into_any_element());
        let all = self.read["settings"].as_array().cloned();
        let cell = |width: f32, what: String| div().w(px(width)).flex_none().child(what);
        out.push(
            div()
                .flex()
                .flex_none()
                .gap_1()
                .text_color(self.kit.c("textDim"))
                .child(cell(22., String::new()))
                .child(cell(78., String::new()))
                .child(cell(52., "From".into()))
                .child(cell(52., "To".into()))
                .child(cell(52., "Now".into()))
                .child(cell(56., "Try".into()))
                .into_any_element(),
        );
        for setting in all.unwrap_or_default() {
            let key = text(&setting["quantity"]);
            let name = text(&setting["name"]);
            let on = setting["on"] == true;
            let flip = key.clone();
            let mark = self.mark(
                format!("motions-on-{key}"),
                format!("Look for {name}"),
                on,
                cx,
                move |this, cx| this.range(&flip, |r| r["on"] = json!(!on), cx),
            );
            let hand = match self.hand.get(&key) {
                Some(raw) => raw.clone(),
                None => figure(&setting["hand"]),
            };
            let (lo, hi) = (figure(&setting["lo"]), figure(&setting["hi"]));
            let from = self.input(
                &format!("lo:{key}"),
                &format!("{name} from"),
                &lo,
                "",
                52.,
                window,
                cx,
            );
            let to = self.input(
                &format!("hi:{key}"),
                &format!("{name} to"),
                &hi,
                "",
                52.,
                window,
                cx,
            );
            let now = figure(&setting["now"]);
            let own = self.input(
                &format!("hand:{key}"),
                &format!("Try {name}"),
                &hand,
                "",
                56.,
                window,
                cx,
            );
            out.push(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_1()
                    .child(div().w(px(22.)).flex_none().child(mark))
                    .child(div().w(px(78.)).flex_none().truncate().child(name))
                    .child(from)
                    .child(to)
                    .child(
                        div()
                            .w(px(52.))
                            .flex_none()
                            .truncate()
                            .text_color(self.kit.c("textDim"))
                            .child(now),
                    )
                    .child(own)
                    .into_any_element(),
            );
        }
        let mut buttons = div().flex().flex_none().flex_wrap().gap_1().pt_1();
        if self.matching() {
            buttons =
                buttons.child(
                    self.button("motions-stop", "Stop", "square", cx, |this, cx| {
                        this.ask("stop_motion_match", json!({}), None, cx);
                    }),
                );
        } else {
            buttons = buttons
                .child(self.button("motions-go", "Match", "wand", cx, |this, cx| {
                    this.start_match(false, cx);
                }))
                .child(self.button("motions-try", "Try by hand", "play", cx, Self::try_hand));
        }
        out.push(buttons.into_any_element());
        if self.matching() {
            let (plays, most) = (&self.progress["plays"], &self.progress["most"]);
            let mut line = match plays.as_u64() {
                Some(plays) => format!("Playing it in the game: {plays} of at most {most} ways"),
                None => "Playing it in the game".into(),
            };
            match self.progress["best"].as_f64() {
                Some(best) if best > 1. => {
                    line += &format!(". The nearest is off by {best:.1} times what passes");
                }
                Some(_) => line += ". One is near enough: seeing what else would be",
                None => {}
            }
            out.push(self.line(format!("{line}."), "textDim").into_any_element());
        } else if self.waiting(|w| matches!(w, Wait::Try(_))) {
            out.push(
                self.line("Playing your values", "textDim")
                    .into_any_element(),
            );
        }
    }

    /// How one way did in each trial.
    fn against(&self, held: &[Value], out: &mut Vec<AnyElement>) {
        let unit = text(&self.read["unit"]);
        for one in held {
            let trial = self.trials().into_iter().find(|t| t["id"] == one["trial"]);
            let name = trial.map_or_else(String::new, |t| text(&t["name"]));
            let kept = if one["held"] == true {
                ", which it never learned from"
            } else {
                ""
            };
            let mut line = if let Some(why) = one["trouble"].as_str() {
                format!("{name}: {why}")
            } else {
                format!(
                    "{name}{kept}: off by {} {unit} at most, at {} s",
                    short(&one["worst"]),
                    short(&one["when"]),
                )
            };
            match one["landings"]["is"].as_str() {
                Some("Same") => {
                    line += &match one["landings"]["landings"].as_u64() {
                        Some(0) | None => ", and hits nothing, as it should".to_string(),
                        Some(1) => ", and hits something once when it should".into(),
                        Some(n) => format!(", and hits something {n} times when it should"),
                    };
                }
                Some("Differs") => line += &format!(", and {}", text(&one["landings"]["why"])),
                Some("Unknown") => {
                    line += &format!(". {}", text(&one["landings"]["why"]));
                }
                _ => {}
            }
            let tone = if passes(one) { "text" } else { "danger" };
            out.push(self.line(format!("{line}."), tone).into_any_element());
            for more in table::beat(one, &unit) {
                let line = self.line(format!("{more}."), "textDim").pl_2();
                out.push(line.into_any_element());
            }
        }
    }

    fn result(&mut self, out: &mut Vec<AnyElement>, cx: &mut Context<Self>) {
        if self.pick == "tried" && !self.tried.is_null() {
            out.push(self.head("Your last try").into_any_element());
            let held = self.tried["learn"].as_array().cloned().unwrap_or_default();
            self.against(&held, out);
            let line = if self.tried["good"] == true {
                "It passes what it was tried on. Match to hold it against the trial kept to check with, and to put it in."
            } else {
                "Change a value and try again, or match. The trials kept to check with aren't shown here."
            };
            out.push(self.line(line, "textDim").into_any_element());
            return;
        }
        let found = self.found().clone();
        if found.is_null() {
            out.push(
                self.line(
                    "Set values under Try and play them, or match: what can be read off the trials is tried first, and more is searched for only where that isn't near enough. Nothing in the project changes.",
                    "textDim",
                )
                .into_any_element(),
            );
            return;
        }
        let old = found["old"] == true;
        if old {
            out.push(
                self.line(
                    "The scene or the example changed since this match. Match again to go by it.",
                    "warning",
                )
                .into_any_element(),
            );
        }
        let Some(one) = self.candidate(&self.pick).cloned() else {
            return;
        };
        out.push(self.head(text(&one["name"])).into_any_element());
        let settled = one["settled"] == true;
        out.push(
            self.line(
                format!("{}.", text(&one["says"])),
                if settled { "text" } else { "warning" },
            )
            .into_any_element(),
        );
        if self.pick == text(&found["pick"])
            && let Some(next) = found["next"].as_str().filter(|n| !n.is_empty())
        {
            out.push(self.line(format!("{next}."), "textDim").into_any_element());
        }
        for pair in one["said"].as_array().into_iter().flatten() {
            let key = one["recipe"].as_object().and_then(|r| {
                let all = self.read["settings"].as_array()?;
                let own = all.iter().find(|s| s["name"] == pair[0])?;
                let key = text(&own["quantity"]);
                r.contains_key(&key).then_some(key)
            });
            let known = key.map(|key| found["known"][&key].clone());
            let mut line = text(&pair[1]);
            let mut tone = "text";
            if let Some(known) = known.filter(|_| self.pick == text(&found["pick"])) {
                match known["is"].as_str() {
                    Some("Within") => {
                        line +=
                            &format!(", from {} to {}", short(&known["lo"]), short(&known["hi"]));
                    }
                    Some("Loose") => {
                        tone = "warning";
                        line += &format!(
                            ", but anything from {} to {} can pass",
                            short(&known["lo"]),
                            short(&known["hi"])
                        );
                    }
                    _ => {}
                }
            }
            let value = self.line(line, tone).flex_1().min_w_0();
            out.push(self.labeled(text(&pair[0]), value).into_any_element());
        }
        let held: Vec<Value> = ["learn", "check"]
            .iter()
            .flat_map(|k| one[k].as_array().cloned().unwrap_or_default())
            .collect();
        self.against(&held, out);
        self.compared(out, cx);
        self.pushed(out);
        if let Some(what) = found["ask"]["what"].as_str() {
            out.push(
                self.line(
                    format!(
                        "The least to record that would tell them apart: {}. {} s of it will do.",
                        lower(what),
                        short(&found["ask"]["seconds"])
                    ),
                    "text",
                )
                .into_any_element(),
            );
        }
        self.put_in(&one, old, settled, out, cx);
        let notes = found["notes"].as_array().cloned().unwrap_or_default();
        if !notes.is_empty() {
            out.push(self.head("To know").into_any_element());
        }
        for note in &notes {
            out.push(
                self.line(format!("{}.", text(note)), "textDim")
                    .into_any_element(),
            );
        }
        out.push(
            self.line(
                format!(
                    "Worked out at {} steps a second in this scene, in {} s, from {} ways it was played. Another step rate or floor needs another match.",
                    found["rate"], found["took"], found["plays"]
                ),
                "textDim",
            )
            .into_any_element(),
        );
    }

    /// What would change, and the ways to say yes or no.
    fn put_in(
        &mut self,
        one: &Value,
        old: bool,
        settled: bool,
        out: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) {
        let puts = self.plan["puts"].as_array().cloned().unwrap_or_default();
        out.push(self.head("What would change").into_any_element());
        if self.plan.is_null() && !old {
            out.push(self.line("Seeing", "textDim").into_any_element());
        } else if puts.is_empty() && !old {
            out.push(
                self.line("Nothing: the prop has these values.", "textDim")
                    .into_any_element(),
            );
        }
        for put in &puts {
            let show = |v: &Value| match v {
                Value::Null => "not set".to_string(),
                Value::Number(_) => short(v),
                Value::String(s) => s.clone(),
                other => figure(&other["mass"]),
            };
            let field = text(&put["field"]).replace(['.', '_'], " ");
            out.push(
                self.line(
                    format!(
                        "{} {field}: {} to {}",
                        text(&put["component"]),
                        show(&put["before"]),
                        show(&put["after"])
                    ),
                    "text",
                )
                .into_any_element(),
            );
        }
        let mut buttons = div().flex().flex_none().flex_wrap().gap_1().pt_1();
        if self.waiting(|w| *w == Wait::Apply) {
            buttons = buttons.child(self.line("Playing it once more from a saved copy", "textDim"));
        } else if self.running {
            buttons = buttons.child(self.line("Stop the game to put it in.", "textDim"));
        } else if !old && !puts.is_empty() && one["from"] != "Now" {
            buttons = buttons.child(if settled {
                self.button("motions-apply", "Apply", "check", cx, |this, cx| {
                    this.apply(false, cx);
                })
            } else {
                // It takes a second look, and it is written down as a choice.
                self.button(
                    "motions-mine",
                    "Apply as my own choice",
                    "hand",
                    cx,
                    |this, cx| this.apply(true, cx),
                )
            });
        }
        buttons = buttons.child(
            self.button("motions-reject", "Reject", "x", cx, |this, cx| {
                this.told = Some("Turned down. Nothing in the project changed.".into());
                this.ask_open("reject_motion", json!({}), Some(Wait::Change), cx);
            }),
        );
        if !self.matching() && self.candidate("fitted").is_none() {
            buttons = buttons.child(self.button(
                "motions-search",
                "Search anyway",
                "search",
                cx,
                |this, cx| this.start_match(true, cx),
            ));
        }
        out.push(buttons.into_any_element());
    }

    /// What is in the project from this example.
    fn applied(&mut self, out: &mut Vec<AnyElement>, cx: &mut Context<Self>) {
        let own = self.read["applied"].clone();
        if own.is_null() {
            return;
        }
        out.push(self.head("In the project").into_any_element());
        let (stands, of) = (own["stands"].as_u64(), own["of"].as_u64());
        let line = if stands == of {
            "Its values are in the project."
        } else if stands == Some(0) {
            "Its values were applied and have been changed or undone since."
        } else {
            "Some of its values were changed since they were applied."
        };
        out.push(self.line(line, "text").into_any_element());
        if own["chosen"] == true {
            out.push(
                self.line(
                    "They were somebody's own choice: the trials didn't settle them.",
                    "warning",
                )
                .into_any_element(),
            );
        }
        let mut buttons = div().flex().flex_none().flex_wrap().gap_1();
        if self.waiting(|w| matches!(w, Wait::Check(_))) {
            buttons = buttons.child(self.line("Playing it", "textDim"));
        } else {
            buttons = buttons.child(self.button(
                "motions-check",
                "Play it again",
                "play",
                cx,
                |this, cx| {
                    if let Some(open) = this.open.clone() {
                        this.ask_open("check_motion", json!({}), Some(Wait::Check(open)), cx);
                    }
                },
            ));
        }
        if !self.running && stands != Some(0) {
            buttons = buttons.child(self.button(
                "motions-back",
                "Put back what was there",
                "undo-2",
                cx,
                |this, cx| {
                    this.checked = Value::Null;
                    this.ask_open("take_back_motion", json!({}), Some(Wait::Back), cx);
                },
            ));
        }
        out.push(buttons.into_any_element());
        if !self.checked.is_null() {
            let held = self.checked["trials"].as_array().cloned();
            self.against(&held.unwrap_or_default(), out);
        }
    }

    fn details(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let mut out = vec![];
        match self.page {
            Page::Example if !self.clip.is_empty() => self.one_clip(&mut out, window, cx),
            Page::Example if self.trial.is_empty() => self.whole(&mut out, window, cx),
            Page::Example => self.one_trial(&mut out, window, cx),
            Page::Match => {
                self.applied(&mut out, cx);
                self.settings(&mut out, window, cx);
                self.result(&mut out, cx);
            }
        }
        div()
            .id("motions-details")
            .flex()
            .flex_col()
            .size_full()
            .gap_1()
            .p_2()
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
            .child(self.line("There is no example of motion in this project.", "text"))
            .child(self.line(
                "Show how something should bounce or swing: record it, draw it or bring it in. Its ordinary physics settings are then worked out by playing it in the real game, and you see how near they come before anything changes.",
                "textDim",
            ))
            .child(div().flex().child(self.button(
                "motions-first",
                "New example",
                "plus",
                cx,
                Self::create,
            )))
    }
}

pub(super) fn passes(one: &Value) -> bool {
    one["trouble"].is_null()
        && one["worst"].as_f64() <= one["near"].as_f64()
        && one["landings"]["is"] != "Differs"
}

/// A number with no more digits than anybody looks at.
pub(super) fn short(value: &Value) -> String {
    let Some(v) = value.as_f64() else {
        return String::new();
    };
    if v == 0. {
        return "0".into();
    }
    let by = 10f64.powf(2. - v.abs().log10().floor().max(-2.));
    format!("{}", (v * by).round() / by)
}

fn lower(what: &str) -> String {
    let mut all = what.chars();
    all.next().map_or_else(String::new, |first| {
        first.to_lowercase().collect::<String>() + all.as_str()
    })
}

impl Render for MotionsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let wide = self.width >= WIDE;
        let bar = self.bar(window, cx);
        let soft = self.kit.c("borderSoft");
        let body = if self.open.is_none() {
            self.nothing(cx).into_any_element()
        } else if self.read.is_null() {
            let line = self.line("Reading it", "textDim");
            div().flex_1().p_3().child(line).into_any_element()
        } else {
            let filmed = self.page == Page::Example && !self.clip.is_empty();
            let stage = if filmed {
                self.footage(window, cx)
            } else {
                self.stage(window, cx)
            };
            let (list, details) = (self.list(window, cx), self.details(window, cx));
            let list = div().flex_none().h_full().border_color(soft).child(list);
            let details = div().h_full().border_color(soft).child(details);
            if wide {
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(list.w(px(170.)).border_r_1())
                    .child(stage)
                    .child(details.w(px(360.)).flex_none().border_l_1())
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
                            .child(list.w(px(140.)).border_r_1())
                            .child(details.flex_1().min_w_0()),
                    )
                    .into_any_element()
            }
        };
        let refused = self.refused.clone();
        let refused = refused.map(|why| self.line(format!("{why}."), "danger").px_2().py_1());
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

#[cfg(test)]
mod tests {
    use super::{lower, short};
    use serde_json::{Value, json};

    #[test]
    fn numbers_are_short_enough_to_read() {
        assert_eq!(short(&json!(0.012_345)), "0.0123");
        assert_eq!(short(&json!(123.456)), "123");
        assert_eq!(short(&json!(0)), "0");
        assert_eq!(short(&Value::Null), "");
        assert_eq!(lower("Hang 1 kg"), "hang 1 kg");
    }
}
