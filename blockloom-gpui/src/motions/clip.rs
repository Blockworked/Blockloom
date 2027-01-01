//! A clip: the footage with what somebody marked in it and what was followed
//! through it drawn on top, and everything that has to be said about it
//! before numbers can be made of it.
use super::*;
use crate::captures::picture_of;
use std::cell::Cell;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

pub(super) type Spot = [f64; 2];

/// What a click on the footage does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Tool {
    #[default]
    Mark,
    Pivot,
    Hide,
    Measure,
    Stands,
    Way,
}

impl Tool {
    fn hint(self) -> &'static str {
        match self {
            Self::Mark => {
                "Click a spot on the prop that is easy to tell from what is around it. Where it wanders off, click it again there."
            }
            Self::Pivot => "Click what it turns about.",
            Self::Hide => "Drag a box over anything that hides the mark or looks like it.",
            Self::Measure => {
                "Drag from one end to the other of something whose size you know, as far away as the prop."
            }
            Self::Stands => "Click where the mark is when the prop stands as it does in the scene.",
            Self::Way => "Drag the way it goes when it goes further out.",
        }
    }
}

#[derive(Default)]
pub(super) struct Footage {
    bounds: Rc<Cell<Bounds<Pixels>>>,
    bar: Rc<Cell<Bounds<Pixels>>>,
    /// The picture of the clip that is looked at.
    pub picture: u32,
    pub tool: Tool,
    shown: Option<(PathBuf, Arc<RenderImage>)>,
    loading: Option<PathBuf>,
    /// From where to where somebody drags.
    drag: Option<[Spot; 2]>,
    since: Option<(Instant, u32)>,
}

/// Two numbers of a list.
pub(super) fn spot(value: &Value) -> Option<Spot> {
    Some([value[0].as_f64()?, value[1].as_f64()?])
}

fn whole(value: &Value) -> u32 {
    value.as_u64().unwrap_or_default() as u32
}

/// Pictures a second in the world it was filmed in.
fn rate(film: &Value) -> f64 {
    let own = film["real"].as_f64().or(film["rate"].as_f64());
    own.filter(|r| *r > 0.).unwrap_or(30.)
}

/// When a picture was taken, in seconds from the one it starts in.
pub(super) fn second_of(film: &Value, n: u32) -> f64 {
    let from = whole(&film["from"]);
    match film["times"].as_array().filter(|t| !t.is_empty()) {
        Some(times) => {
            let of = |n: u32| times.get(n as usize).and_then(Value::as_f64);
            let slow = film["rate"].as_f64().unwrap_or(1.) / rate(film);
            (of(n).unwrap_or_default() - of(from).unwrap_or_default()) * slow
        }
        None => (f64::from(n) - f64::from(from)) / rate(film),
    }
}

/// The picture that shows a second, if it is in the part that counts.
pub(super) fn picture_at(film: &Value, second: f64) -> u32 {
    let (from, to) = (whole(&film["from"]), whole(&film["to"]));
    if film["times"].as_array().is_none_or(Vec::is_empty) {
        return (from + (second * rate(film)).round().max(0.) as u32).min(to);
    }
    let near = |n: &u32| (second_of(film, *n) - second).abs();
    (from..=to)
        .min_by(|a, b| near(a).total_cmp(&near(b)))
        .unwrap_or(from)
}

/// Where a picture of a size lies in a space, and how large a pixel is drawn.
pub(super) fn lie(rect: Bounds<Pixels>, size: Spot) -> (Point<Pixels>, f64) {
    let own = [rect.size.width, rect.size.height].map(|v| f64::from(f32::from(v)));
    let scale = (own[0] / size[0]).min(own[1] / size[1]).max(1e-6);
    let corner = [0, 1].map(|n| px(((own[n] - size[n] * scale) / 2.) as f32));
    (rect.origin + point(corner[0], corner[1]), scale)
}

/// Everything that is drawn over a picture.
struct Over {
    size: Spot,
    image: Option<Arc<RenderImage>>,
    picture: u32,
    places: Vec<(u32, Spot)>,
    fixes: Vec<(u32, Spot)>,
    half: f64,
    pivot: Option<Spot>,
    stands: Option<Spot>,
    way: Option<f64>,
    measure: Option<[Spot; 2]>,
    masks: Vec<(u32, u32, Spot, Spot)>,
    drag: Option<[Spot; 2]>,
    boxed: bool,
}

/// Where a mark was followed to, by picture.
pub(super) fn places(seen: &Value) -> Vec<(u32, Spot)> {
    let all = seen["places"].as_array().into_iter().flatten();
    all.filter_map(|p| Some((whole(&p["picture"]), spot(&p["at"])?)))
        .collect()
}

