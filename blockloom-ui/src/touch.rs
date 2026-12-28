//! Touch for every player: which control each finger is on, what the fingers
//! hold, and where the sticks and buttons go. The native player and Loom's
//! browser player each feed fingers in and draw what comes out.

use crate::paint::Rgba;
use blockloom_core::input::{AXIS_DEADZONE, ActionType, InputAction, InputConfig};
use blockloom_core::project::Actor;
use blockloom_core::touch_controls::{self as core, Button, Controls, Drive, Reads, Stick};
use blockloom_core::ui::{UiKind, UiTouch, UiTouchControl};
use glam::Vec2;
use std::collections::{HashMap, HashSet};

/// Space kept clear around the edges, on top of the device's insets.
const MARGIN: f32 = 16.0;
/// Between two buttons.
const GAP: f32 = 10.0;
/// The smallest a control may get, a fingertip's width.
pub const MIN_SIZE: f32 = 44.0;
/// How far a drag turns the view against the same mouse travel: a screen has
/// far less room than a desk.
const LOOK_SPEED: f32 = 2.0;

/// The mouse, as one more finger on the game's own controls.
pub const MOUSE: u64 = u64::MAX;

/// A box on screen, y down.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Rect {
    pub min: Vec2,
    pub max: Vec2,
}

impl Rect {
    pub fn new(x0: f32, y0: f32, x1: f32, y1: f32) -> Self {
        Self::from_corners(Vec2::new(x0, y0), Vec2::new(x1, y1))
    }

    pub fn from_corners(a: Vec2, b: Vec2) -> Self {
        Self {
            min: a.min(b),
            max: a.max(b),
        }
    }

    pub fn from_center_size(center: Vec2, size: Vec2) -> Self {
        Self::from_corners(center - size / 2.0, center + size / 2.0)
    }

    pub fn width(&self) -> f32 {
        self.max.x - self.min.x
    }

    pub fn height(&self) -> f32 {
        self.max.y - self.min.y
    }

    pub fn size(&self) -> Vec2 {
        self.max - self.min
    }

    pub fn center(&self) -> Vec2 {
        (self.min + self.max) / 2.0
    }

    pub fn contains(&self, at: Vec2) -> bool {
        at.cmpge(self.min).all() && at.cmple(self.max).all()
    }

    pub fn is_empty(&self) -> bool {
        self.min.cmpge(self.max).any()
    }

    fn inflate(&self, by: f32) -> Self {
        Self {
            min: self.min - by,
            max: self.max + by,
        }
    }

    /// Whether two boxes share any room.
    pub fn overlaps(&self, other: &Self) -> bool {
        let both = Self {
            min: self.min.max(other.min),
            max: self.max.min(other.max),
        };
        !both.is_empty()
    }
}

/// What one finger is doing.
#[derive(Debug, Clone, PartialEq)]
pub enum Finger {
    /// On a stick, this far from its middle: x right, y up, 1 at the rim.
    Stick(usize, Vec2),
    Button(usize),
    /// On a widget the game made a control, and how far it pushes a stick.
    Own(String, Vec2),
    /// Its control went away. It holds nothing, and still isn't the game's.
    Spent,
}

/// A widget the game made a control, while a finger can reach it.
#[derive(Debug, Clone)]
pub struct Own {
    pub id: String,
    does: Does,
    pub place: Rect,
}

#[derive(Debug, Clone)]
enum Does {
    Hold(Drive),
    Push(Box<Stick>),
}

#[derive(Debug, Clone)]
struct Held {
    finger: Finger,
    /// Down since this frame.
    fresh: bool,
    /// Already up: a tap shorter than a frame still presses for one.
    up: bool,
}

/// What the on-screen controls make one action read.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Thumb {
    held: bool,
    value: f32,
    vector: [f32; 2],
}

impl Thumb {
    /// This or the real devices' reading, whichever is stronger.
    pub fn over(self, (held, value, vector): (bool, f32, [f32; 2])) -> (bool, f32, [f32; 2]) {
        let length = |v: [f32; 2]| v[0].hypot(v[1]);
        (
            held || self.held,
            if self.value.abs() > value.abs() {
                self.value
            } else {
                value
            },
            if length(self.vector) > length(vector) {
                self.vector
            } else {
                vector
            },
        )
    }
}

