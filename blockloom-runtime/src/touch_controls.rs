//! On-screen touch controls for the player: a stick and buttons for whatever
//! `blockloom_core::touch_controls` says the game reads, and the widgets a
//! game's own interface makes into controls, which replace them.
//!
//! Held keys and actions are worked out from the fingers every frame, so
//! nothing stays down once its finger, control or window focus is gone.

use crate::engine::{Engine, SceneDocument};
use crate::ui::{DeviceInsets, UiManager};
use crate::world::{WorldCamera, key_code, key_name};
use bevy::a11y::AccessibilityNode;
use bevy::input::ButtonState;
use bevy::input::keyboard::KeyboardInput;
use bevy::input::mouse::MouseMotion;
use bevy::input::touch::{TouchInput, TouchPhase, Touches};
use bevy::prelude::*;
use bevy::ui::{ComputedNode, UiGlobalTransform, UiScale};
use bevy::window::{PrimaryWindow, WindowFocused};
use blockloom_core::input::{AXIS_DEADZONE, ActionType, InputAction, InputConfig};
use blockloom_core::touch_controls::{self as core, Controls, Drive, Reads, Stick};
use blockloom_core::ui::{UiKind, UiTouchControl};
use blockloom_ui::accesskit::{Node as Spoken, Role};
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// Space kept clear around the edges, on top of the device's insets.
const MARGIN: f32 = 16.0;
/// Between two buttons.
const GAP: f32 = 10.0;
/// The smallest a control may get, a fingertip's width.
const MIN_SIZE: f32 = 44.0;
/// How far a drag turns the view against the same mouse travel: a screen has
/// far less room than a desk.
const LOOK_SPEED: f32 = 2.0;

/// The mouse, as one more finger on the game's own controls.
const MOUSE: u64 = u64::MAX;

/// What one finger is doing.
#[derive(Debug, Clone, PartialEq)]
enum Finger {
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
struct Own {
    id: String,
    does: Does,
    place: Rect,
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

#[derive(Resource, Default)]
pub struct TouchControls {
    /// Draw controls the game has none of its own for.
    automatic: bool,
    /// The game's own controls on screen now, and what they drive.
    own: Vec<Own>,
    taken: Vec<String>,
    was_paused: bool,
    /// How many keys the editor's view held last frame.
    view_keys: usize,
    /// Touch is what the player is using.
    wanted: bool,
    /// The window lost focus, so the fingers are somebody else's.
    away: bool,
    /// What the scene's blocks read.
    scene: Reads,
    /// Also follow what running code asks for, and how far that was read.
    listens: bool,
    seen: u32,
    /// Everything the scene needs, and the part on screen right now.
    full: Controls,
    shown: Controls,
    places: Places,
    room: Room,
    /// Where the game's own controls are, for these to keep clear of.
    beside: Vec<Rect>,
    /// Moves when `shown` or its places do.
    revision: u32,
    fingers: HashMap<u64, Held>,
    /// Fingers the game mustn't see, until Bevy forgets them too.
    claimed: HashSet<u64>,
    /// The finger turning the view, and where it was.
    looking: Option<(u64, Vec2)>,
    /// The keys these controls hold down.
    keys: Vec<KeyCode>,
    /// The actions they drive, lower case.
    actions: HashMap<String, (bool, [f32; 2])>,
}

impl TouchControls {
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
    fn push_on(&self, id: &str) -> Option<Vec2> {
        self.fingers.values().find_map(|held| match &held.finger {
            Finger::Own(on, push) if on == id => Some(*push),
            _ => None,
        })
    }

