//! Touch at play: which finger is the interface's, which is a control's and
//! which is left to the world, for a host that only reports where fingers are.

use super::{Player, css};
use crate::input::Boxes;
use crate::touch::{
    ART, BORDER, EDGE, FILL, INK, LIT, MOUSE, Needs, Part, Rect, Room, Showing, Taker, Thumbs,
    Widgets, font_size, knob, track,
};
use crate::tree::Screen;
use blockloom_core::input::InputConfig;
use blockloom_core::project::Actor;
use blockloom_core::ui::{UiKind, UiTouch, UiTouchControl};
use glam::Vec2;
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};

/// How many lifted fingers are remembered. A page reports a tap's click only
/// after its finger is up.
const REMEMBERED: usize = 32;

#[derive(Debug, Default)]
pub(super) struct Hands {
    pub(super) thumbs: Thumbs,
    pub(super) needs: Needs,
    down: HashMap<u64, Vec2>,
    /// The finger working the interface, and whether it landed on a widget.
    pub(super) pointer: Option<(u64, bool)>,
    /// Fingers the interface or a control took, lifted ones too.
    taken: VecDeque<u64>,
    /// Whether a finger landed that no control took, once any were reported.
    landed: Option<bool>,
}

impl Hands {
    fn take(&mut self, id: u64) {
        if !self.taken.contains(&id) {
            self.taken.push_back(id);
        }
        if self.taken.len() > REMEMBERED {
            self.taken.pop_front();
        }
    }
}

/// What the game around the interface says about its touch controls.
pub struct Around<'a> {
    pub input: &'a InputConfig,
    pub paused: bool,
    /// Whether the player may draw controls of its own.
    pub automatic: bool,
}

struct Laid<'a> {
    screen: &'a Screen,
    boxes: &'a Boxes,
}

impl Widgets for Laid<'_> {
    fn ids(&self) -> &[String] {
        self.screen.ids()
    }

    fn kind(&self, id: &str) -> Option<UiKind> {
        self.screen.get(id).map(|node| node.kind)
    }

    fn touch(&self, id: &str) -> Option<&UiTouch> {
        self.screen.get(id).map(|node| &node.touch)
    }

    fn place(&self, id: &str) -> Option<Rect> {
        let [x, y, w, h] = self.boxes.rect(id)?;
        Some(Rect::new(x, y, x + w, y + h))
    }

    fn answers(&self, id: &str) -> bool {
        let above = self.screen.bubble(id);
        let enabled = |id: &String| self.screen.get(id).is_none_or(|node| node.enabled);
        let modal = self.screen.modal();
        self.screen.shown_id(id)
            && above.iter().all(enabled)
            && modal.is_none_or(|modal| above.iter().any(|id| id == modal))
    }

    fn under(&self, at: Vec2) -> Vec<String> {
        let hit = self.screen.hit(at.to_array(), self.boxes);
        hit.map_or(Vec::new(), |id| self.screen.bubble(id))
    }
}

