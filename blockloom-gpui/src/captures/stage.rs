//! The picture in the middle: a photo with its marks, or what was worked
//! out, turned about and picked in.
use super::*;
use base64::Engine as _;
use image::Frame;
use std::cell::Cell;
use std::sync::Arc;

/// What a click in the picture does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Tool {
    #[default]
    Look,
    Mark,
    Opening,
    Box,
}

/// From where, and how, what was worked out is looked at.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Look {
    pub mode: String,
    pub shot: Option<String>,
    yaw: f64,
    pitch: f64,
    far: f64,
    at: Option<[f64; 3]>,
}

impl Default for Look {
    fn default() -> Self {
        Self {
            mode: "look".into(),
            shot: None,
            yaw: 35.,
            pitch: 40.,
            far: 0.9,
            at: None,
        }
    }
}

/// The part of a photo that is shown: its middle, and how much closer than
/// all of it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Zoom {
    middle: [f64; 2],
    by: f64,
}

/// A picture that came back.
struct Shown {
    image: Arc<RenderImage>,
    size: [f64; 2],
    /// Pixels of the picture to one of the photo, and the photo's corner.
    fit: f64,
    corner: [f64; 2],
    photo: [f64; 2],
    shot: String,
}

#[derive(Default)]
pub(super) struct Stage {
    pub tool: Tool,
    pub look: Look,
    zoom: Option<Zoom>,
    shown: Option<Shown>,
    /// What was last asked for.
    asked: Value,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    /// Where a press began, where it is now and whether it went anywhere.
    drag: Option<(Point<Pixels>, Point<Pixels>, bool)>,
}

pub(super) fn modes() -> form::Options {
    [
        ("look", "How it looks"),
        ("support", "What it rests on"),
        ("pieces", "Its pieces"),
        ("solids", "What stops a body"),
        ("splats", "Splats, only to look at"),
    ]
    .map(|(a, b)| (a.to_string(), b.to_string()))
    .to_vec()
}

fn pair(value: &Value) -> [f64; 2] {
    [0, 1].map(|n| value[n].as_f64().unwrap_or_default())
}

fn picture(png: &str) -> Option<Arc<RenderImage>> {
    picture_of(&base64::engine::general_purpose::STANDARD.decode(png).ok()?)
}

/// A picture file, ready to be drawn.
pub(crate) fn picture_of(bytes: &[u8]) -> Option<Arc<RenderImage>> {
    let mut rgba = image::load_from_memory(bytes).ok()?.into_rgba8();
    // Drawn as blue, green, red.
    rgba.pixels_mut().for_each(|p| p.0.swap(0, 2));
    Some(Arc::new(RenderImage::new(vec![Frame::new(rgba)])))
}

impl Stage {
    pub fn clear(&mut self, cx: &mut App) {
        if let Some(old) = self.shown.take() {
            cx.drop_image(old.image, None);
        }
        self.asked = Value::Null;
        self.zoom = None;
        self.look = Look {
            mode: std::mem::take(&mut self.look.mode),
            ..Look::default()
        };
    }

    pub fn failed(&mut self) {
        self.asked = Value::Null;
    }

    /// How the picture lies in the panel: its corner and its scale.
    fn lie(&self) -> Option<([f64; 2], f64)> {
        let shown = self.shown.as_ref()?;
        let size = self.bounds.get().size;
        let size = [size.width, size.height].map(|v| f64::from(f32::from(v)));
        let scale = (size[0] / shown.size[0]).min(size[1] / shown.size[1]);
        let corner = [0, 1].map(|a| (size[a] - shown.size[a] * scale) / 2.);
        Some((corner, scale))
    }

    /// The pixel of the picture that is under the pointer.
    fn under(&self, at: Point<Pixels>) -> Option<[f64; 2]> {
        let (corner, scale) = self.lie()?;
        let own = at - self.bounds.get().origin;
        let own = [own.x, own.y].map(|v| f64::from(f32::from(v)));
        let px = [0, 1].map(|a| (own[a] - corner[a]) / scale);
        let size = self.shown.as_ref()?.size;
        (0..2).all(|a| px[a] >= 0. && px[a] < size[a]).then_some(px)
    }
}

