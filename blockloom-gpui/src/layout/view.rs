use super::{
    Close, Page, Panel, Request, Review,
    diagram::description,
    fields::Key::*,
    frame,
    rooms::{DIRECTIONS, Edit, Rooms, style_label},
};
use blockloom_core::layout::{Spec, Status, Style};
use blockstitch_gpui::list_scroll::{ListScroll, reveal_item};
use gpui::{prelude::*, *};

fn row() -> Div {
    div().flex().flex_wrap().gap_2().items_center()
}

fn title(text: impl Into<SharedString>) -> Div {
    div().font_weight(FontWeight::SEMIBOLD).child(text.into())
}

// Each row scopes one text ID for the platform accessibility tree.
fn line(text: impl Into<SharedString>) -> Div {
    div().child(gpui::Text::new("detail".into(), text.into()))
}

fn fact(label: &'static str, value: impl Into<SharedString>) -> Stateful<Div> {
    let value = value.into();
    row()
        .id(label)
        .role(Role::Label)
        .aria_value(format!("{label} {value}"))
        .child(title(label))
        .child(value)
}

fn names(list: &[String]) -> String {
    if list.is_empty() {
        "None".into()
    } else {
        list.join(", ")
    }
}

fn count(n: usize, noun: &str) -> String {
    format!("{n} {noun}{}", if n == 1 { "" } else { "s" })
}

impl Panel {
    fn caption(&self, text: impl Into<SharedString>) -> Div {
        line(text)
            .whitespace_normal()
            .text_size(px(12.))
            .text_color(self.kit.c("textDim"))
    }

    fn section(&self, text: &'static str) -> Div {
        line(text)
            .font_weight(FontWeight::SEMIBOLD)
            .border_t_1()
            .border_color(self.kit.c("borderSoft"))
            .pt_2()
    }

    fn choice(
        &self,
        id: impl Into<SharedString>,
        label: &'static str,
        selected: bool,
        enabled: bool,
    ) -> Stateful<Div> {
        frame::action_button(&self.kit, id, label, false, enabled)
            .h(px(31.))
            .px_2()
            .aria_toggled(if selected {
                Toggled::True
            } else {
                Toggled::False
            })
            .when(selected, |b| {
                b.bg(self.kit.c("selection"))
                    .border_color(self.kit.c("accent"))
                    .child(frame::icon(&self.kit, "check", 14., "text"))
            })
    }

