//! On-screen touch controls for the player: a stick and buttons for whatever
//! `blockloom_core::touch_controls` says the game reads.
//!
//! Held keys and actions are worked out from the fingers every frame, so
//! nothing stays down once its finger, control or window focus is gone.

use crate::engine::Engine;
use crate::ui::{DeviceInsets, UiManager};
use crate::world::{WorldCamera, key_code, key_name};
use bevy::input::ButtonState;
use bevy::input::keyboard::KeyboardInput;
use bevy::input::mouse::MouseMotion;
use bevy::input::touch::{TouchInput, TouchPhase, Touches};
use bevy::prelude::*;
use bevy::ui::{ComputedNode, UiGlobalTransform, UiScale};
use bevy::window::{PrimaryWindow, WindowFocused};
use blockloom_core::input::{AXIS_DEADZONE, ActionType, InputAction};
use blockloom_core::touch_controls::{self as core, Controls, Drive, Reads, Stick};
use blockloom_core::ui::UiKind;
use std::collections::{HashMap, HashSet};

/// Space kept clear around the edges, on top of the device's insets.
const MARGIN: f32 = 16.0;
/// Between two buttons.
const GAP: f32 = 10.0;
/// The smallest a control may get, a fingertip's width.
const MIN_SIZE: f32 = 44.0;
/// How far a drag turns the view against the same mouse travel: a screen has
/// far less room than a desk.
const LOOK_SPEED: f32 = 2.0;

/// What one finger is doing.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Finger {
    /// On a stick, this far from its middle: x right, y up, 1 at the rim.
    Stick(usize, Vec2),
    Button(usize),
    /// Its control went away. It holds nothing, and still isn't the game's.
    Spent,
}