impl CapturesPanel {
    pub(super) fn viewpoints(&self) -> form::Options {
        let mut out = vec![(String::new(), "From around it".to_string())];
        let shots = self.read["document"]["shots"].as_array();
        let placed = shots.into_iter().flatten().filter(|s| !s["pose"].is_null());
        out.extend(placed.map(|s| (text(&s["id"]), format!("From {}", text(&s["id"])))));
        out
    }

    /// The shot whose photo is shown, on the page of photos.
    pub(super) fn photo(&self) -> Option<String> {
        let shots = self.read["document"]["shots"].as_array()?;
        let has = |id: &str| shots.iter().any(|s| s["id"] == id && !s["photo"].is_null());
        let last = self.stage.shown.as_ref().map(|s| s.shot.clone());
        match &self.pick {
            Pick::Shot(id) => Some(id.clone()).filter(|id| has(id)),
            _ => last.filter(|id| has(id)).or_else(|| {
                shots
                    .iter()
                    .find(|s| !s["photo"].is_null())
                    .map(|s| text(&s["id"]))
            }),
        }
    }

    /// Asks for the picture that ought to be shown, if it isn't there.
    pub(super) fn look_again(&mut self, cx: &mut Context<Self>) {
        let size = self.stage.bounds.get().size;
        let size = [size.width, size.height].map(|v| f32::from(v) as u32);
        if !self.shown || size[0] < 24 || size[1] < 24 || self.waiting(|w| *w == Wait::View) {
            return;
        }
        let want = match self.page {
            Page::Shots => {
                let Some(shot) = self.photo() else { return };
                let mut look = json!({"mode": "photo", "shot": shot, "size": size});
                let photo = self.stage.shown.as_ref().filter(|s| s.shot == shot);
                if let Some((zoom, photo)) = self.stage.zoom.zip(photo.map(|s| s.photo)) {
                    let wide = [0, 1].map(|a| photo[a] / zoom.by / 2.);
                    let middle = [0, 1].map(|a| zoom.middle[a].clamp(wide[a], photo[a] - wide[a]));
                    look["part"] = json!([
                        middle[0] - wide[0],
                        middle[1] - wide[1],
                        middle[0] + wide[0],
                        middle[1] + wide[1],
                    ]);
                }
                look
            }
            Page::Pieces if self.fresh() => {
                let look = &self.stage.look;
                // A smaller one keeps up with the hand.
                let turning = self.stage.drag.is_some();
                let size = size.map(|v| if turning { v / 2 } else { v });
                json!({
                    "mode": look.mode, "shot": look.shot, "size": size, "yaw": look.yaw,
                    "pitch": look.pitch, "far": look.far, "at": look.at,
                    "piece": match &self.pick { Pick::Piece(id) => Some(id), _ => None },
                    "revision": self.report["revision"],
                })
            }
            _ => return,
        };
        if self.stage.asked != want {
            self.stage.asked = want.clone();
            let mut look = want;
            if let Some(look) = look.as_object_mut() {
                look.remove("revision");
            }
            self.ask_open("view_capture", json!({"look": look}), Some(Wait::View), cx);
        }
    }

    pub(super) fn seen(&mut self, answer: &Value, cx: &mut Context<Self>) {
        if !answer["pick"].is_null() || answer["picked"] == true {
            self.picked(&answer["pick"], cx);
        }
        let image = answer["png"].as_str().and_then(picture);
        if let Some(image) = image {
            let photo = self.stage.asked["mode"] == "photo";
            let shot = if photo {
                text(&self.stage.asked["shot"])
            } else {
                String::new()
            };
            let part = &self.stage.asked["part"];
            let next = Shown {
                image,
                size: pair(&answer["size"]),
                fit: answer["fit"].as_f64().unwrap_or(1.),
                corner: pair(part),
                photo: pair(&answer["photo"]),
                shot,
            };
            if let Some(old) = self.stage.shown.replace(next) {
                cx.drop_image(old.image, None);
            }
        }
        // It may have been turned further meanwhile.
        self.look_again(cx);
    }