    fn setting(
        &self,
        label: &'static str,
        selected: bool,
        set: fn(&mut Spec),
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        self.choice(label, label, selected, true)
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(rooms) = this.rooms.as_mut() {
                    set(&mut rooms.spec);
                    this.invalidate(cx);
                }
            }))
    }

    fn rules(&self, rooms: &Rooms, cx: &Context<Self>) -> Vec<Div> {
        let s = &rooms.spec;
        let fresh = !self.existing();
        let fields = row()
            .items_start()
            .child(self.fields.show(Name))
            .child(self.fields.show(Required))
            .child(self.fields.show(Seed))
            .child(self.fields.show(Budget));
        let summary = format!(
            "{} rooms, {}, {}. The search limit counts decisions.",
            s.rooms.len(),
            count(s.pickups.len(), "flower"),
            count(s.links.iter().filter(|l| l.gate).count(), "gate")
        );
        let mut rows = vec![
            if fresh {
                let district = s.id == "district";
                row()
                    .children(
                        [("4-room garden", !district), ("12-room district", district)].map(
                            |(label, active)| {
                                self.choice(label, label, active, true)
                                    .when(!active, |button| {
                                        button.on_click(cx.listener(|this, _, window, cx| {
                                            this.switch_draft(window, cx)
                                        }))
                                    })
                            },
                        ),
                    )
                    .child(self.caption("Collect flowers, open gates and ring the bell."))
            } else {
                line("Try a new layout in a separate project. Your open project stays unchanged.")
            },
            fields,
            self.caption(summary),
            self.section("Layout rules"),
            row()
                .child(fact("Start", s.start.clone()))
                .child(fact("Goal", s.exit.clone()))
                .child(fact("Flowers", names(&s.pickups))),
            row()
                .child(fact(
                    "Locked until you collect enough flowers",
                    names(&s.protected),
                ))
                .child(fact("Skippable", names(&s.optional))),
        ];
        let placement = if fresh {
            "Leave off to keep your exact positions.".to_owned()
        } else {
            format!(
                "Saved game needs {}. Keeps connections, pickups and pinned openings.",
                count(s.required as usize, "flower")
            )
        };
        rows.push(
            row()
                .child(self.setting(
                    "Arrange unpinned rooms",
                    s.arrange,
                    |s| s.arrange = !s.arrange,
                    cx,
                ))
                .child(self.caption(placement)),
        );
        rows.push(
            row()
                .pt_2()
                .border_t_1()
                .border_color(self.kit.c("borderSoft"))
                .child(
                    self.choice("intent", "Creator intent", s.intent.is_some(), true)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(rooms) = &mut this.rooms {
                                rooms.toggle_intent();
                                this.invalidate(cx);
                            }
                        })),
                )
                .child(self.caption("Optional requirements and preferences for this game.")),
        );
        if let Some(intent) = &s.intent {
            rows.push(
                row()
                    .child(fact("Required", format!("{} player", intent.target)))
                    .child(self.setting(
                        "Keyboard",
                        intent.keyboard,
                        |s| {
                            if let Some(i) = s.intent.as_mut() {
                                i.keyboard = !i.keyboard;
                            }
                        },
                        cx,
                    ))
                    .child(self.setting(
                        "Text cues",
                        intent.text_cues,
                        |s| {
                            if let Some(i) = s.intent.as_mut() {
                                i.text_cues = !i.text_cues;
                            }
                        },
                        cx,
                    ))
                    .child(self.setting(
                        "Terrain limit",
                        intent.site.is_some(),
                        |s| {
                            if let Some(i) = s.intent.as_mut() {
                                i.site = i.site.is_none().then(Default::default);
                            }
                        },
                        cx,
                    ))
                    .child(self.caption(
                        "Show these checks in Review. Both kits keep the controls and text.",
                    )),
            );
            if intent.site.is_some() {
                rows.push(row().child(self.fields.show(Scale)).child(self.fields.show(Minimum))
                    .child(self.caption("Use a scale of 1 to 32 rooms. Keep every room at or above a level of 0 to 100.")));
            }
            rows.push(
                row()
                    .child(self.fields.show(Actors))
                    .child(self.fields.show(Steps))
                    .child(self.caption("Crossings count passages on the winning route.")),
            );
            rows.push(
                row()
                    .child(line("Preferred style").font_weight(FontWeight::SEMIBOLD))
                    .children([Style::Either, Style::Garden, Style::Stone].map(|style| {
                        let label = style_label(style);
                        self.choice(
                            format!("prefer-{label}"),
                            label,
                            intent.prefer == style,
                            true,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(i) =
                                this.rooms.as_mut().and_then(|r| r.spec.intent.as_mut())
                            {
                                i.prefer = style;
                                this.invalidate(cx);
                            }
                        }))
                    })),
            );
            rows.push(
                row()
                    .child(self.fields.show(StyleWeight))
                    .child(self.fields.show(RouteWeight))
                    .child(self.caption("Higher weights favor a preference. Zero ignores it.")),
            );
            if !intent.questions.is_empty() {
                rows.push(line(format!("Unresolved: {}", names(&intent.questions))));
            }
        }
        rows
    }

    fn edit_room(
        &self,
        rooms: &Rooms,
        label: &'static str,
        selected: Option<bool>,
        edit: Edit,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let enabled = rooms.editable(edit);
        let mut b = if let Some(on) = selected {
            self.choice(label, label, on, enabled)
        } else {
            frame::action_button(&self.kit, label, label, false, enabled)
                .h(px(31.))
                .px_2()
        };
        if enabled {
            let id = rooms.selected().id.clone();
            b = b.on_click(cx.listener(move |this, _, _, cx| {
                if let Some(rooms) = this.rooms.as_mut()
                    && rooms.selected().id == id
                {
                    rooms.edit(edit);
                    this.invalidate(cx);
                }
            }));
        }
        b
    }

    fn room_page(&self, rooms: &Rooms, width: f32, cx: &Context<Self>) -> Vec<Div> {
        let s = &rooms.spec;
        let room = rooms.selected();
        let fresh = !self.existing();
        let current = rooms.current();
        let action = |label, on, edit| self.edit_room(rooms, label, Some(on), edit, cx);
        let navigation = row()
            .children([("Previous", -1isize), ("Next", 1)].map(|(label, step)| {
                frame::button(&self.kit, label, false)
                    .h(px(30.))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(rooms) = &mut this.rooms {
                            rooms.selection = (rooms.selection as isize + step)
                                .rem_euclid(rooms.spec.rooms.len() as isize)
                                as usize;
                            cx.notify();
                        }
                    }))
            }))
            .child(
                line(format!(
                    "{} of {}    {}",
                    rooms.selection + 1,
                    s.rooms.len(),
                    description(s, room)
                ))
                .font_weight(FontWeight::SEMIBOLD),
            );
        let style =
            row()
                .child(action("Pinned", room.pinned, Edit::Pin))
                .children([Style::Garden, Style::Stone, Style::Either].map(|style| {
                    action(style_label(style), room.style == style, Edit::Style(style))
                }))
                .when(fresh, |b| {
                    b.child(self.edit_room(rooms, "Remove room", None, Edit::Remove, cx))
                })
                .when_some(current, |b, r| {
                    b.child(self.caption(format!("Current style: {}", style_label(r.style))))
                });
        let roles = row()
            .when(fresh, |b| {
                b.child(action("Start", room.id == s.start, Edit::Start))
                    .child(action("Bell", room.id == s.exit, Edit::Exit))
                    .child(action("Flower", s.pickups.contains(&room.id), Edit::Flower))
            })
            .child(action(
                "Protected",
                s.protected.contains(&room.id),
                Edit::Protected,
            ))
            .child(action(
                "Optional",
                s.optional.contains(&room.id),
                Edit::Optional,
            ));
        let mut rows = vec![
            div().child(self.diagram(s, width, Some(rooms.selection), cx)),
            navigation,
            style,
            roles,
            self.caption("Protected rooms must stay unreachable until the gates open. You must be able to win while skipping all optional rooms."),
        ];
        if current.is_some_and(|r| r.pinned) {
            rows.push(
                self.caption("To change a pinned style, unpin the room and create a copy first."),
            );
        }
        if fresh {
            rows.push(self.section("Passages"));
            rows.push(
                row()
                    .items_start()
                    .children(DIRECTIONS.map(|(direction, delta)| {
                        let (next, _) = rooms.neighbour(delta);
                        let label = match next {
                            None => "Add room",
                            Some(_) => match rooms.passage(delta) {
                                None => "Wall",
                                Some(l) if l.gate => "Gate",
                                Some(_) => "Open",
                            },
                        };
                        let enabled = rooms.editable(Edit::Side(delta));
                        let id = room.id.clone();
                        let target = next.map(|r| r.id.as_str()).unwrap_or("empty");
                        let optional = rooms.shortcut(delta).is_some();
                        let can_change = rooms.editable(Edit::Shortcut(delta));
                        let source = id.clone();
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(format!("{direction} ({target})"))
                            .child(
                                frame::action_button(&self.kit, direction, label, false, enabled)
                                    .w(px(108.))
                                    .aria_label(format!("{direction}, {target}, {label}"))
                                    .when(enabled, |b| {
                                        b.on_click(cx.listener(move |this, _, _, cx| {
                                            if let Some(rooms) = &mut this.rooms
                                                && rooms.selected().id == id
                                            {
                                                rooms.edit(Edit::Side(delta));
                                                this.invalidate(cx);
                                            }
                                        }))
                                    }),
                            )
                            .when(s.intent.is_some() && rooms.passage(delta).is_some(), |b| {
                                b.child(
                                    self.choice(
                                        format!("{direction}-choice"),
                                        "May skip",
                                        optional,
                                        can_change,
                                    )
                                    .w(px(108.))
                                    .aria_label(format!("May skip {direction} passage to {target}"))
                                    .when(can_change, |b| {
                                        b.on_click(cx.listener(move |this, _, _, cx| {
                                            if let Some(rooms) = this.rooms.as_mut()
                                                && rooms.selected().id == source
                                            {
                                                rooms.edit(Edit::Shortcut(delta));
                                                this.invalidate(cx);
                                            }
                                        }))
                                    }),
                                )
                            })
                    })),
            );
            rows.push(self.caption(
                "Add a connected room, or click a passage to cycle between open, gate and wall.",
            ));
            if s.intent.is_some() {
                rows.push(self.caption("May skip draws a dashed line. The search can omit up to six such passages. Turn Creator intent off to require all passages."));
            }
        } else {
            let passages = s
                .links
                .iter()
                .filter_map(|l| {
                    let other = if l.a == room.id {
                        &l.b
                    } else if l.b == room.id {
                        &l.a
                    } else {
                        return None;
                    };
                    Some(format!(
                        "{other} ({})",
                        if l.gate { "gate" } else { "open" }
                    ))
                })
                .collect::<Vec<_>>();
            rows.push(line(format!("Connections: {}", names(&passages))));
        }
        rows
    }

    fn review_page(&self, review: &Review, width: f32, cx: &Context<Self>) -> Vec<Div> {
        let scope = if review.request.is_none() {
            "Current project"
        } else {
            "Proposed project"
        };
        if let Some(issue) = &review.issue {
            let status = match issue.status {
                Status::Unknown => "Unknown",
                Status::Impossible => "Impossible under these rules",
                Status::Invalid => "Invalid request",
            };
            let label = format!("{scope}: {status} ({})", issue.subject);
            return vec![
                div().child(
                    title(label.clone())
                        .id("layout-verdict")
                        .role(Role::Alert)
                        .aria_label(format!("{label}. {}", issue.message))
                        .text_color(self.kit.c("warning")),
                ),
                div().child(issue.message.clone()),
                self.caption("No project was created. Edit Rules or Rooms and preview again."),
            ];
        }
        let Some(report) = &review.report else {
            return vec![];
        };
        let spec = &report.spec;
        let mut rows = vec![
            row()
                .child(
                    title(format!("{scope} passed the layout checks"))
                        .id("layout-verdict")
                        .role(Role::Status)
                        .aria_label(format!("{scope} passed the layout checks")),
                )
                .child(line(format!(
                    "{}, {}, {} checked",
                    count(report.actors, "actor"),
                    count(report.decisions as usize, "decision"),
                    count(report.states, "state")
                ))),
            self.caption(report.scope.clone()),
        ];
        if !report.retired.is_empty() {
            let notice = format!(
                "This copy replaces {}. Review the removed and added walls below.",
                count(report.retired.len(), "wall section")
            );
            rows.push(
                div().child(
                    title(notice.clone())
                        .id("layout-replacements")
                        .role(Role::Status)
                        .aria_label(notice)
                        .text_color(self.kit.c("warning")),
                ),
            );
        }
        if report.optimal == Some(false) && review.request.is_some() {
            rows.push(line("A valid layout was found before the search limit. Other layouts may fit your preferences better."));
        }
        if let Some(path) = &review.destination {
            rows.push(line(format!(
                "Create and open a new local project in {path}"
            )));
        }
        if let Some(rule) = &report.requirement {
            let summary = format!(
                "Flowers needed will change from {} to {}. This updates the objective and {}.",
                rule.from,
                rule.to,
                count(rule.blocks.len(), "block")
            );
            rows.push(
                div().child(
                    title(summary.clone())
                        .id("requirement-change")
                        .role(Role::Status)
                        .aria_label(summary)
                        .text_color(self.kit.c("warning")),
                ),
            );
            rows.push(line(format!("New objective: {}", rule.new_goal)));
        }
        let compare = self
            .previous
            .as_ref()
            .map(|r| (&r.spec, &r.traversal, &r.route))
            .or_else(|| {
                review.request.as_ref()?;
                Some((
                    self.rooms.as_ref()?.before.as_ref()?,
                    report.previous_traversal.as_ref()?,
                    report.previous_route.as_ref()?,
                ))
            });
        if let Some((before, traversal, route)) = compare {
            let map_width = if width >= 600. {
                (width - 12.) / 2.
            } else {
                width
            };
            let previous = if self.previous.is_some() {
                "Previous preview"
            } else {
                "Current project"
            };
            rows.push(
                row()
                    .items_start()
                    .child(
                        div()
                            .id("layout-before")
                            .child(line(format!("{previous}, seed {}", before.seed)))
                            .child(self.physical_map(before, traversal, route, map_width)),
                    )
                    .child(
                        div()
                            .id("layout-proposed")
                            .child(line(format!("Proposed, seed {}", spec.seed)))
                            .child(self.physical_map(
                                spec,
                                &report.traversal,
                                &report.route,
                                map_width,
                            )),
                    ),
            );
            if *route != report.route {
                rows.push(line(format!("{previous} route: {}", route.join(" to "))));
            }
            if before.rooms == spec.rooms && before.links == spec.links && self.previous.is_some() {
                rows.push(self.caption("The two seeds produced the same rooms and passages. Change a rule or unpin a room for more choices."));
            }
        } else {
            rows.push(div().child(self.physical_map(
                spec,
                &report.traversal,
                &report.route,
                width,
            )));
        }
        rows.push(line(format!(
            "Winning route without optional rooms: {}",
            report
                .witness
                .iter()
                .map(|v| {
                    let mut label = if v.through_gate {
                        format!("{} (through gate)", v.room)
                    } else {
                        v.room.clone()
                    };
                    if v.collected {
                        label.push_str(&format!(" (pick flower {})", v.flowers));
                    }
                    label
                })
                .collect::<Vec<_>>()
                .join(" to ")
        )));
        rows.push(line(format!(
            "Reachable before unlocking: {}",
            names(&report.reachable_before_unlock)
        )));
        rows.push(self.caption(format!(
            "Checked {} in both directions. The {} px openings leave room for the player and a {} px safety margin on each side.",
            count(report.traversal.links.len(), "passage"), report.traversal.opening,
            report.traversal.reserved_radius.saturating_sub(16)
        )));
        if report.traversal.turns != 0 {
            rows.push(self.caption(format!(
                "Checked {} against the walls, counting each direction and gate state separately.",
                count(report.traversal.turns, "turn")
            )));
        }
        if let Some(intent) = &spec.intent {
            rows.push(line(format!(
                "{} of {} actors, {} of {} crossings. {} required.",
                report.actors,
                intent.max_actors,
                report.route.len().saturating_sub(1),
                intent.max_steps,
                count(spec.required as usize, "flower")
            )));
            let count = spec
                .rooms
                .iter()
                .filter(|r| r.style == intent.prefer)
                .count();
            if intent.prefer != Style::Either && intent.weight > 0 {
                rows.push(self.caption(format!(
                    "{} of {} rooms use your preferred {} style.",
                    count,
                    spec.rooms.len(),
                    style_label(intent.prefer)
                )));
            }
            if intent.keyboard {
                let keys = &report.required_access.keyboard;
                rows.push(line(format!(
                    "Required keyboard controls checked: {} movement keys (WASD and arrows). H reads exits without moving.",
                    keys.len().saturating_sub(1)
                )));
            }
            if intent.text_cues {
                let labels = &report.required_access.text_cues;
                let cues = ["goal", "progress", "controls", "hint"]
                    .into_iter()
                    .filter_map(|key| labels.get(key))
                    .map(|s| s.trim_end_matches('.'))
                    .collect::<Vec<_>>()
                    .join(". ");
                rows.push(line(format!("Required text cues at startup: {cues}.")));
            }
        }
        rows.push(
            self.caption(
                "Check WASD, arrows and the goal text in Play. Press H while stopped for exits and distance to the center. Test each build separately.",
            ),
        );
        if review.request.is_some() {
            rows.push(self.section("Changes"));
            rows.push(line(format!(
                "{} added, {} changed, {} removed, {} retained. Preference score {}.",
                report.added.len(),
                report.changed.len(),
                report.retired.len(),
                report.retained.len(),
                report.score
            )));
            if !report.retired.is_empty() {
                rows.push(
                    line(format!(
                        "Moving the doors removes these original wall pieces from the copy: {}",
                        report
                            .retired
                            .keys()
                            .cloned()
                            .collect::<Vec<_>>()
                            .join(", ")
                    ))
                    .text_color(self.kit.c("warning")),
                );
            }
        }
        rows.push(self.section("Rooms"));
        for room in &spec.rooms {
            let mut label = description(spec, room);
            if let Some(level) = report.levels.get(&room.id) {
                label.push_str(&format!(", terrain level {level}"));
            }
            if let Some(old) =
                compare.and_then(|(s, _, _)| s.rooms.iter().find(|r| r.id == room.id))
                && old != room
            {
                label.push_str(&format!(
                    "   Was {}, ({}, {})",
                    style_label(old.style),
                    old.cell[0],
                    old.cell[1]
                ));
            }
            rows.push(line(label));
            if let Some(sign) = report.directions.get(&room.id) {
                rows.push(self.caption(format!("H in this room. {sign}")));
            }
            if let Some(old) = report.replaced_directions.get(&room.id) {
                rows.push(self.caption(format!("Replaces the original directions. {old}")));
            }
        }
        rows.push(self.section("Passages"));
        rows.push(line(names(
            &spec
                .links
                .iter()
                .map(|l| {
                    format!(
                        "{} to {} ({})",
                        l.a,
                        l.b,
                        if l.gate { "gate" } else { "open" }
                    )
                })
                .collect::<Vec<_>>(),
        )));
        if review.request.is_some() {
            rows.push(
                row().child(
                    self.choice("actor-ids", "Show actor IDs", self.show_ids, true)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.show_ids = !this.show_ids;
                            cx.notify();
                        })),
                ),
            );
            if let Some(rule) = &report.requirement {
                rows.push(self.section("Changed flower checks"));
                rows.push(self.caption(format!("Replaces the objective: {}", rule.old_goal)));
                for (actor, block) in &rule.blocks {
                    let mut message = format!(
                        "{actor} checks for {} instead of {}.",
                        count(rule.to as usize, "flower"),
                        rule.from
                    );
                    if self.show_ids {
                        message.push_str(&format!(
                            "    Actor {}    Block {block}",
                            report.actor_ids[actor]
                        ));
                    }
                    rows.push(line(message));
                }
            }
            if self.show_ids && !report.retired.is_empty() {
                rows.push(self.section("Removed from the copy"));
                for (label, id) in &report.retired {
                    rows.push(self.caption(format!("{label}    {id}")));
                }
            }
            if !report.moved.is_empty() {
                rows.push(self.section("Moved actors"));
                for movement in &report.moved {
                    let [x, y] = movement.from;
                    let [u, v] = movement.to;
                    let mut line = format!("{} from ({x}, {y}) to ({u}, {v})", movement.actor);
                    if let Some([[w, h], [nw, nh]]) = movement.resized {
                        line.push_str(&format!(", size {w} x {h} to {nw} x {nh}"));
                    }
                    if self.show_ids {
                        line.push_str(&format!("    {}", report.actor_ids[&movement.actor]));
                    }
                    rows.push(self.caption(line));
                }
            }
            if !report.edits.is_empty() {
                rows.push(self.section("Changed prefab members"));
                for change in &report.edits {
                    let what = if change.override_kept {
                        format!("Kept your appearance override ({})", change.after)
                    } else if change.before == change.after {
                        format!("Kept the {}", change.after)
                    } else {
                        format!("Changed {} to {}", change.before, change.after)
                    };
                    rows.push(line(format!("{}. {what}.", change.actor)));
                    if self.show_ids {
                        rows.push(self.caption(format!(
                            "Actor {}. Prefab changed from {} to {}.",
                            report.actor_ids[&change.actor], change.prior.id, change.next.id
                        )));
                    }
                }
            }
            for (title, list) in [("Added", &report.added), ("Retained", &report.retained)] {
                if !list.is_empty() {
                    rows.push(self.section(title));
                    if self.show_ids {
                        rows.extend(list.iter().map(|label| {
                            let id = report
                                .actor_ids
                                .get(label)
                                .map(String::as_str)
                                .unwrap_or("Unknown ID");
                            self.caption(format!("{label}    {id}"))
                        }));
                    } else {
                        rows.push(self.caption(names(list)));
                    }
                }
            }
        }
        if let Some(fingerprint) = &review.fingerprint {
            rows.push(self.section("Project files"));
            rows.extend(review.files.iter().cloned().map(|path| self.caption(path)));
            rows.push(self.caption(format!("File fingerprint {fingerprint}")));
        }
        rows.push(self.caption(format!(
            "{} revision {}, seed {}, checked scene {}",
            spec.id, spec.revision, spec.seed, report.digest
        )));
        rows
    }

    fn key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.applying() {
            return;
        }
        match ev.keystroke.key.as_str() {
            "tab" => {
                match ev.keystroke.modifiers.shift {
                    true if self.first.is_focused(window) => self.last.focus(window, cx),
                    false if self.last.is_focused(window) => self.first.focus(window, cx),
                    true => window.focus_prev(cx),
                    false => window.focus_next(cx),
                }
                if let Some(i) = self
                    .rows
                    .iter()
                    .position(|r| r.contains_focused(window, cx))
                {
                    reveal_item(&self.scroll, i);
                }
            }
            key @ ("pageup" | "pagedown") => {
                let delta =
                    self.scroll.bounds().size.height * if key == "pageup" { 0.85 } else { -0.85 };
                let offset = (self.scroll.offset().y + delta)
                    .max(-self.scroll.max_offset().y)
                    .min(px(0.));
                self.scroll.set_offset(point(px(0.), offset));
            }
            _ => return,
        }
        cx.notify();
        cx.stop_propagation();
    }
}