/// What the scene needs controls for: what its blocks read, and what running
/// code asks for as it goes.
#[derive(Debug, Default)]
pub struct Needs {
    /// What the scene's blocks read.
    scene: Reads,
    guest: Option<u8>,
    /// Also follow what running code asks for, and how far that was read.
    listens: bool,
    seen: u32,
    /// Everything the scene needs, on screen or not.
    pub full: Controls,
}

impl Needs {
    /// Follows running code as well when it `listens`.
    pub fn new(listens: bool) -> Self {
        if listens {
            core::watch();
        }
        Self {
            listens,
            ..Self::default()
        }
    }

    /// Reads a scene that just began.
    pub fn enter<'a>(&mut self, actors: impl IntoIterator<Item = &'a Actor>, input: &InputConfig) {
        self.enter_as(actors, input, None);
    }

    pub fn guest(&self) -> Option<u8> {
        self.guest
    }

    pub fn enter_as<'a>(
        &mut self,
        actors: impl IntoIterator<Item = &'a Actor>,
        input: &InputConfig,
        guest: Option<u8>,
    ) {
        if self.listens {
            core::watch();
        }
        self.guest = guest;
        self.scene = core::scene_reads_for(actors, guest.map(|seat| (seat, input)));
        self.work_out(input);
    }

    /// Catches up with what running code asked for.
    pub fn follow(&mut self, input: &InputConfig) {
        if self.listens && core::watched_revision() != self.seen {
            self.work_out(input);
        }
    }

    fn work_out(&mut self, input: &InputConfig) {
        let (running, seen) = if self.listens {
            core::watched()
        } else {
            Default::default()
        };
        self.seen = seen;
        let running = match self.guest {
            Some(seat) => running.for_guest(input, seat),
            None => running,
        };
        self.full = core::controls(&self.scene.with(&running), input);
    }
}

/// The game's interface as fingers meet it, in logical pixels.
pub trait Widgets {
    fn ids(&self) -> &[String];
    fn kind(&self, id: &str) -> Option<UiKind>;
    fn touch(&self, id: &str) -> Option<&UiTouch>;
    fn place(&self, id: &str) -> Option<Rect>;
    /// Whether a press can reach it: shown, enabled with everything above
    /// it, and not behind a dialog.
    fn answers(&self, id: &str) -> bool;
    /// The topmost widget at a point, then everything it sits in.
    fn under(&self, at: Vec2) -> Vec<String>;
}

/// The part of the game's interface that answers a finger.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Taker {
    /// One of the game's own controls, by index.
    Own(usize),
    Widget,
}

/// The game's own controls a finger can reach now, and what they do.
fn own_controls(widgets: &impl Widgets, full: &Controls, input: &InputConfig) -> Vec<Own> {
    let control = |id: &String| {
        let touch = widgets.touch(id)?;
        let does = match touch.control {
            UiTouchControl::None => return None,
            UiTouchControl::Stick => Does::Push(Box::new(full.stick(touch, input))),
            UiTouchControl::Hold => Does::Hold(full.hold(touch)),
        };
        let place = widgets
            .place(id)
            .filter(|place| !place.is_empty() && widgets.answers(id))?;
        Some(Own {
            id: id.clone(),
            does,
            place,
        })
    };
    widgets.ids().iter().filter_map(control).collect()
}

/// What decides which controls show, besides the game's own.
#[derive(Debug, Clone, Copy, Default)]
pub struct Showing {
    /// Nothing runs, or the fingers are somebody else's.
    pub off: bool,
    /// Draw the automatic ones.
    pub automatic: bool,
    pub paused: bool,
    /// A dialog keeps the world's clicks.
    pub dialog: bool,
}

/// The controls on screen and the fingers on them.
#[derive(Debug, Default)]
pub struct Thumbs {
    /// The game's own controls on screen now, and what they drive.
    own: Vec<Own>,
    taken: Vec<String>,
    was_paused: bool,
    /// The automatic controls on screen right now.
    pub shown: Controls,
    pub places: Places,
    pub room: Room,
    /// Where the game's own controls are, for these to keep clear of.
    beside: Vec<Rect>,
    /// Moves when `shown` or its places do.
    pub revision: u32,
    fingers: HashMap<u64, Held>,
    /// Fingers the game mustn't see, until [`Thumbs::keep_claims`] drops them.
    claimed: HashSet<u64>,
    /// The finger turning the view, and where it was.
    looking: Option<(u64, Vec2)>,
    /// The keys these controls hold down, by name.
    pub keys: Vec<String>,
    /// The actions they drive, lower case.
    pub actions: HashMap<String, (bool, [f32; 2])>,
}