impl Player {
    /// Works out the controls a scene needs from what its actors read.
    pub fn enter<'a>(&mut self, actors: impl IntoIterator<Item = &'a Actor>, input: &InputConfig) {
        self.hands.needs = Needs::new(true);
        self.hands.needs.enter(actors, input);
    }

    /// Puts the right controls on screen, once the frame is laid out.
    pub fn arrange(&mut self, around: &Around) {
        self.hands.needs.follow(around.input);
        let Some(laid) = &self.laid else {
            return;
        };
        let widgets = Laid {
            screen: &self.screen,
            boxes: &laid.boxes,
        };
        let showing = Showing {
            off: false,
            automatic: around.automatic && self.touch && self.screen.focus().is_none(),
            paused: around.paused,
            dialog: self.screen.swallows_world_clicks(),
        };
        let scale = self.viewport.scale_factor;
        let room = Room {
            size: Vec2::from(self.viewport.physical.map(|n| n as f32)) / scale,
            insets: self.insets,
        };
        let Hands { thumbs, needs, .. } = &mut self.hands;
        thumbs.arrange(&widgets, &needs.full, around.input, showing, room);
        self.feel();
    }

    /// The fingers down now, in logical pixels of the window. Answers how far
    /// they turned the view, as a mouse would have.
    pub fn fingers(&mut self, down: &[(u64, [f32; 2])]) -> [f32; 2] {
        let mut turned = Vec2::ZERO;
        let still = |id: &u64| down.iter().any(|(other, _)| other == id);
        let gone: Vec<u64> = self.hands.down.keys().copied().collect();
        for id in gone.into_iter().filter(|id| !still(id)) {
            let at = self.hands.down.remove(&id).unwrap_or_default();
            self.hands.thumbs.lift(id);
            if self.hands.pointer.is_some_and(|(pointer, _)| pointer == id) {
                self.let_go_of_pointer(at);
            }
        }
        let landed = self.hands.landed.get_or_insert(false);
        *landed = false;
        for &(id, at) in down {
            let at = Vec2::from(at);
            match self.hands.down.insert(id, at) {
                None => self.land(id, at),
                Some(was) if was != at => {
                    turned += self.hands.thumbs.drag(id, at).unwrap_or_default();
                    if self.hands.pointer.is_some_and(|(pointer, _)| pointer == id) {
                        self.pointer(Some(at.to_array()), true);
                    }
                }
                Some(_) => {}
            }
        }
        let known = &self.hands.down;
        self.hands.thumbs.keep_claims(|id| known.contains_key(&id));
        self.feel();
        turned.to_array()
    }

    fn land(&mut self, id: u64, at: Vec2) {
        self.set_touch(true);
        self.hands.taken.retain(|taken| *taken != id);
        let taker = self.taker(at);
        let thumbs = &mut self.hands.thumbs;
        match taker {
            Some(Taker::Own(own)) => thumbs.land_own(id, own, at),
            Some(Taker::Widget) => thumbs.forget(id),
            None if thumbs.land(id, at) => return self.hands.take(id),
            None => thumbs.look_with(id, at),
        }
        if thumbs.claims(id) {
            self.hands.take(id);
        } else {
            self.hands.landed = Some(true);
        }
        // A finger on a widget takes over from one resting on the world.
        match self.hands.pointer {
            Some((_, true)) => {}
            Some(_) if taker.is_none() => {}
            before => {
                if before.is_some() {
                    self.pointer(None, false);
                }
                self.pointer(Some(at.to_array()), true);
                self.hands.pointer = Some((id, taker.is_some()));
                if self.took_press {
                    self.hands.take(id);
                }
            }
        }
        if self.screen.swallows_world_clicks() {
            self.hands.take(id);
        }
    }

    fn let_go_of_pointer(&mut self, at: Vec2) {
        self.hands.pointer = None;
        self.pointer(Some(at.to_array()), false);
        // A lifted finger hovers over nothing.
        self.pointer(None, false);
    }

    fn taker(&self, at: Vec2) -> Option<Taker> {
        let widgets = Laid {
            screen: &self.screen,
            boxes: &self.laid.as_ref()?.boxes,
        };
        self.hands.thumbs.taker(&widgets, at)
    }

    /// The mouse, in logical pixels of the window or none off it. It works
    /// the game's own touch controls too, to try them without a touch screen.
    pub fn mouse(&mut self, point: Option<[f32; 2]>, down: bool) {
        if self.hands.pointer.is_none() {
            let pressed = down && !self.held;
            self.pointer(point, down);
            if let Some(at) = point.map(Vec2::from) {
                if pressed && let Some(Taker::Own(own)) = self.taker(at) {
                    self.hands.thumbs.land_own(MOUSE, own, at);
                    self.took_press = true;
                }
                self.hands.thumbs.drag(MOUSE, at);
            }
        }
        if !down {
            self.hands.thumbs.lift(MOUSE);
        }
        self.feel();
    }

    /// Whether a finger, down or just lifted, is kept from the world.
    pub fn took(&self, finger: u64) -> bool {
        self.hands.taken.contains(&finger)
    }

    /// Whether a finger landed for the game since last asked, or none when
    /// the host never reported any.
    pub fn landed(&mut self) -> Option<bool> {
        self.hands.landed.as_mut().map(std::mem::take)
    }

    /// The game ran on what the fingers hold, so a finished tap can go.
    pub fn ticked(&mut self) {
        self.hands.thumbs.next_frame();
        self.hands.thumbs.press();
    }

    /// The controls on screen and what the fingers hold through them.
    pub fn thumbs(&self) -> &Thumbs {
        &self.hands.thumbs
    }

    /// Works out what the fingers hold, and shows it on the game's own controls.
    fn feel(&mut self) {
        self.hands.thumbs.press();
        let Some(laid) = &self.laid else {
            return;
        };
        let widgets = Laid {
            screen: &self.screen,
            boxes: &laid.boxes,
        };
        let parent = |id: &str| self.screen.get(id).map(|node| node.parent.clone());
        let knobs = self
            .hands
            .thumbs
            .knobs(&widgets, parent, laid.boxes.scale());
        for id in self.screen.ids().to_vec() {
            let Some(node) = self.screen.get_mut(&id) else {
                continue;
            };
            if node.touch.control == UiTouchControl::None {
                continue;
            }
            let touched = self.hands.thumbs.presses(&id);
            self.stale |= node.touched != touched;
            node.touched = touched;
        }
        for (id, push) in knobs {
            if let Some(node) = self.screen.get_mut(&id) {
                self.stale |= node.push != push;
                node.push = push;
            }
        }
    }

    /// The automatic controls' paint, to go after [`super::paint_json`]'s
    /// items and in the same form. `has` says whether a picture can be drawn;
    /// a button without one says its name, as
    /// `["l", t, size, text, font_size, color]`.
    pub fn controls_paint(&self, has: impl Fn(&str) -> bool) -> Vec<Value> {
        let thumbs = &self.hands.thumbs;
        let sf = self.viewport.scale_factor;
        let at = |place: Rect| {
            let [x, y] = (place.center() * sf).to_array();
            ([1., 0., 0., 1., x, y], (place.size() * sf).to_array())
        };
        let shape = |place: Rect, fill, border: f32| {
            let (t, size) = at(place);
            let radius = size[0].min(size[1]) / 2.;
            let line = css(EDGE);
            json!(["r", t, size, css(fill), radius, border * sf, line, null])
        };
        let art = |place: Rect, image: &str| {
            let side = place.size().min_element() * ART;
            let (t, size) = at(Rect::from_center_size(place.center(), Vec2::splat(side)));
            json!(["i", t, size, image, css([1.; 4]), "Contain"])
        };
        let mut items = Vec::new();
        for (i, place) in thumbs.places.sticks.iter().enumerate() {
            let stick = &thumbs.shown.sticks[i];
            let (lit, tilt) = thumbs.pressed(Part::Knob(i));
            let knob = knob(*place, tilt);
            items.push(shape(track(*place, stick), FILL, BORDER));
            items.push(shape(knob, if lit { LIT } else { EDGE }, 0.));
            if has(&stick.image) {
                items.push(art(knob, &stick.image));
            }
        }
        for (i, place) in thumbs.places.buttons.iter().enumerate() {
            let Some(place) = *place else { continue };
            let button = &thumbs.shown.buttons[i];
            let (lit, _) = thumbs.pressed(Part::Button(i));
            items.push(shape(place, if lit { LIT } else { FILL }, BORDER));
            if has(&button.image) {
                items.push(art(place, &button.image));
                continue;
            }
            let (t, size) = at(place);
            let height = font_size(place.height()) * sf;
            items.push(json!(["l", t, size, button.label, height, css(INK)]));
        }
        items
    }
}