    /// Acts on what a click in the picture met.
    fn picked(&mut self, met: &Value, cx: &mut Context<Self>) {
        let doc = &self.read["document"];
        let tool = std::mem::take(&mut self.stage.tool);
        match tool {
            Tool::Opening => {
                let along = pair(&met["along"]);
                if met["along"].is_null() {
                    self.refused = Some("An opening goes in a wall, floor or ceiling: click one, or say first that the piece is flat".into());
                    return;
                }
                let at = [(along[0] - 0.45).max(0.0), 0.0].map(|v| (v * 100.).round() / 100.);
                let one = json!({
                    "id": form::fresh(doc, "opening"), "shape": "Opening",
                    "piece": met["piece"], "at": at, "size": [0.9, 2.0],
                });
                let change = form::with(doc, "added", one);
                self.pick = Pick::Piece(text(&met["piece"]));
                self.change(change, cx);
            }
            Tool::Box => {
                let at = met["at"].as_array().map(|at| {
                    let n = |a: usize| at[a].as_f64().unwrap_or_default();
                    [n(0), n(1) + 0.25, n(2)]
                });
                let Some(at) = at else { return };
                let id = form::fresh(doc, "box");
                let one = json!({
                    "id": id, "name": "", "shape": "Box", "at": at, "size": [0.5, 0.5, 0.5],
                    "role": "Fixture",
                });
                let change = form::with(doc, "added", one);
                self.pick = Pick::Piece(id);
                self.change(change, cx);
            }
            _ => {
                if let Some(piece) = met["piece"].as_str() {
                    self.take(Pick::Piece(piece.into()), true, cx);
                }
            }
        }
        cx.notify();
    }

    /// Looks at the picked piece from nearby.
    pub(super) fn centre(&mut self, cx: &mut Context<Self>) {
        let Pick::Piece(id) = &self.pick else { return };
        let mut all = self.report["pieces"].as_array().into_iter().flatten();
        if let Some(p) = all.find(|p| p["id"] == id.as_str()) {
            let n = |key: &str, a: usize| p[key][a].as_f64().unwrap_or_default();
            self.stage.look.at = Some([0, 1, 2].map(|a| (n("lo", a) + n("hi", a)) / 2.));
            self.stage.look.shot = None;
            self.stage.look.far = 0.45;
            self.look_again(cx);
        }
    }

    fn press(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_fields(cx);
        self.focus.focus(window, cx);
        self.stage.drag = Some((event.position, event.position, false));
    }

    fn moved(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some((from, last, went)) = self.stage.drag else {
            return;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            self.stage.drag = None;
            return;
        }
        let by = event.position - last;
        let by = [by.x, by.y].map(|v| f64::from(f32::from(v)));
        let far = event.position - from;
        let went = went || f32::from(far.x).hypot(f32::from(far.y)) > 4.;
        self.stage.drag = Some((from, event.position, went));
        if !went {
            return;
        }
        match self.page {
            Page::Shots => {
                let scale = self.stage.lie().map_or(1., |(_, scale)| scale);
                if let (Some(zoom), Some(shown)) = (&mut self.stage.zoom, &self.stage.shown) {
                    for (middle, by) in zoom.middle.iter_mut().zip(by) {
                        *middle -= by / scale / shown.fit;
                    }
                }
            }
            _ => {
                let look = &mut self.stage.look;
                look.shot = None;
                look.yaw = (look.yaw - by[0] * 0.4).rem_euclid(360.);
                look.pitch = (look.pitch + by[1] * 0.4).clamp(-85., 89.);
            }
        }
        self.look_again(cx);
        cx.notify();
    }

    fn release(&mut self, event: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some((_, _, went)) = self.stage.drag.take() else {
            return;
        };
        if went {
            self.look_again(cx);
            return;
        }
        let Some(px) = self.stage.under(event.position) else {
            return;
        };
        let Some(shown) = &self.stage.shown else {
            return;
        };
        if self.page == Page::Shots {
            let at = [0, 1].map(|a| shown.corner[a] + px[a] / shown.fit);
            if self.stage.tool == Tool::Mark {
                let shot = shown.shot.clone();
                let (id, change) = form::click(&self.read["document"], &self.pick, &shot, at);
                self.inputs.clear();
                self.pick = Pick::Mark(id);
                self.change(change, cx);
            } else if let Some(id) = self.near(at) {
                self.take(Pick::Mark(id), false, cx);
            }
        } else if self.page == Page::Pieces && !self.waiting(|w| *w == Wait::View) {
            let mut look = self.stage.asked.clone();
            if let Some(look) = look.as_object_mut() {
                look.remove("revision");
            }
            look["pick"] = json!(px);
            look["size"] = json!(shown.size.map(|v| v as u32));
            self.ask_open("view_capture", json!({"look": look}), Some(Wait::View), cx);
        }
    }