impl Thumbs {
    /// Whether a finger belongs to a control.
    pub fn claims(&self, id: u64) -> bool {
        self.claimed.contains(&id)
    }

    /// Whether a finger is on a control drawn over the interface.
    pub fn overlays(&self, id: u64) -> bool {
        self.claims(id)
            && !self
                .fingers
                .get(&id)
                .is_some_and(|held| matches!(held.finger, Finger::Own(..)))
    }

    /// Whether a finger is on the widget `id`.
    pub fn presses(&self, id: &str) -> bool {
        self.push_on(id).is_some()
    }

    /// How far a finger pushes the widget `id`, if one is on it.
    pub fn push_on(&self, id: &str) -> Option<Vec2> {
        self.fingers.values().find_map(|held| match &held.finger {
            Finger::Own(on, push) if on == id => Some(*push),
            _ => None,
        })
    }

    /// What the controls make `action` read, or none when they leave it be.
    pub fn action(&self, action: &InputAction) -> Option<Thumb> {
        let (held, raw) = *self.actions.get(&action.name.to_lowercase())?;
        let vector = action.processed(raw);
        if action.kind != ActionType::Vector2 {
            return Some(Thumb {
                held,
                value: raw[0],
                vector,
            });
        }
        Some(Thumb {
            held: vector.iter().any(|v| v.abs() > AXIS_DEADZONE),
            value: vector[0].hypot(vector[1]),
            vector,
        })
    }

    /// Puts the right controls on screen for this frame.
    pub fn arrange(
        &mut self,
        widgets: &impl Widgets,
        full: &Controls,
        input: &InputConfig,
        showing: Showing,
        room: Room,
    ) {
        self.show_own(if showing.off {
            Vec::new()
        } else {
            own_controls(widgets, full, input)
        });
        if showing.paused && !self.was_paused {
            self.let_go_of_own();
        }
        self.was_paused = showing.paused;
        let taken = core::taken(self.own.iter().filter_map(|own| widgets.touch(&own.id)));
        if taken != self.taken {
            self.taken = taken;
        }
        let next = if showing.off || !showing.automatic || !input.touch_controls {
            Controls::default()
        } else if showing.paused || showing.dialog {
            // Only escape reaches a paused game, and a dialog has its own buttons.
            let menu = full.buttons.iter().filter(|b| b.menu);
            Controls {
                buttons: menu.cloned().collect(),
                ..Controls::default()
            }
        } else {
            full.clone()
        };
        self.show(next.without(&self.taken, input), room);
    }

    /// What of the game's interface answers a finger at `at`.
    pub fn taker(&self, widgets: &impl Widgets, at: Vec2) -> Option<Taker> {
        for id in widgets.under(at) {
            if let Some(i) = self.own.iter().position(|own| own.id == id) {
                return Some(Taker::Own(i));
            }
            let answers = |kind: UiKind| {
                kind.focusable()
                    || kind.scrollable()
                    || kind.selectable()
                    || matches!(kind, UiKind::Slider | UiKind::Toggle | UiKind::Scrollbar)
            };
            if widgets.kind(&id).is_some_and(answers) {
                return Some(Taker::Widget);
            }
        }
        // A control smaller than a fingertip still gets a fingertip's room.
        let roomy = |place: Rect| {
            Rect::from_center_size(place.center(), place.size().max(Vec2::splat(MIN_SIZE)))
        };
        let away = |place: Rect| place.center().distance_squared(at);
        self.own
            .iter()
            .enumerate()
            .filter(|(_, own)| roomy(own.place).contains(at))
            .min_by(|(_, a), (_, b)| away(a.place).total_cmp(&away(b.place)))
            .map(|(i, _)| Taker::Own(i))
    }

