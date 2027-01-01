//! The set as it looks: on a ball or a flat piece, turned by hand, under a
//! light that can be brought low, with each map left out at will. And the
//! switch that shows it on the object itself.
use super::*;
use base64::Engine as _;
use image::Frame;
use std::cell::Cell;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
struct Look {
    flat: bool,
    yaw: f64,
    pitch: f64,
    /// The sun: about the surface, and above it, in degrees.
    sun: [f64; 2],
    mute: Vec<Map>,
}

impl Default for Look {
    fn default() -> Self {
        Self {
            flat: false,
            yaw: 0.,
            pitch: 0.,
            sun: [130., 35.],
            mute: vec![],
        }
    }
}

#[derive(Default)]
pub(super) struct Stage {
    look: Look,
    shown: Option<(Arc<RenderImage>, [f64; 2])>,
    /// What was last asked for, and of which state of the set.
    asked: (u64, Value),
    /// The state of the set the object in the scene shows.
    pub object_of: u64,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    drag: Option<(Point<Pixels>, bool)>,
}

fn picture(png: &str) -> Option<Arc<RenderImage>> {
    let bytes = base64::engine::general_purpose::STANDARD.decode(png).ok()?;
    let mut rgba = image::load_from_memory(&bytes).ok()?.into_rgba8();
    // Drawn as blue, green, red.
    rgba.pixels_mut().for_each(|p| p.0.swap(0, 2));
    Some(Arc::new(RenderImage::new(vec![Frame::new(rgba)])))
}

impl Stage {
    pub fn clear(&mut self, cx: &mut App) {
        if let Some((old, _)) = self.shown.take() {
            cx.drop_image(old, None);
        }
        self.asked = (0, Value::Null);
        self.look.mute.clear();
    }

    pub fn failed(&mut self) {
        // What can't be drawn now is asked for again with the next change.
    }

    pub fn seen(&mut self, answer: &Value, _of: u64, cx: &mut App) {
        let Some(image) = answer["png"].as_str().and_then(picture) else {
            return;
        };
        let size = [0, 1].map(|n| answer["size"][n].as_f64().unwrap_or(1.));
        if let Some((old, _)) = self.shown.replace((image, size)) {
            cx.drop_image(old, None);
        }
    }
}

impl TexturesPanel {
    /// Asks for the picture that ought to be shown, if it isn't there.
    pub(super) fn look_again(&mut self, cx: &mut Context<Self>) {
        let size = self.stage.bounds.get().size;
        let size = [size.width, size.height].map(|v| f32::from(v) as u32);
        let Some(set) = self.set.clone().filter(|_| self.shown) else {
            return;
        };
        if size[0] < 24 || size[1] < 24 || self.waiting(|w| matches!(w, Wait::View(_))) {
            return;
        }
        let look = &self.stage.look;
        // A smaller one keeps up with the hand.
        let size = size.map(|v| {
            if self.stage.drag.is_some() {
                v * 2 / 3
            } else {
                v
            }
        });
        let want = json!({
            "shape": if look.flat { "flat" } else { "sphere" },
            "size": size, "yaw": look.yaw, "pitch": look.pitch, "sun": look.sun,
            "mute": look.mute,
        });
        if self.stage.asked != (self.state, want.clone()) {
            self.stage.asked = (self.state, want.clone());
            let args = json!({"set": set, "look": want});
            self.ask("view_texture_set", args, Wait::View(self.state), cx);
        }
    }

