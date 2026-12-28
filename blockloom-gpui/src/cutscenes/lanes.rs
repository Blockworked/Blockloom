//! The ruler, the rows and the playhead, and the pointer on them.
use super::model::{self, Drag, GRAB, Grab, Pick, Row, Span};
use super::{Cutscenes, tool_with_id};
use blockloom_core::cinematic::Cutscene;
use gpui::{prelude::*, *};

const RULER: f32 = 20.;
const LABELS: f32 = 104.;

impl Cutscenes {
    fn view(&self) -> Span {
        let held = self.drag.as_ref().map(|drag| drag.view);
        held.or(self.span)
            .or_else(|| self.reel().map(Span::fit))
            .unwrap_or(Span {
                start: 0.,
                seconds: 5.,
            })
    }

    /// The time under a pointer, and a pointer's reach in seconds.
    fn under(&self, x: Pixels) -> (f32, f32) {
        let area = self.area.get();
        let width = f32::from(area.size.width).max(1.);
        let span = self.view();
        let t = span.time(f32::from(x - area.left()) / width);
        (t, GRAB / width * span.seconds)
    }

    fn press(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_fields(cx);
        self.focus.focus(window, cx);
        let Some(reel) = self.reel() else {
            return;
        };
        let (t, near) = self.under(event.position.x);
        let row = Row::at(f32::from(event.position.y - self.area.get().top()) - RULER);
        let grab = model::grab(reel, row, t, near);
        let drag = Drag::new(grab, reel, t, self.view());
        let held = drag.held;
        self.problem = None;
        self.drag = Some(drag);
        match grab {
            Grab::Playhead => {
                self.pick = None;
                self.scrub(t, near, event.modifiers.alt, cx);
            }
            Grab::CutIn(shot) | Grab::CutOut(shot) => self.pick = Some(Pick::Shot(shot)),
            Grab::Mark(pick) => {
                self.pick = Some(pick);
                // A key shows its frame at once.
                if matches!(pick, Pick::Key { .. }) && self.since.is_none() {
                    self.seek(held, cx);
                }
            }
        }
        if event.click_count == 2 && grab == Grab::Playhead && row.is_some() {
            self.drag = None;
            let row = row.unwrap_or(Row::Shots);
            self.add(row, cx);
        }
        self.tell(cx);
        cx.notify();
    }

    fn scrub(&mut self, t: f32, near: f32, free: bool, cx: &mut Context<Self>) {
        if let Some(reel) = self.reel() {
            let t = model::snap(reel, t, if free { 0. } else { near }, None, None);
            self.seek(t, cx);
        }
    }

    fn dragged(&mut self, x: Pixels, free: bool, finish: bool, cx: &mut Context<Self>) {
        let (t, near) = self.under(x);
        let playhead = self.now();
        let Some(drag) = &self.drag else {
            return;
        };
        if drag.grab == Grab::Playhead {
            self.scrub(t, near, free, cx);
            if finish {
                self.drag = None;
            }
            return;
        }
        // A click that shakes a little is still a click.
        if self.draft.is_none() && (t - drag.from).abs() < near / 2. {
            if finish {
                self.drag = None;
            }
            return;
        }
        let mut to = drag.target(t);
        if !matches!(drag.grab, Grab::Mark(Pick::Shot(_))) {
            let near = if free { 0. } else { near };
            to = model::snap(&drag.reel, to, near, Some(playhead), drag.moving());
        }
        match drag.apply(to) {
            Ok((reel, pick)) if finish => {
                self.drop_drag();
                self.change(cx, |now| {
                    *now = reel;
                    Ok(pick)
                });
            }
            Ok((reel, pick)) => {
                self.draft = Some(reel);
                self.pick = pick;
            }
            Err(problem) => {
                self.problem = Some(problem);
                if finish {
                    self.drop_drag();
                }
            }
        }
        cx.notify();
    }

    fn wheel(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(reel) = self.reel().filter(|_| self.drag.is_none()).cloned() else {
            return;
        };
        let delta = event.delta.pixel_delta(window.line_height());
        let (dx, dy) = (f32::from(delta.x), f32::from(delta.y));
        let area = self.area.get();
        let width = f32::from(area.size.width).max(1.);
        let mut span = self.view();
        if event.modifiers.shift || dx.abs() > dy.abs() {
            let by = if dx == 0. { dy } else { dx };
            span.pan(-by / width, &reel);
        } else {
            let across = f32::from(event.position.x - area.left()) / width;
            span.zoom(across, (-dy / 240.).exp());
        }
        self.span = Some(span);
        cx.stop_propagation();
        cx.notify();
    }