    /// Starts turning the view with a finger no control took.
    pub fn look_with(&mut self, id: u64, at: Vec2) {
        if self.shown.look && self.looking.is_none() {
            self.looking = Some((id, at));
        }
    }

    /// Forgets the claims on lifted fingers unless `still` knows them.
    pub fn keep_claims(&mut self, still: impl Fn(u64) -> bool) {
        let fingers = &self.fingers;
        self.claimed
            .retain(|id| fingers.contains_key(id) || still(*id));
    }

    /// How far a finger pushes each stick widget, and the knob it moves: the
    /// first widget in it. The push is in canvas pixels, `canvas` logical
    /// ones each.
    pub fn knobs(
        &self,
        widgets: &impl Widgets,
        parent: impl Fn(&str) -> Option<String>,
        canvas: f32,
    ) -> Vec<(String, [f32; 2])> {
        let ids = widgets.ids();
        let stick = |id: &&String| {
            let touch = widgets.touch(id);
            touch.is_some_and(|touch| touch.control == UiTouchControl::Stick)
        };
        ids.iter()
            .filter(stick)
            .filter_map(|id| {
                let inside = |knob: &&String| parent(knob).as_deref() == Some(id);
                let knob = ids.iter().find(inside)?;
                let size = |id: &str| widgets.place(id).map_or(Vec2::ZERO, |r| r.size());
                // To the rim, and some way even for a knob that fills its stick.
                let reach = ((size(id) - size(knob)) / 2.0).max(size(id) * 0.15) / canvas;
                let push = self.push_on(id).unwrap_or_default();
                Some((
                    knob.clone(),
                    (push * Vec2::new(1.0, -1.0) * reach).to_array(),
                ))
            })
            .collect()
    }

    /// Puts `next` on screen. A finger stays on a control that is still
    /// there and lets go of one that isn't.
    pub fn show(&mut self, next: Controls, room: Room) {
        // Whole pixels, so one that breathes a little moves nothing.
        let whole = |place: Rect| Rect::from_corners(place.min.floor(), place.max.ceil());
        let beside: Vec<Rect> = self.own.iter().map(|own| whole(own.place)).collect();
        if next == self.shown && room == self.room && beside == self.beside {
            return;
        }
        for held in self.fingers.values_mut() {
            held.finger = match std::mem::replace(&mut held.finger, Finger::Spent) {
                Finger::Stick(i, at) if i < next.sticks.len() => Finger::Stick(i, at),
                own @ Finger::Own(..) => own,
                Finger::Button(i) => next
                    .buttons
                    .iter()
                    .position(|b| b.drive == self.shown.buttons[i].drive)
                    .map_or(Finger::Spent, Finger::Button),
                _ => Finger::Spent,
            };
        }
        if !next.look {
            self.looking = None;
        }
        self.places = Places::of(&next, room, &beside);
        self.beside = beside;
        self.shown = next;
        self.room = room;
        self.revision = self.revision.wrapping_add(1);
    }

    /// Takes the game's own controls on screen now. A finger lets go of one
    /// that closed, was hidden or went behind a dialog.
    pub fn show_own(&mut self, own: Vec<Own>) {
        for held in self.fingers.values_mut() {
            if let Finger::Own(id, _) = &held.finger
                && !own.iter().any(|o| o.id == *id)
            {
                held.finger = Finger::Spent;
            }
        }
        self.own = own;
    }

    /// Lets go of the game's own controls while the fingers stay down.
    pub fn let_go_of_own(&mut self) {
        for held in self.fingers.values_mut() {
            if matches!(held.finger, Finger::Own(..)) {
                held.finger = Finger::Spent;
            }
        }
    }

    /// Lets go of everything while the fingers stay down.
    pub fn let_go(&mut self) {
        for held in self.fingers.values_mut() {
            held.finger = Finger::Spent;
        }
        self.looking = None;
    }

    /// Forgets the taps that had their frame.
    pub fn next_frame(&mut self) {
        self.fingers.retain(|_, held| !held.up);
        for held in self.fingers.values_mut() {
            held.fresh = false;
        }
    }

    /// A finger landed. Answers whether a control drawn here took it.
    pub fn land(&mut self, id: u64, at: Vec2) -> bool {
        self.forget(id);
        match self.places.hit(at, &self.shown) {
            Some(finger) => self.hold(id, finger),
            None => return false,
        }
        true
    }