    fn look(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Look)) {
        change(&mut self.stage.look);
        self.look_again(cx);
        cx.notify();
    }

    fn moved(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some((last, sun)) = self.stage.drag else {
            return;
        };
        if event.pressed_button.is_none() {
            self.stage.drag = None;
            return;
        }
        let by = event.position - last;
        let by = [by.x, by.y].map(|v| f64::from(f32::from(v)));
        self.stage.drag = Some((event.position, sun));
        self.look(cx, |look| match sun {
            true => {
                look.sun[0] = (look.sun[0] - by[0] * 0.6).rem_euclid(360.);
                look.sun[1] = (look.sun[1] - by[1] * 0.3).clamp(3., 89.);
            }
            false => {
                let far = if look.flat { 75. } else { 180. };
                look.yaw = (look.yaw + by[0] * 0.5).clamp(-far, far);
                look.pitch = (look.pitch + by[1] * 0.5).clamp(-75., 75.);
            }
        });
    }

    fn shape(
        &self,
        id: &'static str,
        label: &'static str,
        glyph: &str,
        flat: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let on = self.stage.look.flat == flat;
        tool_with_id(&self.kit, id, label, glyph, on, true)
            .tab_index(0)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.look(cx, |look| {
                    look.flat = flat;
                    (look.yaw, look.pitch) = (0., 0.);
                });
            }))
    }

    /// The picture with its switches under it, or beside it where there is
    /// more room across than down.
    pub(super) fn stage_view(&mut self, beside: bool, cx: &mut Context<Self>) -> Div {
        let object = self.selected.clone().filter(|_| !self.running);
        let shapes = div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap_1()
            .p_1()
            .child(self.shape("textures-ball", "Ball", "circle", false, cx))
            .child(self.shape("textures-flat", "Flat", "square", true, cx))
            .children(object.map(|(_, name)| {
                let on = self.on_object;
                self.tick(
                    "textures-object",
                    format!("Show on {name}"),
                    on,
                    cx,
                    |this, cx| {
                        if this.on_object {
                            this.leave_object(cx);
                        } else {
                            this.on_object = true;
                            this.show_on_object(cx);
                        }
                    },
                )
            }));
        let bounds = self.stage.bounds.clone();
        let (panel, image) = (cx.entity(), self.stage.shown.clone());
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
        let press = |sun: bool| {
            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                this.finish_fields(cx);
                this.focus.focus(window, cx);
                this.stage.drag = Some((event.position, sun));
            })
        };
        let release = cx.listener(|this, _: &MouseUpEvent, _, cx| {
            if this.stage.drag.take().is_some() {
                this.look_again(cx);
            }
        });
        let release_sun = cx.listener(|this, _: &MouseUpEvent, _, cx| {
            if this.stage.drag.take().is_some() {
                this.look_again(cx);
            }
        });
        let stage = div()
            .id("textures-stage")
            .role(Role::Image)
            .aria_label("How the material looks")
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .bg(self.kit.c("window"))
            .cursor(CursorStyle::OpenHand)
            .child(draw)
            .on_mouse_down(MouseButton::Left, press(false))
            .on_mouse_down(MouseButton::Right, press(true))
            .on_mouse_move(cx.listener(Self::moved))
            .on_mouse_up(MouseButton::Left, release)
            .on_mouse_up(MouseButton::Right, release_sun);
        // Each map that is there can be left out, to see what it does.
        let mut maps = div().flex().flex_none().flex_wrap().gap_x_3().px_2();
        let set = self.set.clone().unwrap_or_default();
        for (n, role) in DRAWN.into_iter().enumerate() {
            if set.source(role).is_none() {
                continue;
            }
            let on = !self.stage.look.mute.contains(&role);
            let word = match role {
                Map::AmbientOcclusion => "Occlusion",
                _ => role.label(),
            };
            maps = maps.child(self.tick(
                format!("textures-map-{n}"),
                word,
                on,
                cx,
                move |this, cx| {
                    this.look(cx, |look| match look.mute.iter().position(|m| *m == role) {
                        Some(at) => drop(look.mute.remove(at)),
                        None => look.mute.push(role),
                    });
                },
            ));
        }
        let [_, above] = self.stage.look.sun;
        let light = div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap_1()
            .px_2()
            .pb_1()
            .child(
                self.button("textures-low", "Low light", "sunset", cx, |this, cx| {
                    this.look(cx, |look| look.sun = [90., 8.]);
                }),
            )
            .child(
                self.button("textures-high", "High light", "sun", cx, |this, cx| {
                    this.look(cx, |look| look.sun = [130., 35.]);
                }),
            )
            .child(
                self.line(
                    format!(
                        "Light {above:.0} degrees up. Drag turns it, right drag moves the light"
                    ),
                    "textDim",
                )
                .w_full(),
            );
        let sizes = self.said["sizes"].as_object().cloned().unwrap_or_default();
        let sizes: Vec<String> = Slot::ALL
            .iter()
            .filter_map(|slot| {
                let word = serde_json::to_value(slot).ok()?;
                let size = sizes.get(word.as_str()?)?;
                Some(format!("{} {} by {}", slot.suffix(), size[0], size[1]))
            })
            .collect();
        let sizes = format!(
            "A quick drawing. The Scene view is what the game draws. {}",
            sizes.join(", ")
        );
        let sizes = self.line(sizes, "textDim").px_2().pb_1();
        let all = div().flex().min_w_0().min_h_0();
        if beside {
            let switches = div()
                .flex()
                .flex_col()
                .flex_none()
                .w(px(230.))
                .gap_1()
                .overflow_hidden();
            let switches = switches.children([shapes, maps, light, sizes]);
            return all.child(stage.h_full()).child(switches);
        }
        all.flex_col()
            .child(shapes)
            .child(stage)
            .children([maps, light, sizes])
    }
}