#[derive(Debug, Clone, Copy)]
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
        if next == self.shown && room == self.room {
            return;
        }
        for held in self.fingers.values_mut() {
            held.finger = match held.finger {
                Finger::Stick(i, at) if i < next.sticks.len() => Finger::Stick(i, at),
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
        self.places = Places::of(&next, room);
        self.shown = next;
        self.room = room;
        self.revision = self.revision.wrapping_add(1);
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

    /// A finger landed. Answers whether a control took it.
    fn land(&mut self, id: u64, at: Vec2) -> bool {
        self.fingers.remove(&id);
        self.claimed.remove(&id);
        if self.looking.is_some_and(|(looking, _)| looking == id) {
            self.looking = None;
        }
        let Some(finger) = self.places.hit(at, &self.shown) else {
            return false;
        };
        self.claimed.insert(id);
        self.fingers.insert(
            id,
            Held {
                finger,
                fresh: true,
                up: false,
            },
        );
        true
    }

    /// A finger moved. Answers how far it turned the view.
    fn drag(&mut self, id: u64, at: Vec2) -> Option<Vec2> {
        if let Some(held) = self.fingers.get_mut(&id)
            && let Finger::Stick(i, tilt) = &mut held.finger
        {
            *tilt = self.places.tilt(*i, at, &self.shown);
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
            match held.finger {
                Finger::Button(i) => {
                    drive(
                        &self.shown.buttons[i].drive,
                        1.0,
                        &mut keys,
                        &mut self.actions,
                    );
                }
                Finger::Stick(i, tilt) => {
                    steer(&self.shown.sticks[i], tilt, &mut keys, &mut self.actions);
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
            match (held.finger, part) {
                (Finger::Button(i), Part::Button(b)) if i == *b => return (true, Vec2::ZERO),
                (Finger::Stick(i, tilt), Part::Knob(k)) if i == *k => return (true, tilt),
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
    fn of(controls: &Controls, room: Room) -> Self {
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
                Rect::new(x, safe.max.y - wide, x + wide, safe.max.y)
            })
            .collect();
        // Smaller buttons only when the big ones would climb too high.
        let mut buttons = Vec::new();
        for (size, reach) in [(64.0, 0.55), (54.0, 0.55), (MIN_SIZE, 1.0)] {
            buttons = flow(controls, safe, &sticks, size, reach);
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
        Some(Finger::Stick(i, self.tilt(i, at, controls)))
    }

    /// Where a finger pushes a stick, along the ways it can go.
    fn tilt(&self, stick: usize, at: Vec2, controls: &Controls) -> Vec2 {
        let place = self.sticks[stick];
        let [left, right, up, down] = controls.sticks[stick].answers;
        let mut tilt = (at - place.center()) / (place.width() * 0.4) * Vec2::new(1.0, -1.0);
        if !left && !right {
            tilt.x = 0.0;
        }
        if !up && !down {
            tilt.y = 0.0;
        }
        tilt.clamp_length_max(1.0)
    }
}

/// A button's width for its label, at least its height.
fn width(label: &str, height: f32) -> f32 {
    (label.chars().count() as f32 * font_size(height) * 0.56 + 24.0).clamp(height, 132.0)
}

fn font_size(height: f32) -> f32 {
    if height > 50.0 { 16.0 } else { 14.0 }
}

/// Lays the buttons out from the bottom right corner, right to left and then
/// up, around the sticks. Menu buttons go along the top instead.
fn flow(
    controls: &Controls,
    safe: Rect,
    sticks: &[Rect],
    height: f32,
    reach: f32,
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
                let wide = width(&button.label, MIN_SIZE);
                let place = Rect::new(menu_x - wide, safe.min.y, menu_x, safe.min.y + MIN_SIZE);
                menu_x = place.min.x - GAP;
                return (place.min.x >= safe.min.x).then_some(place);
            }
            let wide = width(&button.label, height);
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

/// Adds the controls to a world a player looks at. A web page draws its own,
/// and the editor's preview has a keyboard.
pub(crate) fn register(app: &mut App) {
    let asked = std::env::var("BLOCKLOOM_TOUCH_CONTROLS").is_ok_and(|v| v.trim() == "1");
    if !asked && (cfg!(target_arch = "wasm32") || crate::bridge::attached()) {
        return;
    }
    core::watch();
    app.insert_resource(TouchControls {
        wanted: asked || cfg!(any(target_os = "android", target_os = "ios")),
        listens: true,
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

/// Whether the game's own interface answers a touch here.
fn interface_wants(
    manager: &UiManager,
    boxes: &Query<(&ComputedNode, &UiGlobalTransform)>,
    at: Vec2,
) -> bool {
    let Some(node) = manager.hit(at, |n| crate::world::screen_rect(boxes, n.entity)) else {
        return false;
    };
    manager.bubble(&node.spec.id).iter().any(|id| {
        manager.get(id).is_some_and(|n| {
            n.kind.focusable()
                || n.kind.scrollable()
                || n.kind.selectable()
                || matches!(n.kind, UiKind::Slider | UiKind::Toggle | UiKind::Scrollbar)
        })
    })
}

#[allow(clippy::too_many_arguments)]
fn follow(
    mut thumbs: ResMut<TouchControls>,
    engine: NonSend<Engine>,
    manager: Res<UiManager>,
    mut keyboard: ResMut<ButtonInput<KeyCode>>,
    known: Res<Touches>,
    (mut touches, mut typed, mut focus, mut rebuilt): (
        MessageReader<TouchInput>,
        MessageReader<KeyboardInput>,
        MessageReader<WindowFocused>,
        MessageReader<crate::module::WorldRebuilt>,
    ),
    mut motion: MessageWriter<MouseMotion>,
    pads: Query<&Gamepad>,
    preview: Option<Res<crate::preview::PreviewPointer>>,
    workbench: Option<Res<crate::workbench::WorkbenchHost>>,
    (insets, ui_scale): (Option<Res<DeviceInsets>>, Option<Res<UiScale>>),
    cameras: Query<&Camera, With<WorldCamera>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    boxes: Query<(&ComputedNode, &UiGlobalTransform)>,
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
    let away = thumbs.away || preview.is_some_and(|p| p.focus == Some(false));
    if away {
        thumbs.let_go();
    }

    let hidden = !thumbs.wanted
        || !engine.running
        || away
        || typing
        || workbench.is_some_and(|w| w.is_fenced());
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
    // A child of the editor draws to an image, not a window.
    let target = cameras
        .iter()
        .next()
        .and_then(|c| c.computed.target_info.clone());
    let ui = ui_scale.map_or(1.0, |s| s.0.max(0.01));
    let screen = match (&target, windows.iter().next()) {
        (Some(target), _) => Some((target.physical_size.as_vec2(), target.scale_factor)),
        (None, Some(window)) => Some((window.physical_size().as_vec2(), window.scale_factor())),
        (None, None) => None,
    };
    let density = screen.map_or(1.0, |(_, density)| density);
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
                let theirs = interface_wants(&manager, &boxes, touch.position * density);
                if theirs {
                    thumbs.fingers.remove(&touch.id);
                    thumbs.claimed.remove(&touch.id);
                } else if !thumbs.land(touch.id, at)
                    && thumbs.shown.look
                    && thumbs.looking.is_none()
                {
                    thumbs.looking = Some((touch.id, at));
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

/// Rebuilds the overlay when the controls change, and moves and lights it
/// as fingers do.
fn draw(
    mut commands: Commands,
    thumbs: Res<TouchControls>,
    mut fonts: Option<ResMut<Assets<Font>>>,
    overlays: Query<Entity, With<Overlay>>,
    mut parts: Query<(&Part, &mut Node, &mut BackgroundColor)>,
    mut drawn: Local<(u32, Option<Handle<Font>>)>,
) {
    let place_of = |i: usize, tilt| knob(thumbs.places.sticks[i], tilt);
    if drawn.0 == thumbs.revision {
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
    drawn.0 = thumbs.revision;
    for overlay in &overlays {
        commands.entity(overlay).despawn();
    }
    if thumbs.places.sticks.is_empty() && thumbs.places.buttons.is_empty() {
        return;
    }
    // The site's and the editor's face. A web page brings its own controls.
    #[cfg(not(target_arch = "wasm32"))]
    if drawn.1.is_none()
        && let Some(fonts) = fonts.as_mut()
    {
        let face = include_bytes!("../../res/fonts/AtkinsonHyperlegibleNext-SemiBold.ttf");
        drawn.1 = Some(fonts.add(Font::from_bytes(face.to_vec())));
    }
    #[cfg(target_arch = "wasm32")]
    let _ = &mut fonts;
    let face = drawn.1.clone().unwrap_or_default();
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
                ));
                let knob = place_of(i, Vec2::ZERO);
                overlay.spawn((
                    Part::Knob(i),
                    Node {
                        border: UiRect::ZERO,
                        ..boxed(knob, knob.width() / 2.0)
                    },
                    BackgroundColor(EDGE),
                ));
            }
            for (i, place) in thumbs.places.buttons.iter().enumerate() {
                let Some(place) = place else { continue };
                overlay
                    .spawn((
                        Part::Button(i),
                        boxed(*place, place.height() / 2.0),
                        BackgroundColor(FILL),
                        BorderColor::all(EDGE),
                    ))
                    .with_child((
                        Text::new(thumbs.shown.buttons[i].label.clone()),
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