    /// A finger landed on one of the game's own controls.
    pub fn land_own(&mut self, id: u64, own: usize, at: Vec2) {
        self.forget(id);
        let Own {
            id: on,
            does,
            place,
        } = &self.own[own];
        let push = match does {
            Does::Push(stick) => tilt(*place, stick.answers, at),
            Does::Hold(_) => Vec2::ZERO,
        };
        self.hold(id, Finger::Own(on.clone(), push));
    }

    pub fn forget(&mut self, id: u64) {
        self.fingers.remove(&id);
        self.claimed.remove(&id);
        if self.looking.is_some_and(|(looking, _)| looking == id) {
            self.looking = None;
        }
    }

    fn hold(&mut self, id: u64, finger: Finger) {
        self.claimed.insert(id);
        self.fingers.insert(
            id,
            Held {
                finger,
                fresh: true,
                up: false,
            },
        );
    }

    /// A finger moved. Answers how far it turned the view.
    pub fn drag(&mut self, id: u64, at: Vec2) -> Option<Vec2> {
        match self.fingers.get_mut(&id).map(|held| &mut held.finger) {
            Some(Finger::Stick(i, push)) => {
                *push = tilt(self.places.sticks[*i], self.shown.sticks[*i].answers, at);
            }
            Some(Finger::Own(on, push)) => {
                let own = self.own.iter().find(|own| own.id == *on);
                if let Some(Own {
                    does: Does::Push(stick),
                    place,
                    ..
                }) = own
                {
                    *push = tilt(*place, stick.answers, at);
                }
            }
            _ => {}
        }
        match &mut self.looking {
            Some((looking, was)) if *looking == id => {
                let moved = at - *was;
                *was = at;
                Some(moved * LOOK_SPEED)
            }
            _ => None,
        }
    }

    pub fn lift(&mut self, id: u64) {
        match self.fingers.get_mut(&id) {
            Some(held) if held.fresh => held.up = true,
            _ => {
                self.fingers.remove(&id);
            }
        }
        if self.looking.is_some_and(|(looking, _)| looking == id) {
            self.looking = None;
        }
    }

    /// Works out what the fingers hold.
    pub fn press(&mut self) {
        let mut keys: Vec<String> = Vec::new();
        self.actions.clear();
        for held in self.fingers.values() {
            let actions = &mut self.actions;
            match &held.finger {
                Finger::Button(i) => {
                    drive(&self.shown.buttons[*i].drive, 1.0, &mut keys, actions);
                }
                Finger::Stick(i, tilt) => {
                    steer(&self.shown.sticks[*i], *tilt, &mut keys, actions);
                }
                Finger::Own(on, push) => {
                    match self.own.iter().find(|own| own.id == *on).map(|o| &o.does) {
                        Some(Does::Hold(held)) => drive(held, 1.0, &mut keys, actions),
                        Some(Does::Push(stick)) => steer(stick, *push, &mut keys, actions),
                        None => {}
                    }
                }
                Finger::Spent => {}
            }
        }
        self.keys = keys;
    }

    /// How a part looks: whether it is pressed, and where a stick's knob is.
    pub fn pressed(&self, part: Part) -> (bool, Vec2) {
        for held in self.fingers.values() {
            match (&held.finger, part) {
                (Finger::Button(i), Part::Button(b)) if *i == b => return (true, Vec2::ZERO),
                (Finger::Stick(i, tilt), Part::Knob(k)) if *i == k => return (true, *tilt),
                _ => {}
            }
        }
        (false, Vec2::ZERO)
    }
}

type Actions = HashMap<String, (bool, [f32; 2])>;

/// Drives one action, keeping the stronger of two controls on it.
fn act(actions: &mut Actions, name: &str, held: bool, v: [f32; 2]) {
    let now = actions
        .entry(name.to_lowercase())
        .or_insert((false, [0.0; 2]));
    now.0 |= held;
    if v[0].hypot(v[1]) > now.1[0].hypot(now.1[1]) {
        now.1 = v;
    }
}

fn drive(drive: &Drive, value: f32, keys: &mut Vec<String>, actions: &mut Actions) {
    for key in &drive.keys {
        if !keys.contains(key) {
            keys.push(key.clone());
        }
    }
    for action in &drive.actions {
        act(actions, action, true, [value, 0.0]);
    }
}