    /// Whether the controls hold this key.
    pub fn holds(&self, key: KeyCode) -> bool {
        self.keys.contains(&key)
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

    /// Puts `next` on screen. A finger stays on a control that is still
    /// there and lets go of one that isn't.
    fn show(&mut self, next: Controls, room: Room) {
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
    fn show_own(&mut self, own: Vec<Own>) {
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
    fn let_go_of_own(&mut self) {
        for held in self.fingers.values_mut() {
            if matches!(held.finger, Finger::Own(..)) {
                held.finger = Finger::Spent;
            }
        }
    }

    /// Lets go of everything while the fingers stay down.
    fn let_go(&mut self) {
        for held in self.fingers.values_mut() {
            held.finger = Finger::Spent;
        }
        self.looking = None;
    }

    /// Forgets the taps that had their frame.
    fn next_frame(&mut self) {
        self.fingers.retain(|_, held| !held.up);
        for held in self.fingers.values_mut() {
            held.fresh = false;
        }
    }

    /// A finger landed. Answers whether a control drawn here took it.
    fn land(&mut self, id: u64, at: Vec2) -> bool {
        self.forget(id);
        match self.places.hit(at, &self.shown) {
            Some(finger) => self.hold(id, finger),
            None => return false,
        }
        true
    }

    /// A finger landed on one of the game's own controls.
    fn land_own(&mut self, id: u64, own: usize, at: Vec2) {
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

    fn forget(&mut self, id: u64) {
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
    fn drag(&mut self, id: u64, at: Vec2) -> Option<Vec2> {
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

    fn lift(&mut self, id: u64) {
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

    /// Works out what the fingers hold, onto the keyboard and the actions.
    fn press(&mut self, keyboard: &mut ButtonInput<KeyCode>) {
        let mut keys: Vec<KeyCode> = Vec::new();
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
        for key in self.keys.iter().filter(|key| !keys.contains(key)) {
            keyboard.release(*key);
        }
        for key in &keys {
            keyboard.press(*key);
        }
        self.keys = keys;
    }

    /// How a part looks: whether it is pressed, and where a stick's knob is.
    fn pressed(&self, part: &Part) -> (bool, Vec2) {
        for held in self.fingers.values() {
            match (&held.finger, part) {
                (Finger::Button(i), Part::Button(b)) if i == b => return (true, Vec2::ZERO),
                (Finger::Stick(i, tilt), Part::Knob(k)) if i == k => return (true, *tilt),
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

fn drive(drive: &Drive, value: f32, keys: &mut Vec<KeyCode>, actions: &mut Actions) {
    for code in drive.keys.iter().filter_map(|key| key_code(key)) {
        if !keys.contains(&code) {
            keys.push(code);
        }
    }
    for action in &drive.actions {
        act(actions, action, true, [value, 0.0]);
    }
}

fn steer(stick: &Stick, tilt: Vec2, keys: &mut Vec<KeyCode>, actions: &mut Actions) {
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
struct Room {
    size: Vec2,
    insets: [f32; 4],
}

#[derive(Debug, Clone, Default)]
struct Places {
    /// Each stick's square.
    sticks: Vec<Rect>,
    /// Each button's box; none for one there was no room for.
    buttons: Vec<Option<Rect>>,
}

impl Places {
    fn of(controls: &Controls, room: Room, beside: &[Rect]) -> Self {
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
fn width(button: &core::Button, height: f32) -> f32 {
    let label = &button.label;
    if !button.image.is_empty() {
        return height;
    }
    (label.chars().count() as f32 * font_size(height) * 0.56 + 24.0).clamp(height, 132.0)
}

fn font_size(height: f32) -> f32 {
    if height > 50.0 { 16.0 } else { 14.0 }
}

/// The box in `beside` that `place` would cover or crowd.
fn covered(place: Rect, beside: &[Rect]) -> Option<Rect> {
    let place = place.inflate(GAP - 1.0);
    let over = |own: &&Rect| !own.intersect(place).is_empty();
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

// ─── Systems ─────────────────────────────────────────────────────────────────

/// Adds the controls to a world a player looks at. A game's own work
/// everywhere; a web page draws the automatic ones itself, and the editor's
/// preview has a keyboard.
pub(crate) fn register(app: &mut App) {
    let asked = std::env::var("BLOCKLOOM_TOUCH_CONTROLS").is_ok_and(|v| v.trim() == "1");
    let automatic = asked || !(cfg!(target_arch = "wasm32") || crate::bridge::attached());
    if automatic {
        core::watch();
    }
    app.insert_resource(TouchControls {
        automatic,
        wanted: asked || cfg!(any(target_os = "android", target_os = "ios")),
        listens: automatic,
        ..default()
    })
    .add_message::<TouchInput>()
    .add_systems(
        Update,
        (follow, draw)
            .chain()
            .after(crate::world::rebuild_world)
            .before(crate::ui_systems::canvas),
    );
}

/// Android can say there is no touch screen at all, as on a television.
#[cfg(target_os = "android")]
pub(crate) fn no_touch_screen(mut thumbs: Option<ResMut<TouchControls>>) {
    use bevy_android::android_activity::ndk::configuration::Touchscreen;
    if let Some(app) = bevy_android::ANDROID_APP.get()
        && app.config().touchscreen() == Touchscreen::NoTouch
        && let Some(thumbs) = thumbs.as_mut()
    {
        thumbs.wanted = false;
    }
}

type Boxes<'w, 's> = Query<'w, 's, (&'static ComputedNode, &'static UiGlobalTransform)>;

/// The part of the game's interface that answers a finger.
enum Taker {
    /// One of the game's own controls, by index.
    Own(usize),
    Widget,
}

/// What of the game's interface answers a finger at `at`, `scale` physical
/// pixels to the unit.
fn taker(manager: &UiManager, boxes: &Boxes, own: &[Own], at: Vec2, scale: f32) -> Option<Taker> {
    let hit = manager.hit(at * scale, |n| crate::world::screen_rect(boxes, n.entity));
    for id in hit.map_or(Vec::new(), |node| manager.bubble(&node.spec.id)) {
        if let Some(i) = own.iter().position(|own| own.id == id) {
            return Some(Taker::Own(i));
        }
        let answers = |kind: UiKind| {
            kind.focusable()
                || kind.scrollable()
                || kind.selectable()
                || matches!(kind, UiKind::Slider | UiKind::Toggle | UiKind::Scrollbar)
        };
        if manager.get(&id).is_some_and(|n| answers(n.kind)) {
            return Some(Taker::Widget);
        }
    }
    // A control smaller than a fingertip still gets a fingertip's room.
    let roomy = |place: Rect| {
        Rect::from_center_size(place.center(), place.size().max(Vec2::splat(MIN_SIZE)))
    };
    let away = |place: Rect| place.center().distance_squared(at);
    own.iter()
        .enumerate()
        .filter(|(_, own)| roomy(own.place).contains(at))
        .min_by(|(_, a), (_, b)| away(a.place).total_cmp(&away(b.place)))
        .map(|(i, _)| Taker::Own(i))
}

/// The game's own controls a finger can reach now, and what they do.
fn own_controls(
    manager: &UiManager,
    boxes: &Boxes,
    full: &Controls,
    input: &InputConfig,
    scale: f32,
) -> Vec<Own> {
    let widget = |id: &String| {
        let node = manager.get(id).filter(|node| node.is_touch_control())?;
        let place = crate::world::screen_rect(boxes, node.entity)
            .filter(|place| !place.is_empty() && manager.answers(id))?;
        let does = match node.touch.control {
            UiTouchControl::Stick => Does::Push(Box::new(full.stick(&node.touch, input))),
            _ => Does::Hold(full.hold(&node.touch)),
        };
        Some(Own {
            id: id.clone(),
            does,
            place: Rect::from_corners(place.min / scale, place.max / scale),
        })
    };
    manager.ids().iter().filter_map(widget).collect()
}

/// Moves each stick widget's knob, the first widget in it, with its finger.
fn push_knobs(thumbs: &TouchControls, manager: &mut UiManager, boxes: &Boxes, scale: f32) {
    let sticks: Vec<String> = manager
        .ids()
        .iter()
        .filter(|id| {
            let node = manager.get(id);
            node.is_some_and(|n| n.touch.control == UiTouchControl::Stick)
        })
        .cloned()
        .collect();
    let canvas = match manager.canvas_scale {
        // Not laid out yet.
        unset if unset <= 0.0 => 1.0,
        set => set,
    };
    for id in sticks {
        let inside = |knob: &&String| manager.get(knob).is_some_and(|n| n.parent == id);
        let Some(knob) = manager.ids().iter().find(inside).cloned() else {
            continue;
        };
        let size = |id: &str| {
            let node = manager.get(id)?;
            Some(crate::world::screen_rect(boxes, node.entity)?.size() / scale)
        };
        let push = thumbs.push_on(&id).unwrap_or_default();
        let (stick, knob_size) = (
            size(&id).unwrap_or_default(),
            size(&knob).unwrap_or_default(),
        );
        // To the rim, and some way even for a knob that fills its stick.
        let reach = ((stick - knob_size) / 2.0).max(stick * 0.15) / canvas;
        let to = (push * Vec2::new(1.0, -1.0) * reach).to_array();
        if let Some(node) = manager.get_mut(&knob)
            && node.push != to
        {
            node.push = to;
            node.dirty = true;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn follow(
    mut thumbs: ResMut<TouchControls>,
    engine: NonSend<Engine>,
    mut manager: ResMut<UiManager>,
    (mut keyboard, mouse): (ResMut<ButtonInput<KeyCode>>, Res<ButtonInput<MouseButton>>),
    known: Res<Touches>,
    (mut touches, mut typed, mut focus, mut rebuilt): (
        MessageReader<TouchInput>,
        MessageReader<KeyboardInput>,
        MessageReader<WindowFocused>,
        MessageReader<crate::module::WorldRebuilt>,
    ),
    mut motion: MessageWriter<MouseMotion>,
    pads: Query<&Gamepad>,
    (preview, view_keys): (
        Option<Res<crate::preview::PreviewPointer>>,
        Option<Res<crate::preview::PreviewKeys>>,
    ),
    workbench: Option<Res<crate::workbench::WorkbenchHost>>,
    (insets, ui_scale): (Option<Res<DeviceInsets>>, Option<Res<UiScale>>),
    cameras: Query<&Camera, With<WorldCamera>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    boxes: Boxes,
) {
    let thumbs = &mut *thumbs;
    thumbs.next_frame();

    // What the game reads, from its blocks and then from what runs.
    let input = &engine.project.settings.input;
    let mut stale = false;
    if rebuilt.read().count() > 0 {
        if thumbs.listens {
            core::watch();
        }
        thumbs.scene =
            core::scene_reads(engine.project.actors.iter().chain(engine.spawned.values()));
        stale = true;
    }
    let (running, seen) = if thumbs.listens && (stale || core::watched_revision() != thumbs.seen) {
        stale = true;
        core::watched()
    } else {
        default()
    };
    if stale {
        thumbs.seen = seen;
        thumbs.full = core::controls(&thumbs.scene.with(&running), input);
    }

    // Whichever device was used last decides whether they show.
    let typing = manager.focus().is_some();
    for key in typed.read() {
        if key.state == ButtonState::Pressed && !typing && key_name(&key.key_code).is_some() {
            thumbs.wanted = false;
            // It is the real key's now, to release when that comes up.
            thumbs.keys.retain(|held| *held != key.key_code);
        }
    }
    // The editor's view hands keys over without a message.
    let view_keys = view_keys.map_or(0, |keys| keys.held.len());
    if view_keys > thumbs.view_keys && !typing {
        thumbs.wanted = false;
    }
    thumbs.view_keys = view_keys;
    // Only the sticks: a trigger can rest at -1.
    if pads.iter().any(|pad| {
        pad.get_just_pressed().next().is_some()
            || pad.left_stick().length() > 0.5
            || pad.right_stick().length() > 0.5
    }) {
        thumbs.wanted = false;
    }
    for event in focus.read() {
        thumbs.away = !event.focused;
    }
    let away = thumbs.away || preview.as_ref().is_some_and(|p| p.focus == Some(false));
    if away {
        thumbs.let_go();
    }
    // An interface shown while nothing runs is one being designed.
    manager.show_touch_only(thumbs.wanted || !engine.running);

    // A child of the editor draws to an image, not a window.
    let target = cameras
        .iter()
        .next()
        .and_then(|c| c.computed.target_info.clone());
    let ui = ui_scale.map_or(1.0, |s| s.0.max(0.01));
    let window = windows.iter().next();
    let screen = match (&target, window) {
        (Some(target), _) => Some((target.physical_size.as_vec2(), target.scale_factor)),
        (None, Some(window)) => Some((window.physical_size().as_vec2(), window.scale_factor())),
        (None, None) => None,
    };
    let density = screen.map_or(1.0, |(_, density)| density);

    let off = !engine.running || away || workbench.is_some_and(|w| w.is_fenced());
    let own = if off {
        Vec::new()
    } else {
        own_controls(&manager, &boxes, &thumbs.full, input, density * ui)
    };
    thumbs.show_own(own);
    if engine.paused && !thumbs.was_paused {
        thumbs.let_go_of_own();
    }
    thumbs.was_paused = engine.paused;
    let own = |own: &Own| manager.get(&own.id).map(|node| &node.touch);
    let taken = core::taken(thumbs.own.iter().filter_map(own));
    if taken != thumbs.taken {
        thumbs.taken = taken;
    }

    let hidden = off || !thumbs.wanted || !thumbs.automatic || !input.touch_controls || typing;
    let next = if hidden {
        Controls::default()
    } else if engine.paused || manager.swallows_world_clicks() {
        // Only escape reaches a paused game, and a dialog has its own buttons.
        Controls {
            buttons: thumbs
                .full
                .buttons
                .iter()
                .filter(|b| b.menu)
                .cloned()
                .collect(),
            ..default()
        }
    } else {
        thumbs.full.clone()
    };
    let next = next.without(&thumbs.taken, input);
    // A camera made this frame has no size yet: keep the last one.
    let size = screen.map_or(thumbs.room.size, |(pixels, density)| {
        pixels / (density * ui).max(0.01)
    });
    let room = Room {
        size,
        insets: insets.map_or([0.0; 4], |i| i.0.map(|side| side / ui)),
    };
    thumbs.show(next, room);

    for touch in touches.read() {
        let at = touch.position / ui;
        match touch.phase {
            TouchPhase::Started => {
                thumbs.wanted = true;
                match taker(&manager, &boxes, &thumbs.own, at, density * ui) {
                    Some(Taker::Own(own)) => thumbs.land_own(touch.id, own, at),
                    Some(Taker::Widget) => thumbs.forget(touch.id),
                    None => {
                        if !thumbs.land(touch.id, at)
                            && thumbs.shown.look
                            && thumbs.looking.is_none()
                        {
                            thumbs.looking = Some((touch.id, at));
                        }
                    }
                }
            }
            TouchPhase::Moved => {
                if let Some(delta) = thumbs.drag(touch.id, at) {
                    motion.write(MouseMotion { delta });
                }
            }
            TouchPhase::Ended | TouchPhase::Canceled => thumbs.lift(touch.id),
        }
    }
    // The mouse works the game's own controls too, to try them on a desktop.
    let pointer = preview
        .as_ref()
        .filter(|p| crate::preview::pointer_live(p))
        .and_then(|p| p.pos)
        .or_else(|| window.and_then(Window::cursor_position))
        .filter(|_| !engine.wants_cursor_locked)
        .map(|at| at * window.map_or(1.0, Window::scale_factor) / (density * ui));
    if let Some(at) = pointer {
        if mouse.just_pressed(MouseButton::Left)
            && let Some(Taker::Own(own)) = taker(&manager, &boxes, &thumbs.own, at, density * ui)
        {
            thumbs.land_own(MOUSE, own, at);
        }
        thumbs.drag(MOUSE, at);
    }
    if !mouse.pressed(MouseButton::Left) {
        thumbs.lift(MOUSE);
    }
    push_knobs(thumbs, &mut manager, &boxes, density * ui);
    // The sensors read `Touches`, which can run a frame behind the messages.
    let TouchControls {
        claimed, fingers, ..
    } = thumbs;
    claimed.retain(|id| {
        fingers.contains_key(id) || known.get_pressed(*id).is_some() || known.just_pressed(*id)
    });
    thumbs.press(&mut keyboard);
}

// ─── Drawing ─────────────────────────────────────────────────────────────────

#[derive(Component)]
struct Overlay;

#[derive(Component)]
enum Part {
    Knob(usize),
    Button(usize),
}

/// How much of a control its picture covers.
const ART: f32 = 0.66;
const FILL: Color = Color::srgba(0.114, 0.118, 0.125, 0.5);
const EDGE: Color = Color::srgba(1.0, 1.0, 1.0, 0.4);
const LIT: Color = Color::srgba(0.082, 0.592, 1.0, 0.75);
const INK: Color = Color::srgba(1.0, 1.0, 1.0, 0.95);

fn boxed(place: Rect, radius: f32) -> Node {
    Node {
        position_type: PositionType::Absolute,
        left: Val::Px(place.min.x),
        top: Val::Px(place.min.y),
        width: Val::Px(place.width()),
        height: Val::Px(place.height()),
        border: UiRect::all(Val::Px(2.0)),
        border_radius: BorderRadius::all(Val::Px(radius)),
        align_items: AlignItems::Center,
        justify_content: JustifyContent::Center,
        ..default()
    }
}

/// Where a stick's knob sits for a tilt.
fn knob(place: Rect, tilt: Vec2) -> Rect {
    let size = place.width() * 0.42;
    let reach = (place.width() - size) / 2.0 - 4.0;
    Rect::from_center_size(
        place.center() + tilt * Vec2::new(1.0, -1.0) * reach,
        Vec2::splat(size),
    )
}

/// The part of a stick's square its knob can reach.
fn track(place: Rect, stick: &Stick) -> Rect {
    let [left, right, up, down] = stick.answers;
    let thin = place.width() * 0.52;
    let size = Vec2::new(
        if left || right { place.width() } else { thin },
        if up || down { place.height() } else { thin },
    );
    Rect::from_center_size(place.center(), size)
}

/// A control's picture and whether it has loaded.
type Art = HashMap<String, (Handle<Image>, bool)>;

/// What the overlay was last drawn from.
#[derive(Default)]
struct Drawn {
    revision: u32,
    face: Option<Handle<Font>>,
    art: Art,
}

/// Follows the pictures the controls want. Answers whether one arrived, so a
/// missing file leaves the words in its place.
fn load_art(art: &mut Art, shown: &Controls, server: &AssetServer, dir: Option<&Path>) -> bool {
    let sticks = shown.sticks.iter().map(|stick| &stick.image);
    let wanted: Vec<&String> = shown
        .buttons
        .iter()
        .map(|button| &button.image)
        .chain(sticks)
        .filter(|path| !path.is_empty())
        .collect();
    art.retain(|path, _| wanted.contains(&path));
    let mut news = false;
    for path in wanted {
        let (handle, had) = art.entry(path.clone()).or_insert_with(|| {
            let handle = server.load(crate::world::asset_path(dir, path));
            (handle, false)
        });
        let has = server.is_loaded(&*handle);
        news |= *had != has;
        *had = has;
    }
    news
}

/// A picture `size` across at its longer side, kept from screen readers: the
/// control around it carries the name.
fn picture(image: &Handle<Image>, pixels: Vec2, size: f32) -> impl Bundle {
    let fit = pixels.max(Vec2::ONE) * (size / pixels.max_element().max(1.0));
    let mut spoken = Spoken::new(Role::Image);
    spoken.set_hidden();
    (
        ImageNode::new(image.clone()),
        Node {
            width: Val::Px(fit.x),
            height: Val::Px(fit.y),
            ..default()
        },
        AccessibilityNode::from(spoken),
    )
}

/// What a screen reader calls a control.
fn named(role: Role, label: &str) -> AccessibilityNode {
    let mut spoken = Spoken::new(role);
    spoken.set_label(label);
    AccessibilityNode::from(spoken)
}

/// Rebuilds the overlay when the controls change, and moves and lights it
/// as fingers do.
#[allow(clippy::too_many_arguments)]
fn draw(
    mut commands: Commands,
    thumbs: Res<TouchControls>,
    mut fonts: Option<ResMut<Assets<Font>>>,
    (server, images, document): (
        Option<Res<AssetServer>>,
        Option<Res<Assets<Image>>>,
        Option<Res<SceneDocument>>,
    ),
    overlays: Query<Entity, With<Overlay>>,
    mut parts: Query<(&Part, &mut Node, &mut BackgroundColor)>,
    mut drawn: Local<Drawn>,
) {
    let drawn = &mut *drawn;
    let dir = document.as_ref().and_then(|d| d.dir.as_deref());
    let news = server.is_some_and(|s| load_art(&mut drawn.art, &thumbs.shown, &s, dir));
    let art = |path: &String, size: f32| {
        let (handle, _) = drawn.art.get(path).filter(|(_, loaded)| *loaded)?;
        let pixels = images.as_ref()?.get(handle)?.size_f32();
        Some(picture(handle, pixels, size))
    };
    let place_of = |i: usize, tilt| knob(thumbs.places.sticks[i], tilt);
    if drawn.revision == thumbs.revision && !news {
        for (part, mut node, mut fill) in &mut parts {
            let (lit, tilt) = thumbs.pressed(part);
            let want = BackgroundColor(match (lit, part) {
                (true, _) => LIT,
                (false, Part::Knob(_)) => EDGE,
                (false, Part::Button(_)) => FILL,
            });
            if *fill != want {
                *fill = want;
            }
            if let Part::Knob(i) = part {
                let at = place_of(*i, tilt).min;
                if (node.left, node.top) != (Val::Px(at.x), Val::Px(at.y)) {
                    (node.left, node.top) = (Val::Px(at.x), Val::Px(at.y));
                }
            }
        }
        return;
    }
    drawn.revision = thumbs.revision;
    for overlay in &overlays {
        commands.entity(overlay).despawn();
    }
    if thumbs.places.sticks.is_empty() && thumbs.places.buttons.is_empty() {
        return;
    }
    // The site's and the editor's face. A web page brings its own controls.
    #[cfg(not(target_arch = "wasm32"))]
    if drawn.face.is_none()
        && let Some(fonts) = fonts.as_mut()
    {
        let face = include_bytes!("../../res/fonts/AtkinsonHyperlegibleNext-SemiBold.ttf");
        drawn.face = Some(fonts.add(Font::from_bytes(face.to_vec())));
    }
    #[cfg(target_arch = "wasm32")]
    let _ = &mut fonts;
    let face = drawn.face.clone().unwrap_or_default();
    commands
        .spawn((
            Name::new("touch-controls"),
            Overlay,
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                ..default()
            },
            // Over the game's interface and under a scene transition.
            GlobalZIndex(45),
        ))
        .with_children(|overlay| {
            for (i, place) in thumbs.places.sticks.iter().enumerate() {
                let track = track(*place, &thumbs.shown.sticks[i]);
                let radius = track.width().min(track.height()) / 2.0;
                overlay.spawn((
                    boxed(track, radius),
                    BackgroundColor(FILL),
                    BorderColor::all(EDGE),
                    named(Role::Slider, &thumbs.shown.sticks[i].label),
                ));
                let knob = place_of(i, Vec2::ZERO);
                let mut drawn = overlay.spawn((
                    Part::Knob(i),
                    Node {
                        border: UiRect::ZERO,
                        ..boxed(knob, knob.width() / 2.0)
                    },
                    BackgroundColor(EDGE),
                ));
                if let Some(art) = art(&thumbs.shown.sticks[i].image, knob.width() * ART) {
                    drawn.with_child(art);
                }
            }
            for (i, place) in thumbs.places.buttons.iter().enumerate() {
                let Some(place) = place else { continue };
                let button = &thumbs.shown.buttons[i];
                let mut drawn = overlay.spawn((
                    Part::Button(i),
                    boxed(*place, place.height() / 2.0),
                    BackgroundColor(FILL),
                    BorderColor::all(EDGE),
                    named(Role::Button, &button.label),
                ));
                if let Some(art) = art(&button.image, place.height() * ART) {
                    drawn.with_child(art);
                    continue;
                }
                drawn.with_child((
                    Text::new(button.label.clone()),
                    TextFont {
                        font: face.clone().into(),
                        font_size: FontSize::Px(font_size(place.height())),
                        ..default()
                    },
                    TextLayout::justify(Justify::Center),
                    TextColor(INK),
                    Node {
                        max_width: Val::Percent(92.0),
                        ..default()
                    },
                ));
            }
        });
}

#[cfg(test)]
#[path = "touch_controls/tests.rs"]
mod tests;