    pub(super) fn lanes(&self, cx: &Context<Self>) -> Div {
        let kit = &self.kit;
        let Some(reel) = self.draft.as_ref().or_else(|| self.reel()) else {
            return div();
        };
        let line = kit.c("borderSoft");
        let mut labels = div()
            .w(px(LABELS))
            .flex_none()
            .pt(px(RULER))
            .border_r_1()
            .border_color(line);
        for row in Row::ALL {
            labels = labels.child(
                div()
                    .h(px(row.height()))
                    .flex()
                    .items_center()
                    .justify_between()
                    .pl_2()
                    .border_t_1()
                    .border_color(line)
                    .text_color(kit.c("textDim"))
                    .child(row.title())
                    .child(
                        tool_with_id(kit, row.title(), row.add_tip(), "plus", false, false)
                            .h(px(20.))
                            .w(px(22.))
                            .tab_index(0)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.finish_fields(cx);
                                this.focus.focus(window, cx);
                                this.add(row, cx);
                            })),
                    ),
            );
        }
        let span = self.view();
        let area = self.area.clone();
        let width = f32::from(area.get().size.width);
        let mut rows = div()
            .id("cutscene-lanes")
            .flex_1()
            .min_w_0()
            .relative()
            .overflow_hidden()
            .cursor_pointer()
            .child(
                canvas(|_, _, _| (), move |bounds, _, _, _| area.set(bounds))
                    .absolute()
                    .size_full(),
            )
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press))
            .on_scroll(cx.listener(Self::wheel))
            .child(self.ruler(&span, width));
        for row in Row::ALL {
            rows = rows.child(self.row(row, reel, &span));
        }
        // Past the end, nothing plays.
        let end = span.across(reel.length());
        if end < 1. {
            rows = rows.child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(relative(end.max(0.)))
                    .right_0()
                    .bg(kit.c("canvas").opacity(0.55)),
            );
        }
        let now = span.across(self.now());
        if (0. ..=1.).contains(&now) {
            rows = rows.child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(relative(now))
                    .w(px(1.))
                    .bg(kit.c("danger"))
                    .child(
                        div()
                            .absolute()
                            .top(px(3.))
                            .left(px(-4.))
                            .size(px(9.))
                            .rounded(px(5.))
                            .bg(kit.c("danger")),
                    ),
            );
        }
        div()
            .flex()
            .min_w_0()
            .when(self.width >= super::WIDE, |d| d.flex_1())
            .when(self.width < super::WIDE, |d| d.w_full().flex_none())
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                if event.pressed_button == Some(MouseButton::Left) {
                    this.dragged(event.position.x, event.modifiers.alt, false, cx);
                } else if this.drag.is_some() {
                    this.drop_drag();
                    cx.notify();
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::release))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::release))
            .child(labels)
            .child(rows)
    }

    fn release(&mut self, event: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.dragged(event.position.x, event.modifiers.alt, true, cx);
    }

    fn ruler(&self, span: &Span, width: f32) -> Div {
        let dim = self.kit.c("textDim");
        let mut ruler = div()
            .h(px(RULER))
            .relative()
            .text_size(px(10.))
            .text_color(dim);
        for t in span.ticks(width) {
            ruler = ruler.child(
                div()
                    .absolute()
                    .left(relative(span.across(t)))
                    .h_full()
                    .border_l_1()
                    .border_color(self.kit.c("border"))
                    .pl(px(3.))
                    .whitespace_nowrap()
                    .child(model::clock(t)),
            );
        }
        ruler
    }

    fn row(&self, row: Row, reel: &Cutscene, span: &Span) -> Div {
        let kit = &self.kit;
        let mut lane = div()
            .relative()
            .h(px(row.height()))
            .border_t_1()
            .border_color(kit.c("borderSoft"));
        for pick in Pick::on(row, reel) {
            let Some(t) = pick.time(reel) else {
                continue;
            };
            let at = span.across(t);
            let picked = self.pick == Some(pick);
            if let Pick::Shot(index) = pick {
                let shot = &reel.shots[index];
                let across = shot.dur / span.seconds;
                if at > 1. || at + across < 0. {
                    continue;
                }
                let edge = || {
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .w(px(GRAB))
                        .cursor(CursorStyle::ResizeLeftRight)
                };
                lane = lane.child(
                    div()
                        .absolute()
                        .top(px(3.))
                        .bottom(px(3.))
                        .left(relative(at))
                        .w(relative(across))
                        .pr(px(1.))
                        .child(
                            div()
                                .size_full()
                                .relative()
                                .overflow_hidden()
                                .rounded(px(4.))
                                .border_1()
                                .border_color(kit.c(if picked { "accent" } else { "border" }))
                                .bg(kit.c(if picked { "selection" } else { "panelRaised" }))
                                .px_2()
                                .flex()
                                .flex_col()
                                .justify_center()
                                .whitespace_nowrap()
                                .line_height(px(14.))
                                .child(format!("{} {}", index + 1, model::shot_label(shot)))
                                .child(
                                    div()
                                        .text_size(px(10.))
                                        .text_color(kit.c("textDim"))
                                        .child(format!("{} s", model::clock(shot.dur))),
                                )
                                .child(edge().left_0())
                                .child(edge().right_0()),
                        ),
                );
                continue;
            }
            if !(-0.05..=1.05).contains(&at) {
                continue;
            }
            let (tone, text) = match pick {
                Pick::Signal(i) => ("running", Some(reel.signals[i].name.clone())),
                Pick::Slow(i) => ("warning", Some(format!("{}x", reel.slowmo[i].scale))),
                Pick::Volume(i) => {
                    let key = &reel.volumes[i];
                    let text = format!("{} {}", key.volume, key.weight);
                    ("partBlockOutline", Some(text))
                }
                _ => ("accent", None),
            };
            // A name stops short of the next mark instead of running under it.
            let next = Pick::on(row, reel)
                .iter()
                .filter_map(|other| other.time(reel).filter(|other| *other > t))
                .fold(f32::INFINITY, f32::min);
            lane = lane.child(
                div()
                    .absolute()
                    .left(relative(at))
                    .when(next.is_finite(), |mark| {
                        mark.max_w(relative((next - t) / span.seconds))
                    })
                    .top_0()
                    .h_full()
                    .ml(px(-5.))
                    .flex()
                    .items_center()
                    .gap_1()
                    .whitespace_nowrap()
                    .child(
                        div()
                            .size(px(10.))
                            .flex_none()
                            .rounded(px(3.))
                            .bg(kit.c(tone))
                            .border_1()
                            .border_color(if picked { kit.c("text") } else { kit.c(tone) }),
                    )
                    .children(text.map(|text| {
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(10.))
                            .text_color(kit.c(if picked { "text" } else { "textDim" }))
                            .child(text)
                    })),
            );
        }
        lane
    }
}