fn steer(stick: &Stick, tilt: Vec2, keys: &mut Vec<String>, actions: &mut Actions) {
    // Left, right, up and down, the order the sides come in.
    for (side, along) in stick.sides.iter().zip([-tilt.x, tilt.x, tilt.y, -tilt.y]) {
        if along > AXIS_DEADZONE {
            drive(side, along, keys, actions);
        }
    }
    for (name, axis) in &stick.axes {
        let along = tilt[*axis];
        act(actions, name, along.abs() > AXIS_DEADZONE, [along, 0.0]);
    }
    for name in &stick.vectors {
        act(actions, name, false, tilt.to_array());
    }
}

// ─── Layout ──────────────────────────────────────────────────────────────────

/// The screen the controls are laid out in: its logical size and the notch,
/// punch hole and gesture bar around it as left, top, right, bottom.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Room {
    pub size: Vec2,
    pub insets: [f32; 4],
}

#[derive(Debug, Clone, Default)]
pub struct Places {
    /// Each stick's square.
    pub sticks: Vec<Rect>,
    /// Each button's box; none for one there was no room for.
    pub buttons: Vec<Option<Rect>>,
}

impl Places {
    pub fn of(controls: &Controls, room: Room, beside: &[Rect]) -> Self {
        let [left, top, right, bottom] = room.insets;
        let safe = Rect::new(
            left + MARGIN,
            top + MARGIN,
            (room.size.x - right - MARGIN).max(left + MARGIN),
            (room.size.y - bottom - MARGIN).max(top + MARGIN),
        );
        let short = safe.width().min(safe.height());
        let wide = (short * 0.4).clamp(104.0, 150.0);
        let sticks: Vec<Rect> = (0..controls.sticks.len())
            .map(|i| {
                let x = if i == 0 {
                    safe.min.x
                } else {
                    safe.max.x - wide
                };
                let corner = Rect::new(x, safe.max.y - wide, x + wide, safe.max.y);
                // Above whatever of the game's own has the corner.
                match covered(corner, beside) {
                    Some(own) if own.min.y - GAP - wide >= safe.min.y => {
                        let floor = own.min.y - GAP;
                        Rect::new(x, floor - wide, x + wide, floor)
                    }
                    _ => corner,
                }
            })
            .collect();
        // Smaller buttons only when the big ones would climb too high.
        let mut buttons = Vec::new();
        for (size, reach) in [(64.0, 0.55), (54.0, 0.55), (MIN_SIZE, 1.0)] {
            buttons = flow(controls, safe, &sticks, beside, (size, reach));
            if buttons.iter().all(Option::is_some) {
                break;
            }
        }
        Self { sticks, buttons }
    }

    fn hit(&self, at: Vec2, controls: &Controls) -> Option<Finger> {
        let button = self
            .buttons
            .iter()
            .position(|place| place.is_some_and(|r| r.inflate(GAP / 2.0).contains(at)));
        if let Some(i) = button {
            return Some(Finger::Button(i));
        }
        let near = |r: &Rect| r.center().distance(at) <= r.width() * 0.62;
        let i = self.sticks.iter().position(near)?;
        let push = tilt(self.sticks[i], controls.sticks[i].answers, at);
        Some(Finger::Stick(i, push))
    }
}

/// Where a finger pushes a stick, along the ways it can go.
fn tilt(place: Rect, [left, right, up, down]: [bool; 4], at: Vec2) -> Vec2 {
    let reach = place.size().min_element().max(1.0) * 0.4;
    let mut tilt = (at - place.center()) / reach * Vec2::new(1.0, -1.0);
    if !left && !right {
        tilt.x = 0.0;
    }
    if !up && !down {
        tilt.y = 0.0;
    }
    tilt.clamp_length_max(1.0)
}

/// A button's width: round for a picture, or as wide as its label.
fn width(button: &Button, height: f32) -> f32 {
    let label = &button.label;
    if !button.image.is_empty() {
        return height;
    }
    (label.chars().count() as f32 * font_size(height) * 0.56 + 24.0).clamp(height, 132.0)
}