    /// The mark that was seen nearest this spot of the shown photo.
    fn near(&self, at: [f64; 2]) -> Option<String> {
        let (_, scale) = self.stage.lie()?;
        let fit = self.stage.shown.as_ref()?.fit;
        let far = |m: &[f64; 2]| (m[0] - at[0]).hypot(m[1] - at[1]) * fit * scale;
        let marks = self.marks().into_iter();
        let near = marks.min_by(|a, b| far(&a.2).total_cmp(&far(&b.2)))?;
        (far(&near.2) < 12.).then_some(near.0)
    }

    /// The marks in the shown photo: id, name and place in it.
    fn marks(&self) -> Vec<(String, String, [f64; 2])> {
        let Some(shown) = &self.stage.shown else {
            return vec![];
        };
        let marks = self.read["document"]["marks"].as_array();
        let mut out = vec![];
        for mark in marks.into_iter().flatten() {
            for seen in mark["seen"].as_array().into_iter().flatten() {
                if seen[0] == shown.shot.as_str() {
                    let name = form::title(&mark["name"], &mark["id"]);
                    out.push((text(&mark["id"]), name, pair(&seen[1])));
                }
            }
        }
        out
    }

    fn closer(&mut self, by: f64, at: Point<Pixels>, cx: &mut Context<Self>) {
        match self.page {
            Page::Shots => {
                let under = self.stage.under(at);
                let Some((shown, px)) = self.stage.shown.as_ref().zip(under) else {
                    return;
                };
                let at = [0, 1].map(|a| shown.corner[a] + px[a] / shown.fit);
                let half = [0, 1].map(|a| shown.photo[a] / 2.);
                let old = self.stage.zoom.unwrap_or(Zoom {
                    middle: half,
                    by: 1.,
                });
                let next = (old.by * by).clamp(1., 24.);
                // What is under the pointer stays there.
                let middle = [0, 1].map(|a| at[a] + (old.middle[a] - at[a]) * old.by / next);
                self.stage.zoom = (next > 1.001).then_some(Zoom { middle, by: next });
            }
            _ => {
                self.stage.look.shot = None;
                self.stage.look.far = (self.stage.look.far / by).clamp(0.05, 4.);
            }
        }
        self.look_again(cx);
        cx.notify();
    }