impl MotionsPanel {
    pub(super) fn clips(&self) -> Vec<Value> {
        let all = self.read["document"]["clips"].as_array();
        all.cloned().unwrap_or_default()
    }

    /// The clip a trial was followed in, if it was.
    pub(super) fn clip_of(&self, trial: &str) -> Option<Value> {
        let mut all = self.clips().into_iter();
        all.find(|c| !trial.is_empty() && c["trial"] == trial)
    }

    fn own_clip(&self) -> Option<Value> {
        self.clips().into_iter().find(|c| c["id"] == *self.clip)
    }

    fn change_film(&mut self, change: impl FnOnce(&mut Value), cx: &mut Context<Self>) {
        let mut clips = self.clips();
        if let Some(own) = clips.iter_mut().find(|c| c["id"] == *self.clip) {
            change(&mut own["film"]);
            self.read["document"]["clips"] = json!(clips);
            self.read["clips"][&self.clip]["stale"] = json!(true);
            self.change(json!({"clips": clips}), cx);
        }
    }

    pub(super) fn take_clip(&mut self, id: String, cx: &mut Context<Self>) {
        self.finish_fields(cx);
        self.trial.clear();
        self.inputs.clear();
        self.clip = id;
        self.graph.drawing = false;
        let film = self.own_clip().unwrap_or_default();
        self.footage.picture = whole(&film["film"]["from"]);
        (self.footage.since, self.footage.drag) = (None, None);
        cx.notify();
    }