/// The size a button's label is written at.
pub fn font_size(height: f32) -> f32 {
    if height > 50.0 { 16.0 } else { 14.0 }
}

/// The box in `beside` that `place` would cover or crowd.
pub fn covered(place: Rect, beside: &[Rect]) -> Option<Rect> {
    let place = place.inflate(GAP - 1.0);
    let over = |own: &&Rect| own.overlaps(&place);
    beside.iter().find(over).copied()
}

/// Lays the buttons out from the bottom right corner, right to left and then
/// up, around the sticks and the game's own controls. Menu buttons go along the top instead.
fn flow(
    controls: &Controls,
    safe: Rect,
    sticks: &[Rect],
    beside: &[Rect],
    (height, reach): (f32, f32),
) -> Vec<Option<Rect>> {
    let menu_row = if controls.buttons.iter().any(|b| b.menu) {
        MIN_SIZE + GAP
    } else {
        0.0
    };
    let mut menu_x = safe.max.x;
    // Four at a time stay under one thumb, until there is no room for that.
    let handy = if height > MIN_SIZE {
        safe.max.x - 4.0 * height - 3.0 * GAP
    } else {
        safe.min.x
    };
    let mut ceiling = (safe.max.y - safe.height() * reach).max(safe.min.y + menu_row);
    // The aiming stick keeps the corner to itself.
    let mut floor = sticks.get(1).map_or(safe.max.y, |r| r.min.y - GAP);
    let mut right = safe.max.x;
    let mut x = right;
    controls
        .buttons
        .iter()
        .map(|button| {
            if button.menu {
                let wide = width(button, MIN_SIZE);
                let row = |x: f32| Rect::new(x - wide, safe.min.y, x, safe.min.y + MIN_SIZE);
                while let Some(own) = covered(row(menu_x), beside) {
                    menu_x = own.min.x - GAP;
                }
                let place = row(menu_x);
                menu_x = place.min.x - GAP;
                return (place.min.x >= safe.min.x).then_some(place);
            }
            let wide = width(button, height);
            loop {
                if floor - height < ceiling {
                    // What is left over goes between the two sticks.
                    let aim = sticks.get(1).filter(|_| right == safe.max.x)?;
                    (right, floor, ceiling) = (aim.min.x - GAP, safe.max.y, aim.min.y);
                    x = right;
                    continue;
                }
                let wall = match sticks.first() {
                    Some(stick) if floor > stick.min.y => handy.max(stick.max.x + MARGIN),
                    _ => handy.max(safe.min.x),
                };
                if x - wide >= wall {
                    let place = Rect::new(x - wide, floor - height, x, floor);
                    if let Some(own) = covered(place, beside) {
                        x = own.min.x - GAP;
                        continue;
                    }
                    x = place.min.x - GAP;
                    return Some(place);
                }
                x = right;
                floor -= height + GAP;
            }
        })
        .collect()
}

// ─── Drawing ─────────────────────────────────────────────────────────────────

/// How much of a control its picture covers.
pub const ART: f32 = 0.66;
pub const FILL: Rgba = [0.114, 0.118, 0.125, 0.5];
pub const EDGE: Rgba = [1.0, 1.0, 1.0, 0.4];
pub const LIT: Rgba = [0.082, 0.592, 1.0, 0.75];
pub const INK: Rgba = [1.0, 1.0, 1.0, 0.95];
/// The line around a control.
pub const BORDER: f32 = 2.0;

/// The part of a control that lights and moves with a finger.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Knob(usize),
    Button(usize),
}

/// Where a stick's knob sits for a tilt.
pub fn knob(place: Rect, tilt: Vec2) -> Rect {
    let size = place.width() * 0.42;
    let reach = (place.width() - size) / 2.0 - 4.0;
    Rect::from_center_size(
        place.center() + tilt * Vec2::new(1.0, -1.0) * reach,
        Vec2::splat(size),
    )
}

/// The part of a stick's square its knob can reach.
pub fn track(place: Rect, stick: &Stick) -> Rect {
    let [left, right, up, down] = stick.answers;
    let thin = place.width() * 0.52;
    let size = Vec2::new(
        if left || right { place.width() } else { thin },
        if up || down { place.height() } else { thin },
    );
    Rect::from_center_size(place.center(), size)
}