    fn tool(
        &self,
        id: &'static str,
        label: &'static str,
        glyph: &str,
        tool: Tool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let on = self.stage.tool == tool;
        tool_with_id(&self.kit, id, label, glyph, on, true)
            .tab_index(0)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.stage.tool = if on { Tool::Look } else { tool };
                cx.notify();
            }))
    }

    pub(super) fn stage(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let photos = self.page == Page::Shots;
        let mut tools = div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap_1()
            .p_1();
        if photos {
            let label = match self.pick {
                Pick::Mark(_) => "Click where it is",
                _ => "Mark a spot",
            };
            tools = tools.child(self.tool("captures-mark", label, "crosshair", Tool::Mark, cx));
        } else {
            let (mode, shot) = (
                self.stage.look.mode.clone(),
                self.stage.look.shot.clone().unwrap_or_default(),
            );
            let modes = self.combo("mode", "Show", &mode, modes(), 170., window, cx);
            let from = self.viewpoints();
            let from = self.combo("from", "From where", &shot, from, 140., window, cx);
            let centre = self.button("captures-centre", "Look at it", "locate", cx, Self::centre);
            tools = tools
                .child(modes)
                .child(from)
                .child(centre)
                .child(self.tool(
                    "captures-opening",
                    "Cut an opening",
                    "door-open",
                    Tool::Opening,
                    cx,
                ))
                .child(self.tool("captures-box", "Add a box", "box", Tool::Box, cx));
        }
        let hint = match (photos, self.stage.tool) {
            (true, Tool::Mark) => "Click a spot you can also tell in other photos",
            (true, _) => "Scroll to look closer",
            (_, Tool::Opening) => "Click the wall where the opening is",
            (_, Tool::Box) => "Click where something stands that nobody saw",
            _ => "Drag to turn it, scroll to come closer, click a piece",
        };
        tools = tools.child(self.line(hint, "textDim"));

        let bounds = self.stage.bounds.clone();
        let (panel, image) = (
            cx.entity(),
            self.stage.shown.as_ref().map(|s| (s.image.clone(), s.size)),
        );
        let draw = canvas(
            move |rect, _, cx| {
                if bounds.replace(rect).size != rect.size {
                    cx.defer(move |cx| panel.update(cx, |p, cx| p.look_again(cx)));
                }
            },
            move |rect, (), window, _| {
                let Some((image, size)) = image else { return };
                let own = [rect.size.width, rect.size.height].map(|v| f64::from(f32::from(v)));
                let scale = (own[0] / size[0]).min(own[1] / size[1]);
                let wide = size.map(|v| v * scale);
                let corner = point(
                    px(((own[0] - wide[0]) / 2.) as f32),
                    px(((own[1] - wide[1]) / 2.) as f32),
                );
                let place = Bounds {
                    origin: rect.origin + corner,
                    size: gpui::size(px(wide[0] as f32), px(wide[1] as f32)),
                };
                window.with_content_mask(Some(ContentMask { bounds: rect }), |window| {
                    let _ = window.paint_image(place, place, px(0.).into(), image, 0, false);
                });
            },
        )
        .absolute()
        .size_full();
        let mut dots = vec![];
        if photos && let Some((corner, scale)) = self.stage.lie() {
            let shown = self.stage.shown.as_ref();
            for (id, name, at) in self.marks() {
                let Some(shown) = shown else { continue };
                let on = [0, 1].map(|a| (at[a] - shown.corner[a]) * shown.fit);
                if (0..2).any(|a| on[a] < 0. || on[a] > shown.size[a]) {
                    continue;
                }
                let [x, y] = [0, 1].map(|a| (corner[a] + on[a] * scale) as f32);
                let own = self.pick == Pick::Mark(id);
                let tone = self.kit.c(if own { "accent" } else { "warning" });
                dots.push(
                    div()
                        .absolute()
                        .left(px(x - 5.))
                        .top(px(y - 5.))
                        .flex()
                        .gap_1()
                        .child(
                            div()
                                .size(px(10.))
                                .rounded_full()
                                .border_2()
                                .border_color(tone),
                        )
                        .child(
                            div()
                                .px_1()
                                .rounded(px(3.))
                                .bg(self.kit.c("panel"))
                                .text_size(px(10.))
                                .child(name),
                        ),
                );
            }
        }
        let stage = div()
            .id("captures-stage")
            .role(Role::Image)
            .aria_label(if photos {
                "The photo"
            } else {
                "What was worked out"
            })
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .bg(self.kit.c("window"))
            .cursor(match self.stage.tool {
                Tool::Look => CursorStyle::OpenHand,
                _ => CursorStyle::Crosshair,
            })
            .child(draw)
            .children(dots)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press))
            .on_mouse_move(cx.listener(Self::moved))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::release))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::release))
            .on_scroll(cx.listener(|this, event: &ScrollEvent, window, cx| {
                let dy = f32::from(event.delta.pixel_delta(window.line_height()).y);
                this.closer(f64::from((dy * 0.005).exp()), event.position, cx);
                cx.stop_propagation();
            }));
        let support = !photos && self.stage.look.mode == "support";
        let key = self.report["key"].as_array().filter(|_| support);
        let key = key.into_iter().flatten().map(|one| {
            let rgb = [0, 1, 2].map(|n| one["color"][n].as_u64().unwrap_or_default() as u32);
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .size(px(10.))
                        .rounded(px(2.))
                        .bg(gpui::rgb(rgb[0] << 16 | rgb[1] << 8 | rgb[2])),
                )
                .child(text(&one["name"]))
        });
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(tools)
            .child(stage)
            .when(support, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_none()
                        .flex_wrap()
                        .gap_3()
                        .p_1()
                        .children(key),
                )
            })
    }
}