    /// Reads a picture where nobody waits for it, and shows the last one until
    /// it is there.
    pub(super) fn picture(
        &mut self,
        clip: &Value,
        n: u32,
        cx: &mut Context<Self>,
    ) -> Option<Arc<RenderImage>> {
        let id = text(&clip["id"]);
        let folder = self.read["clips"][&id]["folder"].as_str()?;
        let file = PathBuf::from(folder).join(format!("{:05}.jpg", n + 1));
        let have = self.footage.shown.as_ref().is_some_and(|s| s.0 == file);
        if !have && self.footage.loading.is_none() {
            self.footage.loading = Some(file.clone());
            let read = cx.background_spawn(async move {
                let image = std::fs::read(&file).ok().and_then(|b| picture_of(&b));
                (file, image)
            });
            cx.spawn(async move |this, cx| {
                let (file, image) = read.await;
                let _ = this.update(cx, |this, cx| {
                    this.footage.loading = None;
                    let Some(image) = image else { return };
                    if let Some((_, old)) = this.footage.shown.replace((file, image)) {
                        cx.drop_image(old, None);
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        let own = self.footage.shown.as_ref()?;
        own.0.starts_with(folder).then(|| own.1.clone())
    }

    /// Adds a clip from a file somebody picks.
    pub(super) fn bring_clip(&mut self, cx: &mut Context<Self>) {
        self.finish_fields(cx);
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Bring in".into()),
        });
        self.picking = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let paths = picker
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r.map_err(|e| e.to_string()));
            let _ = this.update(cx, |p, cx| {
                p.picking = false;
                match paths {
                    Ok(Some(paths)) if !paths.is_empty() => p.ask_open(
                        "add_motion_clip",
                        json!({"source": paths[0]}),
                        Some(Wait::Clip),
                        cx,
                    ),
                    Err(e) => p.refused = Some(format!("Couldn't select a clip: {e}")),
                    _ => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn follow(&mut self, cx: &mut Context<Self>) {
        self.finish_fields(cx);
        (self.refused, self.told, self.progress) = (None, None, Value::Null);
        let args = json!({"clip": self.clip});
        self.ask_open("follow_motion_clip", args, Some(Wait::Follow), cx);
        self.tick(cx);
    }

    /// What was typed in one of a clip's fields.
    pub(super) fn put_clip(
        &mut self,
        what: &str,
        raw: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let count = |raw: &str| {
            let n = raw.parse::<u32>().ok().filter(|n| *n > 0);
            n.map(|n| n - 1)
                .ok_or_else(|| format!("\"{raw}\" is no picture: they count from 1"))
        };
        let (what, rest) = what.split_once(':').unwrap_or((what, ""));
        let value = match what {
            "real" if raw.is_empty() => Value::Null,
            "from" | "to" | "mask-from" | "mask-to" => json!(count(raw)?),
            "half" => json!(number(raw)?.round().clamp(4., 80.) as u32),
            _ => json!(number(raw)?),
        };
        let nth = rest.parse::<usize>().unwrap_or_default();
        self.change_film(
            |film| match what {
                "half" => film["mark"]["half"] = value,
                "far" if film["measure"].is_object() => film["measure"]["far"] = value,
                "far" => {}
                "mask-from" => film["masks"][nth]["from"] = value,
                "mask-to" => film["masks"][nth]["to"] = value,
                other => film[other] = value,
            },
            cx,
        );
        Ok(())
    }

    fn size(film: &Value) -> Spot {
        spot(&film["size"]).unwrap_or([16., 9.]).map(|v| v.max(1.))
    }

    fn under(&self, film: &Value, at: Point<Pixels>) -> Option<Spot> {
        let size = Self::size(film);
        let (corner, scale) = lie(self.footage.bounds.get(), size);
        let by = at - corner;
        let own = [by.x, by.y].map(|v| f64::from(f32::from(v)) / scale);
        let fine = own.map(|v| (v * 10.).round() / 10.);
        ((0..2).all(|n| (0.0..size[n]).contains(&own[n]))).then_some(fine)
    }

    fn click(&mut self, event: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(clip) = self.own_clip().filter(|_| !self.following()) else {
            return;
        };
        let Some(at) = self.under(&clip["film"], event.position) else {
            return;
        };
        self.footage.since = None;
        let n = self.footage.picture;
        match self.footage.tool {
            Tool::Hide | Tool::Measure | Tool::Way => self.footage.drag = Some([at, at]),
            Tool::Pivot => self.change_film(|film| film["pivot"] = json!(at), cx),
            Tool::Stands => self.change_film(|film| film["stands"] = json!(at), cx),
            Tool::Mark => self.change_film(
                |film| {
                    let fixes = film["mark"]["fixes"].as_array_mut();
                    let Some(fixes) = fixes else { return };
                    fixes.retain(|f| f[0] != n);
                    if !event.modifiers.shift {
                        fixes.push(json!([n, at]));
                    }
                    fixes.sort_by_key(|f| f[0].as_u64());
                },
                cx,
            ),
        }
        cx.notify();
    }

    fn dragged(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.footage.drag.is_none() {
            return;
        }
        if let Some(clip) = self.own_clip()
            && let Some(to) = self.under(&clip["film"], event.position)
            && let Some(drag) = &mut self.footage.drag
        {
            drag[1] = to;
            cx.notify();
        }
    }

    fn dropped(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some([a, b]) = self.footage.drag.take() else {
            return;
        };
        cx.notify();
        if (a[0] - b[0]).hypot(a[1] - b[1]) < 4. {
            return;
        }
        let tool = self.footage.tool;
        self.change_film(
            |film| match tool {
                Tool::Hide => {
                    let (low, high) = (
                        [0, 1].map(|n| a[n].min(b[n])),
                        [0, 1].map(|n| a[n].max(b[n])),
                    );
                    let own =
                        json!({"from": film["from"], "to": film["to"], "low": low, "high": high});
                    if let Some(all) = film["masks"].as_array_mut() {
                        all.push(own);
                    } else {
                        film["masks"] = json!([own]);
                    }
                }
                Tool::Measure => {
                    let far = film["measure"]["far"].as_f64().unwrap_or(1.);
                    film["measure"] = json!({"a": a, "b": b, "far": far});
                }
                Tool::Way => {
                    let way = (a[1] - b[1]).atan2(b[0] - a[0]).to_degrees();
                    film["way"] = json!((way * 10.).round() / 10.);
                }
                _ => {}
            },
            cx,
        );
    }

    fn scrub(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(clip) = self.own_clip() else { return };
        let bar = self.footage.bar.get();
        let part = f32::from(at.x - bar.origin.x) / f32::from(bar.size.width).max(1.);
        let last = whole(&clip["film"]["pictures"]).saturating_sub(1);
        self.footage.picture = (part.clamp(0., 1.) * last as f32).round() as u32;
        self.footage.since = None;
        cx.notify();
    }

    fn step(&mut self, by: i64, cx: &mut Context<Self>) {
        let Some(clip) = self.own_clip() else { return };
        let last = i64::from(whole(&clip["film"]["pictures"])) - 1;
        let next = i64::from(self.footage.picture) + by;
        self.footage.picture = next.clamp(0, last.max(0)) as u32;
        self.footage.since = None;
        cx.notify();
    }

    /// The footage with everything over it, and the strip to go through it.
    pub(super) fn footage(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let Some(clip) = self.own_clip() else {
            return div().flex_1();
        };
        let film = &clip["film"];
        let count = whole(&film["pictures"]).max(1);
        let (from, to) = (whole(&film["from"]), whole(&film["to"]));
        if let Some((since, first)) = self.footage.since {
            let gone = since.elapsed().as_secs_f64() * rate(film);
            self.footage.picture = first + gone as u32;
            if self.footage.picture >= to {
                (self.footage.picture, self.footage.since) = (to, None);
            } else {
                window.request_animation_frame();
            }
        }
        let n = self.footage.picture.min(count - 1);
        let image = self.picture(&clip, n, cx);
        let own = &self.read["clips"][&self.clip];
        let (follows, turns) = {
            let own = text(&self.read["document"]["follows"]);
            let turns = own == "Turn";
            (own, turns)
        };
        let here = own["here"] == true;

        let mut tools = div().flex().flex_none().flex_wrap().gap_1().p_1();
        let mut all = vec![(Tool::Mark, "Mark", "crosshair")];
        if turns {
            all.push((Tool::Pivot, "Pivot", "circle-dot"));
        } else {
            all.push((Tool::Measure, "Measure", "ruler"));
            all.push((Tool::Stands, "Stands", "map-pin"));
        }
        if matches!(follows.as_str(), "Slide" | "Spring") {
            all.push((Tool::Way, "Way out", "move"));
        }
        all.push((Tool::Hide, "Hide", "eye-off"));
        if !all.iter().any(|t| t.0 == self.footage.tool) {
            self.footage.tool = Tool::Mark;
        }
        let tool = self.footage.tool;
        for (at, (one, label, glyph)) in all.into_iter().enumerate() {
            tools = tools.child(
                tool_with_id(
                    &self.kit,
                    ("motions-tool", at),
                    label,
                    glyph,
                    tool == one,
                    true,
                )
                .tab_index(0)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.footage.tool = one;
                    cx.notify();
                })),
            );
        }
        // It keeps its room, so that the footage doesn't move under a click.
        let hint = self.line(tool.hint(), "textDim").h(px(36.)).px_2();

        let list = |value: &Value| -> Vec<(u32, Spot)> {
            let all = value.as_array().into_iter().flatten();
            all.filter_map(|f| Some((whole(&f[0]), spot(&f[1])?)))
                .collect()
        };
        let masks = film["masks"].as_array().into_iter().flatten();
        let over = Over {
            size: Self::size(film),
            image,
            picture: n,
            places: places(&own["seen"]),
            fixes: list(&film["mark"]["fixes"]),
            half: film["mark"]["half"].as_f64().unwrap_or(12.),
            pivot: spot(&film["pivot"]).filter(|_| turns),
            stands: spot(&film["stands"]).filter(|_| !turns),
            way: matches!(follows.as_str(), "Slide" | "Spring")
                .then(|| film["way"].as_f64().unwrap_or_default()),
            measure: spot(&film["measure"]["a"])
                .zip(spot(&film["measure"]["b"]))
                .map(|(a, b)| [a, b]),
            masks: masks
                .filter_map(|m| {
                    let (low, high) = (spot(&m["low"])?, spot(&m["high"])?);
                    Some((whole(&m["from"]), whole(&m["to"]), low, high))
                })
                .collect(),
            drag: self.footage.drag,
            boxed: tool == Tool::Hide,
        };
        let seen = over.places.iter().any(|p| p.0 == n);
        let followed = !over.places.is_empty();
        let strip = Strip {
            count,
            from,
            to,
            at: n,
            seen: over.places.iter().map(|p| p.0).collect(),
            fixes: over.fixes.iter().map(|f| f.0).collect(),
        };
        let (kit, bounds) = (self.kit.clone(), self.footage.bounds.clone());
        let draw = canvas(
            move |rect, _, _| bounds.set(rect),
            move |rect, (), window, cx| {
                window.with_content_mask(Some(ContentMask { bounds: rect }), |window| {
                    paint(&over, &kit, rect, window, cx);
                });
            },
        )
        .absolute()
        .size_full();
        let (kit, bar) = (self.kit.clone(), self.footage.bar.clone());
        let along = canvas(
            move |rect, _, _| bar.set(rect),
            move |rect, (), window, _| strip.paint(&kit, rect, window),
        )
        .absolute()
        .size_full();
        let playing = self.footage.since.is_some();
        let state = match (here, followed, seen) {
            (false, ..) => "its pictures aren't on this computer",
            (_, false, _) => "not followed yet",
            (_, _, true) => "the mark was seen",
            (_, _, false) => "the mark wasn't seen",
        };
        let second = second_of(film, n);
        let status = format!(
            "Picture {} of {count}, {second:.3} s from the start: {state}.",
            n + 1
        );
        let steps = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .p_1()
            .child(
                self.button("motions-before", "Back", "chevron-left", cx, |this, cx| {
                    this.step(-1, cx);
                }),
            )
            .child(self.button(
                "motions-run",
                if playing { "Stop" } else { "Play it" },
                if playing { "square" } else { "play" },
                cx,
                move |this, cx| {
                    this.footage.since = match this.footage.since {
                        Some(_) => None,
                        None => {
                            let own = this.footage.picture;
                            let first = if (from..to).contains(&own) { own } else { from };
                            Some((Instant::now(), first))
                        }
                    };
                    cx.notify();
                },
            ))
            .child(
                self.button("motions-after", "On", "chevron-right", cx, |this, cx| {
                    this.step(1, cx);
                }),
            )
            .child(
                div()
                    .id("motions-strip")
                    .role(Role::Slider)
                    .aria_label("Which picture is shown")
                    .relative()
                    .flex_1()
                    .h(px(26.))
                    .cursor_pointer()
                    .child(along)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, e: &MouseDownEvent, _, cx| this.scrub(e.position, cx)),
                    )
                    .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                        if e.pressed_button == Some(MouseButton::Left) {
                            this.scrub(e.position, cx);
                        }
                    })),
            );
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h(px(190.))
            .child(tools)
            .child(hint)
            .child(
                div()
                    .id("motions-footage")
                    .role(Role::Image)
                    .aria_label(status.clone())
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .bg(self.kit.c("window"))
                    .cursor(CursorStyle::Crosshair)
                    .child(draw)
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::click))
                    .on_mouse_move(cx.listener(Self::dragged))
                    .on_mouse_up(MouseButton::Left, cx.listener(Self::dropped))
                    .on_mouse_up_out(MouseButton::Left, cx.listener(Self::dropped)),
            )
            .child(steps)
            .child(self.line(status, "textDim").px_2().pb_1())
    }

    // ── What is said about it ───────────────────────────────────────────

    fn small(
        &self,
        id: impl Into<ElementId>,
        label: &'static str,
        glyph: &str,
        cx: &Context<Self>,
        change: impl Fn(&mut Value, u32) + 'static,
    ) -> Stateful<Div> {
        self.button(id, label, glyph, cx, move |this, cx| {
            this.finish_fields(cx);
            let n = this.footage.picture;
            this.inputs.clear();
            this.change_film(|film| change(film, n), cx);
        })
    }

    pub(super) fn one_clip(
        &mut self,
        out: &mut Vec<AnyElement>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(clip) = self.own_clip() else { return };
        let (film, own) = (clip["film"].clone(), self.read["clips"][&self.clip].clone());
        let follows = text(&self.read["document"]["follows"]);
        let turns = follows == "Turn";
        out.push(
            self.line(
                format!(
                    "{}: {} pictures of {} by {}. They stay on this computer, out of Git and out of any game.",
                    text(&film["name"]), film["pictures"], film["size"][0], film["size"][1]
                ),
                "textDim",
            )
            .into_any_element(),
        );
        if let Some(why) = self.read["allowed"].as_str() {
            out.push(self.line(format!("{why}."), "warning").into_any_element());
        }
        if own["here"] != true {
            out.push(
                self.line("Its pictures aren't on this computer. What was followed in it still counts. Add the same clip again to change that.", "warning")
                    .into_any_element(),
            );
        }
        if self.trials().is_empty() {
            let kind = self.combo(
                "follows",
                "It shows",
                &follows,
                pages::kinds(),
                170.,
                window,
                cx,
            );
            out.push(self.labeled("It shows", kind).into_any_element());
        }

        out.push(self.head("When").into_any_element());
        let (filed, real) = (figure(&film["rate"]), figure(&film["real"]));
        let usual = match film["rate"].as_f64() {
            Some(r) if r > 0. => format!("{filed}, as the file has it"),
            _ => "The pictures don't say".into(),
        };
        out.push(self.row("clip:real", "Pictures a second", &real, &usual, window, cx));
        for (key, label, here, id) in [
            ("from", "Starts in picture", "This one", "motions-from"),
            ("to", "Ends in picture", "This one", "motions-to"),
        ] {
            let value = format!("{}", whole(&film[key]) + 1);
            let input = self.input(&format!("clip:{key}"), label, &value, "", 80., window, cx);
            let button = self.small(id, here, "map-pin", cx, move |film, n| film[key] = json!(n));
            let both = div().flex().gap_1().child(input).child(button);
            out.push(self.labeled(label, both).into_any_element());
        }
        let held = film["held"] == true;
        let mark = self.mark(
            "motions-held".into(),
            "Held still at first",
            held,
            cx,
            move |this, cx| {
                this.change_film(|film| film["held"] = json!(!held), cx);
            },
        );
        out.push(self.labeled("Held still at first", mark).into_any_element());

        out.push(self.head("The mark").into_any_element());
        let half = figure(&film["mark"]["half"]);
        out.push(self.row("clip:half", "Half as wide as, px", &half, "12", window, cx));
        let fixes: Vec<u32> = film["mark"]["fixes"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|f| whole(&f[0]))
            .collect();
        let line = if fixes.is_empty() {
            "Nothing is marked yet: click it in the footage.".to_string()
        } else {
            let all: Vec<String> = fixes.iter().map(|n| (n + 1).to_string()).collect();
            format!("Put there by hand in picture {}.", all.join(", "))
        };
        out.push(self.line(line, "textDim").into_any_element());
        if fixes.contains(&self.footage.picture) {
            let gone = self.small(
                "motions-unfix",
                "Take it out of this picture",
                "x",
                cx,
                |film, n| {
                    if let Some(all) = film["mark"]["fixes"].as_array_mut() {
                        all.retain(|f| f[0] != n);
                    }
                },
            );
            out.push(div().flex().flex_none().child(gone).into_any_element());
        }

        if turns {
            out.push(self.head("How it turns").into_any_element());
            if film["pivot"].is_null() {
                out.push(
                    self.line("Pick Pivot and click what it turns about.", "warning")
                        .into_any_element(),
                );
            }
            let hangs = figure(&film["hangs"]);
            out.push(self.row("clip:hangs", "Straight down is, °", &hangs, "0", window, cx));
            let clockwise = film["clockwise"] == true;
            let mark = self.mark(
                "motions-clockwise".into(),
                "Out is clockwise",
                clockwise,
                cx,
                move |this, cx| this.change_film(|f| f["clockwise"] = json!(!clockwise), cx),
            );
            out.push(self.labeled("Out is clockwise", mark).into_any_element());
        } else {
            out.push(self.head("How large it is").into_any_element());
            if film["measure"].is_null() {
                out.push(
                    self.line("Nobody knows yet: pick Measure and drag over something whose size you know.", "warning")
                        .into_any_element(),
                );
            } else {
                let far = figure(&film["measure"]["far"]);
                out.push(self.row("clip:far", "The line is, m", &far, "1", window, cx));
            }
            if follows != "Height" {
                let way = figure(&film["way"]);
                out.push(self.row("clip:way", "Out is, ° up from right", &way, "0", window, cx));
            }
        }

        let masks = film["masks"].as_array().cloned().unwrap_or_default();
        if !masks.is_empty() {
            out.push(
                self.head("Hidden, from picture to picture")
                    .into_any_element(),
            );
        }
        for (n, mask) in masks.iter().enumerate() {
            let mut line = div()
                .flex()
                .gap_1()
                .child(div().w(px(60.)).child(format!("Box {}", n + 1)));
            for key in ["from", "to"] {
                let value = format!("{}", whole(&mask[key]) + 1);
                let path = format!("clip:mask-{key}:{n}");
                let label = format!("Box {} {key} picture", n + 1);
                line = line.child(self.input(&path, &label, &value, "", 60., window, cx));
            }
            let gone = self.small(
                ("motions-unhide", n),
                "Take out",
                "x",
                cx,
                move |film, _| {
                    if let Some(all) = film["masks"].as_array_mut() {
                        all.remove(n);
                    }
                },
            );
            out.push(
                line.flex_none()
                    .items_center()
                    .child(gone)
                    .into_any_element(),
            );
        }

        if follows != "Slide" {
            self.hits(&film, out, cx);
        }
        self.followed(&clip, &own, out, cx);

        let gone = self.button(
            "motions-clip-gone",
            "Take this clip out",
            "trash",
            cx,
            |this, cx| {
                let mut clips = this.clips();
                clips.retain(|c| c["id"] != *this.clip);
                this.clip.clear();
                this.inputs.clear();
                this.change(json!({"clips": clips}), cx);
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

    fn hits(&mut self, film: &Value, out: &mut Vec<AnyElement>, cx: &mut Context<Self>) {
        out.push(self.head("When it hits something").into_any_element());
        let by_hand = film["hits"].as_array().map(|all| {
            let all: Vec<String> = all.iter().map(|n| (whole(n) + 1).to_string()).collect();
            match all.is_empty() {
                true => "Never, as you said.".to_string(),
                false => format!("In picture {}, as you said.", all.join(", ")),
            }
        });
        let own = by_hand.is_some();
        let line = by_hand.unwrap_or_else(|| {
            "Told from where it turns back sharply. Say it yourself where that is wrong.".into()
        });
        out.push(self.line(line, "textDim").into_any_element());
        let toggle = self.small(
            "motions-hit",
            "It does here, or not",
            "zap",
            cx,
            |film, n| {
                let mut all: Vec<u32> = film["hits"]
                    .as_array()
                    .map(|all| all.iter().map(whole).collect())
                    .unwrap_or_default();
                match all.iter().position(|a| *a == n) {
                    Some(at) => {
                        all.remove(at);
                    }
                    None => all.push(n),
                }
                all.sort_unstable();
                film["hits"] = json!(all);
            },
        );
        let mut buttons = div().flex().flex_none().flex_wrap().gap_1().child(toggle);
        if own {
            buttons = buttons.child(self.small(
                "motions-unhit",
                "Tell from the track",
                "undo-2",
                cx,
                |film, _| {
                    film["hits"] = Value::Null;
                },
            ));
        } else {
            buttons =
                buttons.child(
                    self.small("motions-nohit", "It never does", "x", cx, |film, _| {
                        film["hits"] = json!([]);
                    }),
                );
        }
        out.push(buttons.into_any_element());
    }

    /// The button that follows it, and what came of that.
    fn followed(
        &mut self,
        clip: &Value,
        own: &Value,
        out: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) {
        out.push(self.head("Follow it").into_any_element());
        if self.following() {
            let (n, of) = (&self.progress["plays"], &self.progress["most"]);
            let line = match n.as_u64() {
                Some(n) => format!("Following the mark: {n} of {of} pictures"),
                None => "Following the mark".into(),
            };
            out.push(self.line(format!("{line}."), "textDim").into_any_element());
            let stop = self.button("motions-unfollow", "Stop", "square", cx, |this, cx| {
                this.ask("stop_motion_match", json!({}), None, cx);
            });
            out.push(div().flex().flex_none().child(stop).into_any_element());
            return;
        }
        if let Some(why) = own["trouble"].as_str() {
            out.push(self.line(format!("{why}."), "warning").into_any_element());
        } else {
            let go = self.button(
                "motions-follow",
                "Follow the mark",
                "route",
                cx,
                Self::follow,
            );
            out.push(div().flex().flex_none().child(go).into_any_element());
        }
        let seen = &own["seen"];
        if seen.is_null() {
            return;
        }
        if own["stale"] == true {
            out.push(
                self.line(
                    "You changed something since it was followed: follow it again.",
                    "warning",
                )
                .into_any_element(),
            );
        }
        let count = |key: &str| seen[key].as_array().map_or(0, Vec::len);
        let (had, lost) = (count("places"), count("lost"));
        let line = match lost {
            0 => format!("Seen in all {had} pictures."),
            _ => format!("Seen in {had} pictures and not in {lost}. Nothing is made up for those."),
        };
        out.push(self.line(line, "text").into_any_element());
        for sign in seen["signs"].as_array().into_iter().flatten() {
            let tone = if sign["stops"] == true {
                "danger"
            } else {
                "textDim"
            };
            out.push(
                self.line(format!("{}.", text(&sign["says"])), tone)
                    .into_any_element(),
            );
        }
        let trial = text(&clip["trial"]);
        if let Some(one) = self.trials().into_iter().find(|t| t["id"] == *trial) {
            let name = text(&one["name"]);
            out.push(
                self.line(format!("It is the trial {name} of this example."), "text")
                    .into_any_element(),
            );
            let open = self.button(
                "motions-to-trial",
                "Open the trial",
                "activity",
                cx,
                move |this, cx| {
                    this.clip.clear();
                    this.trial.clone_from(&trial);
                    this.inputs.clear();
                    this.graph.begin(cx);
                },
            );
            out.push(div().flex().flex_none().child(open).into_any_element());
        }
    }
}

/// The strip under the footage: the part that counts, and where the mark was
/// seen and put.
struct Strip {
    count: u32,
    from: u32,
    to: u32,
    at: u32,
    seen: Vec<u32>,
    fixes: Vec<u32>,
}

impl Strip {
    fn paint(&self, kit: &Kit, rect: Bounds<Pixels>, window: &mut Window) {
        let wide = f32::from(rect.size.width);
        let x = |n: f64| rect.origin.x + px((n / f64::from(self.count)) as f32 * wide);
        let mut block = |a: f64, b: f64, low: f32, high: f32, tone: Hsla| {
            let own = Bounds::from_corners(
                point(x(a), rect.origin.y + px(low)),
                point(x(b).max(x(a) + px(1.)), rect.origin.y + px(high)),
            );
            window.paint_quad(fill(own, tone));
        };
        block(0., f64::from(self.count), 11., 15., kit.c("borderSoft"));
        let (from, to) = (f64::from(self.from), f64::from(self.to) + 1.);
        block(from, to, 9., 17., kit.c("textDim").opacity(0.5));
        for n in &self.seen {
            let n = f64::from(*n);
            block(n, n + 1., 9., 17., kit.c("accent"));
        }
        for n in &self.fixes {
            let n = f64::from(*n) + 0.5;
            block(n, n, 4., 22., kit.c("warning"));
        }
        let at = f64::from(self.at) + 0.5;
        block(at, at, 1., 25., kit.c("text"));
    }
}

fn paint(over: &Over, kit: &Kit, rect: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
    let (corner, scale) = lie(rect, over.size);
    let to = |at: &Spot| corner + point(px((at[0] * scale) as f32), px((at[1] * scale) as f32));
    if let Some(image) = &over.image {
        let whole = Bounds::from_corners(corner, to(&over.size));
        let _ = window.paint_image(whole, whole, px(0.).into(), image.clone(), 0, false);
    }
    let (accent, warning, text) = (kit.c("accent"), kit.c("warning"), kit.c("text"));
    let mut part = vec![];
    let mut last = None;
    for (n, at) in &over.places {
        // Nothing is drawn through pictures it wasn't seen in.
        if last.is_some_and(|l: u32| *n != l + 1) {
            graph::line(part.drain(..), 2., accent, window);
        }
        part.push(to(at));
        last = Some(*n);
    }
    graph::line(part.into_iter(), 2., accent, window);
    let now = over.places.iter().find(|p| p.0 == over.picture);
    let fix = over.fixes.iter().find(|p| p.0 == over.picture);
    let half = (over.half * scale) as f32;
    if let Some((_, at)) = now {
        graph::dot(to(at), half, gpui::transparent_black(), accent, window);
        graph::dot(to(at), 2.5, accent, accent, window);
        if let Some(pivot) = &over.pivot {
            graph::line([to(pivot), to(at)].into_iter(), 1.5, accent, window);
        }
    }
    if let Some((_, at)) = fix {
        graph::dot(to(at), half, gpui::transparent_black(), warning, window);
        graph::dot(to(at), 2.5, warning, warning, window);
    }
    let cross = |at: &Spot, name: &str, tone: Hsla, window: &mut Window, cx: &mut App| {
        let (at, by) = (to(at), px(7.));
        for way in [point(by, px(0.)), point(px(0.), by)] {
            graph::line([at - way, at + way].into_iter(), 2., tone, window);
        }
        graph::word(name.into(), at + point(px(9.), px(-6.)), tone, window, cx);
    };
    if let Some(pivot) = &over.pivot {
        cross(pivot, "Pivot", warning, window, cx);
    }
    if let Some(stands) = &over.stands {
        cross(stands, "Stands here", warning, window, cx);
    }
    if let Some([a, b]) = &over.measure {
        graph::line([to(a), to(b)].into_iter(), 2., text, window);
        graph::dot(to(a), 3., text, text, window);
        graph::dot(to(b), 3., text, text, window);
    }
    if let (Some(way), Some((_, at))) = (over.way, over.places.first().or(over.fixes.first())) {
        let (sin, cos) = (way.to_radians() as f32).sin_cos();
        let (at, by) = (to(at), point(px(36. * cos), px(-36. * sin)));
        graph::line([at, at + by].into_iter(), 1.5, warning, window);
        graph::dot(at + by, 3., warning, warning, window);
    }
    let boxed = |low: &Spot, high: &Spot, tone: Hsla, window: &mut Window| {
        let own = Bounds::from_corners(to(low), to(high));
        window.paint_quad(quad(
            own,
            px(0.),
            tone.opacity(0.25),
            px(1.),
            tone,
            BorderStyle::Dashed,
        ));
    };
    for (from, until, low, high) in &over.masks {
        let tone = if (from..=until).contains(&&over.picture) {
            "danger"
        } else {
            "textDim"
        };
        boxed(low, high, kit.c(tone), window);
    }
    if let Some([a, b]) = &over.drag {
        if over.boxed {
            let low = [0, 1].map(|n| a[n].min(b[n]));
            let high = [0, 1].map(|n| a[n].max(b[n]));
            boxed(&low, &high, kit.c("danger"), window);
        } else {
            graph::line([to(a), to(b)].into_iter(), 2., warning, window);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{picture_at, second_of};
    use serde_json::json;

    #[test]
    fn pictures_and_seconds_go_both_ways() {
        let film = json!({"rate": 30.0, "from": 8, "to": 104, "pictures": 105});
        assert!((second_of(&film, 38) - 1.0).abs() < 1e-9);
        assert_eq!((picture_at(&film, 1.0), picture_at(&film, 99.)), (38, 104));
        // A slow one: 240 in the world, played at 30.
        let slow = json!({"rate": 30.0, "real": 240.0, "from": 0, "to": 480});
        assert_eq!(picture_at(&slow, 1.0), 240);
        let uneven = json!({"rate": 10.0, "times": [0.0, 0.1, 0.35, 0.4], "from": 1, "to": 3});
        assert!((second_of(&uneven, 2) - 0.25).abs() < 1e-9);
        assert_eq!(picture_at(&uneven, 0.24), 2);
    }
}
