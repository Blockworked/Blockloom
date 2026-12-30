//! The running world, looked into: what is where, what is due, what can't
//! happen and why, and how it came to that.
use super::*;
use blockloom_core::living::view::{Line, PersonLine, PersonView, RegionView, TripLine};

/// `day 3, 07:30` when a day has hours to speak of, or the tick alone.
pub(super) fn when(tick: i64, day: i64) -> String {
    if day <= 1 {
        return format!("tick {tick}");
    }
    // Days count from 0, as rules and blocks see them.
    format!(
        "day {}, tick {}",
        tick.div_euclid(day),
        tick.rem_euclid(day)
    )
}

pub(super) fn count(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut out = String::from(if n < 0 { "-" } else { "" });
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

pub(super) fn goods(list: &[(String, i64)]) -> String {
    list.iter()
        .map(|(name, n)| format!("{} {name}", count(*n)))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Where a trip is, in a line.
pub(super) fn trip(line: &TripLine, now: i64) -> String {
    let what = match (line.who.as_str(), line.cargo.as_str()) {
        ("", cargo) => cargo.to_string(),
        (who, "") => who.to_string(),
        (who, cargo) => format!("{who} with {cargo}"),
    };
    let way = if line.back { "turned back to" } else { "to" };
    let left = match line.waits.as_str() {
        "" if line.arrives - now == 1 => "1 tick left".to_string(),
        "" => format!("{} ticks left", count((line.arrives - now).max(0))),
        waits => format!("waiting: {waits}"),
    };
    format!("{what} {way} {}, {left}", line.to)
}

impl LivingPanel {
    pub(super) fn live_bar(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let Some(report) = &self.report else {
            return vec![];
        };
        let all = &report.overview;
        let dim = self.kit.c("textDim");
        let mut out = vec![
            div()
                .min_w_0()
                .truncate()
                .text_color(dim)
                .child(when(all.tick, all.day_ticks))
                .into_any_element(),
        ];
        if all.behind > 0 {
            out.push(
                div()
                    .flex_none()
                    .px_1p5()
                    .rounded(px(4.))
                    .bg(self.kit.c("selection"))
                    .text_color(self.kit.c("warning"))
                    .child(format!("{} ticks behind", count(all.behind)))
                    .into_any_element(),
            );
        }
        if self.draft["materials"]["checkpoint_plugin"]
            .as_str()
            .is_some_and(|p| !p.is_empty())
        {
            out.push(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(dim)
                    .child("Stop Play to change the shared save slot")
                    .into_any_element(),
            );
            return out;
        }
        let (label, glyph) = if self.sure {
            ("Yes, start over", "triangle-alert")
        } else {
            ("Start over", "rotate-ccw")
        };
        out.push(
            self.button("living-restart", label, glyph, cx, |this, cx| {
                if this.sure {
                    cx.emit(Action::Restart);
                }
                this.sure = !this.sure;
                cx.notify();
            })
            .into_any_element(),
        );
        out
    }

    pub(super) fn live_trouble(&self) -> Option<String> {
        if self.running && self.material_draft {
            return Some("Play uses the saved world: stop and Apply to try your edits".into());
        }
        let report = self.report.as_ref()?;
        let all = &report.overview;
        [&all.trouble, &all.repaired]
            .into_iter()
            .chain(report.materials.as_ref().map(|m| &m.trouble))
            .find(|text| !text.is_empty())
            .cloned()
    }

    fn look_at(&mut self, look: Focus, cx: &mut Context<Self>) {
        self.look = look;
        self.tell(cx);
        cx.notify();
    }

    fn head(&self, text: impl Into<SharedString>) -> Div {
        div()
            .flex_none()
            .pt_1p5()
            .text_color(self.kit.c("textDim"))
            .child(text.into())
    }

    /// A row that shows something up close.
    fn pickable(
        &self,
        id: impl Into<ElementId>,
        picked: bool,
        look: Focus,
        label: impl Into<SharedString>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let hover = self.kit.c("hover");
        let label = label.into();
        div()
            .id(id)
            .role(Role::ListItem)
            .aria_label(label.clone())
            .tab_index(0)
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .min_h(px(22.))
            .px_2()
            .rounded(px(4.))
            .cursor_pointer()
            .when(picked, |d| d.bg(self.kit.c("selection")))
            .hover(move |d| d.bg(hover))
            .child(div().min_w_0().truncate().child(label))
            .on_click(cx.listener(move |this, _, _, cx| this.look_at(look.clone(), cx)))
    }

    fn person_row(&self, id: ElementId, who: &PersonLine, cx: &Context<Self>) -> Stateful<Div> {
        let look = Focus {
            region: String::new(),
            person: who.id.clone(),
        };
        let place = if who.gone { "gone" } else { &who.place };
        self.pickable(id, self.look == look, look, who.name.clone(), cx)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(self.kit.c("textDim"))
                    .child(place.to_string()),
            )
    }

    pub(super) fn live(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (AnyElement, AnyElement) {
        let empty = |text: &'static str| {
            div()
                .flex_1()
                .p_2()
                .text_color(self.kit.c("textDim"))
                .child(text)
                .into_any_element()
        };
        let Some(report) = &self.report else {
            let text = match (self.on(), self.running) {
                (false, _) => "Turn the living world on to have one.",
                (true, false) => "Press Play to look into it. It goes on from its last save.",
                (true, true) => "Waiting for the game.",
            };
            return (div().into_any_element(), empty(text));
        };
        let all = &report.overview;
        let mut list = div()
            .id("living-live-list")
            .flex()
            .flex_col()
            .p_1()
            .list_scroll_y(window, cx)
            .child(self.pickable(
                "living-all",
                self.look == Focus::default(),
                Focus::default(),
                "Everything",
                cx,
            ))
            .child(self.head(format!("Regions {}", all.regions.len())).pl_2());
        for (at, region) in all.regions.iter().enumerate() {
            let look = Focus {
                region: region.id.clone(),
                person: String::new(),
            };
            let picked = self.look == look;
            list = list.child(
                self.pickable(("living-region", at), picked, look, region.name.clone(), cx)
                    .child(div().flex_1())
                    .when(region.near, |d| {
                        d.child(frame::icon(&self.kit, "eye", 12., "textDim"))
                    })
                    .when(region.blocked > 0, |d| {
                        d.child(
                            div()
                                .size(px(6.))
                                .flex_none()
                                .rounded_full()
                                .bg(self.kit.c("warning")),
                        )
                    }),
            );
        }
        if !all.people.is_empty() {
            list = list.child(self.head(format!("People {}", all.people.len())).pl_2());
        }
        for (at, who) in all.people.iter().enumerate() {
            list = list.child(self.person_row(("living-person", at).into(), who, cx));
        }
        let day = all.day_ticks;
        let mut body = div()
            .id("living-live")
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .gap_0p5()
            .p_2()
            .list_scroll_y(window, cx);
        body = match (&report.region, &report.person) {
            (Some(region), _) => body.children(self.region(region, day, cx)),
            (_, Some(person)) => body.children(self.person(person, day, report.overview.tick)),
            _ => body.children(self.everything()),
        };
        (list.into_any_element(), body.into_any_element())
    }

    fn title(&self, text: impl Into<SharedString>) -> Div {
        div()
            .flex_none()
            .font_weight(FontWeight::SEMIBOLD)
            .child(text.into())
    }

    fn pair(&self, label: impl Into<SharedString>, text: impl Into<SharedString>) -> Div {
        div()
            .flex()
            .flex_none()
            .gap_2()
            .child(
                div()
                    .w(px(110.))
                    .flex_none()
                    .text_color(self.kit.c("textDim"))
                    .child(label.into()),
            )
            .child(div().flex_1().min_w_0().child(text.into()))
    }

    fn everything(&self) -> Vec<Div> {
        let Some(report) = &self.report else {
            return vec![];
        };
        let all = &report.overview;
        let mut out = vec![];
        if let Some(materials) = &report.materials {
            let title = format!("Finite materials at tick {}", materials.tick);
            out.push(
                div().flex_none().child(
                    self.title(title.clone())
                        .id("material-tick")
                        .role(Role::Label)
                        .aria_value(title),
                ),
            );
            for (at, (label, text)) in materials.rows.iter().enumerate() {
                out.push(
                    div().flex_none().child(
                        self.pair(label.clone(), text.clone())
                            .id(("material-reading", at))
                            .role(Role::Label)
                            .aria_value(format!("{label} {text}")),
                    ),
                );
            }
        }
        out.extend([
            self.title("Everything"),
            self.pair("Time", when(all.tick, all.day_ticks)),
            self.pair(
                "Still to do",
                match all.behind {
                    0 => "Nothing, it is up to date".to_string(),
                    n => format!("{} ticks", count(n)),
                },
            ),
        ]);
        if all.held > 0 {
            out.push(self.pair("Clock waited", format!("{} ticks", count(all.held))));
        }
        out.push(self.pair(
            "Events",
            format!(
                "{} done, {} waiting in {} KB",
                count(all.done as i64),
                count(all.waiting as i64),
                count(all.queue_bytes.div_ceil(1024) as i64)
            ),
        ));
        for region in &all.regions {
            out.push(self.pair(
                region.name.clone(),
                format!("{} people. {}", region.people, goods(&region.stock)),
            ));
        }
        if !all.trips.is_empty() {
            out.push(self.head("On the road"));
            out.extend(
                all.trips
                    .iter()
                    .map(|line| div().flex_none().child(trip(line, all.tick))),
            );
        }
        if !all.blocked.is_empty() {
            out.push(self.head("Can't happen now"));
        }
        for blocked in &all.blocked {
            let times = match blocked.times {
                0 | 1 => String::new(),
                n => format!(", {} times", count(n as i64)),
            };
            let tone = if blocked.fault { "danger" } else { "text" };
            out.push(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .child(div().text_color(self.kit.c(tone)).child(format!(
                        "{} in {}: {}",
                        blocked.what, blocked.region, blocked.why
                    )))
                    .child(div().text_color(self.kit.c("textDim")).child(format!(
                        "since {}{times}",
                        when(blocked.since, all.day_ticks)
                    ))),
            );
        }
        if !all.epochs.is_empty() {
            out.push(self.head("Time away and new rules"));
            out.extend(
                all.epochs
                    .iter()
                    .map(|(tick, text)| self.pair(when(*tick, all.day_ticks), text.clone())),
            );
        }
        out
    }

    fn history(&self, lines: &[Line], day: i64, placed: bool) -> Vec<Div> {
        let mut out = vec![];
        for line in lines {
            let mut by = line.by.clone();
            if placed && !line.region.is_empty() {
                by = format!("{by}, {}", line.region);
            }
            if !line.event.is_empty() {
                by = format!("{by}, event {}", line.event);
            }
            out.push(
                self.pair(when(line.tick, day), line.text.clone()).child(
                    div()
                        .flex_none()
                        .max_w(px(200.))
                        .truncate()
                        .text_color(self.kit.c("textDim"))
                        .child(by),
                ),
            );
        }
        out
    }

    fn region(&self, view: &RegionView, day: i64, cx: &Context<Self>) -> Vec<AnyElement> {
        let mut out: Vec<AnyElement> = vec![
            self.title(view.name.clone()).into_any_element(),
            self.pair("Id", view.id.clone()).into_any_element(),
            self.pair("Changes", count(view.revision as i64))
                .into_any_element(),
        ];
        out.push(self.head("Stock").into_any_element());
        for stock in &view.stock {
            let amount = match stock.room {
                Some(room) => format!("{} of {}", count(stock.amount), count(room)),
                None => count(stock.amount),
            };
            out.push(self.pair(stock.resource.clone(), amount).into_any_element());
        }
        for (field, value) in &view.fields {
            out.push(self.pair(field.clone(), value.clone()).into_any_element());
        }
        if !view.people.is_empty() {
            out.push(self.head("Here now").into_any_element());
        }
        for (at, who) in view.people.iter().enumerate() {
            out.push(
                self.person_row(("living-here", at).into(), who, cx)
                    .into_any_element(),
            );
        }
        out.push(self.head("Rules").into_any_element());
        for rule in &view.rules {
            let next = match rule.next {
                Some(next) => format!("next at {}", when(next, day)),
                None => format!("waits for {}", rule.waits_for),
            };
            let how = if rule.at_once {
                ", worked out at once"
            } else {
                ""
            };
            out.push(
                self.pair(rule.name.clone(), format!("{next}{how}"))
                    .into_any_element(),
            );
        }
        if !view.signals.is_empty() {
            out.push(self.head("On its way").into_any_element());
        }
        for (signal, tick, about) in &view.signals {
            let about = match about.as_str() {
                "" => String::new(),
                who => format!(", about {who}"),
            };
            out.push(
                self.pair(when(*tick, day), format!("{signal}{about}"))
                    .into_any_element(),
            );
        }
        out.push(self.head("History, newest first").into_any_element());
        for line in self.history(&view.history, day, false) {
            out.push(line.into_any_element());
        }
        if view.forgotten > 0 {
            out.push(
                self.head(format!("{} older entries were let go", view.forgotten))
                    .into_any_element(),
            );
        }
        out
    }

    fn person(&self, view: &PersonView, day: i64, now: i64) -> Vec<Div> {
        let who = &view.line;
        let mut out = vec![
            self.title(who.name.clone()),
            self.pair("Id", who.id.clone()),
            self.pair("Kind", who.kind.clone()),
            self.pair("Home", view.home.clone()),
            self.pair("Place", who.place.clone()),
            // Goes up with every move, so late work about an earlier stay
            // is turned down.
            self.pair("Moved", format!("{} times", count(view.owner as i64))),
            self.pair("Changes", count(view.revision as i64)),
        ];
        if view.born > 0 {
            out.push(self.pair("Since", when(view.born, day)));
        }
        if let Some(died) = view.died {
            out.push(self.pair("Gone", when(died, day)));
        }
        if let Some(line) = &view.trip {
            out.push(self.pair("Trip", trip(line, now)));
        }
        if !view.stock.is_empty() {
            out.push(self.pair("Has", goods(&view.stock)));
        }
        for (field, value) in &view.fields {
            out.push(self.pair(field.clone(), value.clone()));
        }
        if !view.relations.is_empty() {
            out.push(self.head("Relations"));
        }
        for (to, relation, value) in &view.relations {
            out.push(self.pair(to.clone(), format!("{relation} {value}")));
        }
        if !view.known.is_empty() {
            out.push(self.head("Knows"));
        }
        for (field, whose, value, tick) in &view.known {
            out.push(self.pair(
                format!("{field} of {whose}"),
                format!("{value}, heard {}", when(*tick, day)),
            ));
        }
        out.push(self.head("Life, newest first"));
        out.extend(self.history(&view.life, day, true));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::{TripLine, count, goods, trip, when};

    #[test]
    fn words_for_time_and_goods() {
        assert_eq!(when(50, 24), "day 2, tick 2");
        assert_eq!(when(50, 0), "tick 50");
        assert_eq!(count(-1234567), "-1,234,567");
        assert_eq!(count(999), "999");
        assert_eq!(
            goods(&[("grain".into(), 1200), ("tools".into(), 2)]),
            "1,200 grain, 2 tools"
        );
        let mut line = TripLine {
            to: "Brook".into(),
            who: "Tobin".into(),
            cargo: "20 grain".into(),
            left: 39,
            arrives: 50,
            ..Default::default()
        };
        assert_eq!(trip(&line, 49), "Tobin with 20 grain to Brook, 1 tick left");
        line.waits = "The route River road is closed".into();
        line.back = true;
        assert_eq!(
            trip(&line, 60),
            "Tobin with 20 grain turned back to Brook, waiting: The route River road is closed"
        );
    }
}