impl Render for Panel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let width = super::size(window).0 as f32 - 48.;
        let kit = &self.kit;
        let busy = self.pending.is_some();
        let applying = self.applying();
        let header =
            row()
                .children(
                    [
                        (Page::Rules, "Rules"),
                        (Page::Rooms, "Rooms"),
                        (Page::Review, "Review"),
                    ]
                    .map(|(page, label)| {
                        let active = self.page == page;
                        let enabled = !applying && (page == Page::Rules || self.rooms.is_some());
                        frame::action_button(kit, label, label, false, enabled)
                            .when(page == Page::Rules, |b| b.track_focus(&self.first))
                            .aria_selected(active)
                            .when(active, |b| {
                                b.bg(kit.c("selection")).border_color(kit.c("accent"))
                            })
                            .when(enabled, |b| {
                                b.on_click(cx.listener(move |this, _, _, cx| this.show(page, cx)))
                            })
                    }),
                )
                .child(div().flex_1())
                .when(
                    self.page == Page::Review && !busy && self.previous.is_some(),
                    |b| {
                        b.child(frame::button(kit, "Review previous seed", false).on_click(
                            cx.listener(|this, _, window, cx| {
                                if let Some(seed) = this.previous.as_ref().map(|r| r.spec.seed) {
                                    this.first.focus(window, cx);
                                    this.preview(Some(seed), cx);
                                }
                            }),
                        ))
                    },
                )
                .when(self.existing() && !busy && self.rooms.is_some(), |b| {
                    b.child(frame::button(kit, "Check current project", false).on_click(
                        cx.listener(|this, _, window, cx| {
                            this.invalidate(cx);
                            this.show(Page::Review, cx);
                            this.first.focus(window, cx);
                            this.send(Request::Analyze, cx);
                        }),
                    ))
                });
        let rows = match (&self.rooms, self.page, &self.review) {
            (Some(rooms), Page::Rules, _) => self.rules(rooms, cx),
            (Some(rooms), Page::Rooms, _) => self.room_page(rooms, width, cx),
            (_, Page::Review, Some(review)) => self.review_page(review, width, cx),
            (_, Page::Review, None) if !busy && self.error.is_empty() => {
                vec![self.caption("Choose Preview to check the layout and review the new project.")]
            }
            _ => vec![],
        };
        self.rows
            .resize_with(rows.len(), || cx.focus_handle().tab_stop(false));
        let body =
            div()
                .id("layout-rows")
                .flex_1()
                .min_h_0()
                .w_full()
                .tracked_list_scroll(window, cx, 0., Some(self.scroll.clone()))
                .children(rows.into_iter().zip(&self.rows).enumerate().map(
                    |(i, (item, focus))| item.id(("layout-row", i)).track_focus(focus).pb_2(),
                ));
        let mut footer = row().border_t_1().pt_2().border_color(kit.c("borderSoft"));
        if let Some((_, request)) = &self.pending {
            let label = match request {
                Request::Load => "Reading room layout...",
                Request::Preview(_) => "Checking the draft...",
                Request::Analyze => "Checking your project...",
                Request::Apply(_) => "Creating the project...",
            };
            footer = footer.child(
                div()
                    .id("layout-progress")
                    .role(Role::Status)
                    .aria_label(label)
                    .child(label),
            );
        } else if self.rooms.is_some() {
            if self.page == Page::Review
                && let Ok(draft) = self.draft(cx)
                && let Some(token) = self
                    .review
                    .as_ref()
                    .and_then(|r| r.approval(&draft, self.revision))
            {
                let displayed = token.to_owned();
                let label = if self.existing() {
                    "Create copy"
                } else {
                    "Create project"
                };
                let (spec, _) = &draft;
                let next_seed = spec.seed.wrapping_add(1);
                let varies = spec.arrange && spec.rooms.iter().any(|r| !r.pinned)
                    || spec.intent.as_ref().is_some_and(|i| i.site.is_some())
                    || spec.rooms.iter().any(|r| r.style == Style::Either)
                        && spec
                            .intent
                            .as_ref()
                            .is_none_or(|i| i.prefer == Style::Either || i.weight == 0);
                footer = footer
                    .when(varies, |b| {
                        b.child(frame::button(kit, "Try another seed", false).on_click(
                            cx.listener(move |this, _, window, cx| {
                                this.first.focus(window, cx);
                                this.preview(Some(next_seed), cx);
                            }),
                        ))
                    })
                    .child(div().flex_1())
                    .child(frame::button(kit, label, true).on_click(cx.listener(
                        move |this, _, _, cx| this.send(Request::Apply(displayed.clone()), cx),
                    )));
            } else {
                footer = footer.child(div().flex_1()).child(
                    frame::button(kit, "Preview", true).on_click(cx.listener(
                        |this, _, window, cx| {
                            this.first.focus(window, cx);
                            this.preview(None, cx);
                        },
                    )),
                );
            }
        }
        if !applying {
            footer = footer
                .when(busy || self.rooms.is_none(), |b| b.child(div().flex_1()))
                .child(
                    frame::button(kit, "Cancel", false)
                        .track_focus(&self.last)
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(Close))),
                );
        }
        div()
            .size_full()
            .tab_group()
            .on_key_down(cx.listener(Self::key))
            .text_size(px(13.))
            .flex()
            .flex_col()
            .gap_2()
            .child(header)
            .child(body)
            .when(!self.error.is_empty(), |b| {
                b.child(
                    div()
                        .id("layout-error")
                        .role(Role::Alert)
                        .aria_label(self.error.clone())
                        .text_color(kit.c("danger"))
                        .child(self.error.clone()),
                )
            })
            .child(footer)
    }
}
