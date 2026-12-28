//! The on-screen touch controls a game needs, worked out from what it reads.
//!
//! [`scene_reads`] finds the keys and actions a scene's blocks name, and
//! [`watch`] collects the ones scripts, systems and plugins ask for while the
//! game runs. [`controls`] turns both into sticks and buttons. Drawing them
//! and following fingers is the runtime's half.

use crate::blocks::{BlockKind, InstructionKind};
use crate::input::{ActionType, InputAction, InputBinding, InputConfig};
use crate::physics::motor::MotorOwner;
use crate::project::Actor;
use crate::sense::normalize_key;
use crate::ui::{UiTouch, UiTouchControl};
use crate::value::Value;
use std::cell::RefCell;
use std::collections::HashSet;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

/// Punctuation keys a button can stand for.
const PUNCTUATION: &str = "-=/.,;'`[]\\";

/// More keys than this first seen while running means something is scanning
/// the whole keyboard (a rebinding screen), not asking for buttons.
const MAX_WATCHED_KEYS: usize = 12;

/// The four ways a stick points.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    Left,
    Right,
    Up,
    Down,
}

impl Side {
    pub const ALL: [Side; 4] = [Side::Left, Side::Right, Side::Up, Side::Down];

    fn arrow(self) -> &'static str {
        ["left arrow", "right arrow", "up arrow", "down arrow"][self as usize]
    }

    fn letter(self) -> &'static str {
        ["a", "d", "w", "s"][self as usize]
    }

    fn opposite(self) -> Side {
        [Side::Right, Side::Left, Side::Down, Side::Up][self as usize]
    }

    fn of_arrow(key: &str) -> Option<Side> {
        Self::ALL.into_iter().find(|s| s.arrow() == key)
    }

    fn of_letter(key: &str) -> Option<Side> {
        Self::ALL.into_iter().find(|s| s.letter() == key)
    }
}

/// The keys and actions a game reads, in the order it names them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Reads {
    pub keys: Vec<String>,
    pub actions: Vec<String>,
    /// The pointer turns the view, so a drag has to.
    pub look: bool,
    /// Some check takes either the arrow or the letter for one direction.
    pub same_directions: bool,
}

impl Reads {
    fn key(&mut self, name: &str) {
        let name = normalize_key(name);
        if usable(&name) && !self.keys.contains(&name) {
            self.keys.push(name);
        }
    }

    fn action(&mut self, name: &str) {
        let name = name.trim();
        if !name.is_empty() && !self.actions.iter().any(|a| a.eq_ignore_ascii_case(name)) {
            self.actions.push(name.to_string());
        }
    }

    /// These reads and then the ones `later` adds.
    pub fn with(&self, later: &Reads) -> Reads {
        let mut all = self.clone();
        let new = |key: &&String| !self.keys.contains(key);
        if later.keys.iter().filter(new).count() <= MAX_WATCHED_KEYS {
            for key in &later.keys {
                all.key(key);
            }
        }
        for action in &later.actions {
            all.action(action);
        }
        all.look |= later.look;
        all.same_directions |= later.same_directions;
        all
    }

    /// Only named actions travel to the host. A phone drives their local bindings.
    pub fn for_guest(&self, input: &InputConfig, seat: u8) -> Reads {
        let mut guest = Reads {
            look: self.look,
            ..Reads::default()
        };
        for name in &self.actions {
            let Some(action) = input.find(name) else {
                continue;
            };
            if action.player == seat {
                guest.action(crate::multiplayer::players::base_action(&action.name, seat));
            } else if action.player == 0
                && input
                    .find(&format!("{} P{}", action.name, u16::from(seat) + 1))
                    .is_some_and(|copy| copy.player == seat)
            {
                guest.action(&action.name);
            }
        }
        guest
    }

    fn value(&mut self, value: &Value) {
        match value {
            Value::Op { op, args, .. } => {
                match (op.name(), args.last()) {
                    ("KeyDown" | "PlayerKeyDown", Some(Value::Text { value })) => self.key(value),
                    (
                        "ActionDown" | "ActionPressed" | "ActionReleased" | "ActionValue",
                        Some(Value::Text { value }),
                    ) => self.action(value),
                    ("MouseDeltaX" | "MouseDeltaY", _) => self.look = true,
                    ("Or", _) if !self.same_directions => {
                        let mut either = Reads::default();
                        args.iter().for_each(|arg| either.keys_of(arg));
                        self.same_directions = Side::ALL.iter().any(|side| {
                            [side.arrow(), side.letter()]
                                .iter()
                                .all(|key| either.keys.iter().any(|k| k == key))
                        });
                    }
                    _ => {}
                }
                args.iter().for_each(|arg| self.value(arg));
            }
            Value::Call { args, .. } => args.iter().for_each(|arg| self.value(arg)),
            _ => {}
        }
    }

    /// Only the keys under `value`, without looking for another `or`.
    fn keys_of(&mut self, value: &Value) {
        if let Value::Op { op, args, .. } = value {
            if let ("KeyDown", Some(Value::Text { value })) = (op.name(), args.last()) {
                self.key(value);
            }
            args.iter().for_each(|arg| self.keys_of(arg));
        }
    }
}

/// Whether a key can have a button. `back` is the phone's own.
fn usable(key: &str) -> bool {
    let mut chars = key.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) => c.is_ascii_alphanumeric() || PUNCTUATION.contains(c),
        _ => key != "back" && crate::sense::KEY_NAMES.contains(&key),
    }
}

/// What the blocks, motors and cameras of `actors` read.
pub fn scene_reads<'a>(actors: impl IntoIterator<Item = &'a Actor>) -> Reads {
    scene_reads_for(actors, None)
}

/// A guest controls its assigned motor through the local camera.
pub fn scene_reads_for<'a>(
    actors: impl IntoIterator<Item = &'a Actor>,
    guest: Option<(u8, &InputConfig)>,
) -> Reads {
    let mut reads = Reads::default();
    let mut movement = Reads::default();
    let player = guest.map_or(0, |(seat, _)| seat);
    for actor in actors {
        if let Some(motor) = actor.components.character_motor()
            && motor.enabled
            && motor.owner == MotorOwner::Player
            && motor.player == player
        {
            // Seat motors consume the base inputs directly even without action copies.
            let reads = if guest.is_some() {
                &mut movement
            } else {
                &mut reads
            };
            reads.action("Move");
            if !motor.top_down && motor.max_jumps > 0 && motor.jump_height > 0.0 {
                reads.action("Jump");
            }
            if motor.sprint_speed > motor.walk_speed {
                reads.action("Sprint");
            }
            if motor.crouch_height > 0.0 {
                reads.action("Crouch");
            }
        }
        reads.look |= actor.components.contains("Camera")
            && actor
                .components
                .player_camera()
                .is_some_and(|c| c.enabled && c.look && (c.player == 0 || c.player == player));
        // A strand with no event on top never runs.
        for strand in &actor.graph.strands {
            if !strand
                .instructions
                .first()
                .is_some_and(|b| b.kind.is_header())
            {
                continue;
            }
            for block in &strand.instructions {
                block.walk(&mut |block| match &block.kind {
                    InstructionKind::WhenKeyPressed { key } => reads.key(key),
                    InstructionKind::WhenActionPressed { action } => reads.action(action),
                    _ => {}
                });
                // The one walk over every slot only comes mutable.
                block
                    .clone()
                    .visit_values_mut(&mut |value, _| reads.value(value));
            }
        }
    }
    match guest {
        Some((seat, input)) => movement.with(&reads.for_guest(input, seat)),
        None => reads,
    }
}

// ─── What the running game asks for ──────────────────────────────────────────

/// Zero while nobody watches; each [`watch`] moves it on, so every thread
/// reports its keys again.
static WATCH: AtomicU32 = AtomicU32::new(0);
static WATCHED: Mutex<(Reads, u32)> = Mutex::new((
    Reads {
        keys: Vec::new(),
        actions: Vec::new(),
        look: false,
        same_directions: false,
    },
    0,
));

thread_local! {
    /// What this thread has reported to the watch it last saw.
    static REPORTED: RefCell<(u32, HashSet<(bool, String)>)> = RefCell::default();
}

/// Starts collecting the keys and actions the game asks for, from none.
pub fn watch() {
    let mut watched = WATCHED.lock().unwrap_or_else(|e| e.into_inner());
    watched.0 = Reads::default();
    watched.1 = watched.1.wrapping_add(1);
    WATCH.store(
        WATCH.load(Ordering::Relaxed).wrapping_add(1).max(1),
        Ordering::Relaxed,
    );
}

/// What was asked for since [`watch`], and a number that moves when it grows.
pub fn watched() -> (Reads, u32) {
    WATCHED.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// The number [`watched`] would answer with, without copying the reads.
pub fn watched_revision() -> u32 {
    WATCHED.lock().unwrap_or_else(|e| e.into_inner()).1
}

/// Something running asked whether `key` is down. One load when unwatched.
pub fn note_key(key: &str) {
    note(true, key);
}

/// Something running read the input action `name`.
pub fn note_action(name: &str) {
    note(false, name);
}

fn note(is_key: bool, name: &str) {
    let watch = WATCH.load(Ordering::Relaxed);
    if watch == 0 {
        return;
    }
    REPORTED.with(|cell| {
        let mut reported = cell.borrow_mut();
        if reported.0 != watch {
            *reported = (watch, HashSet::new());
        }
        if !reported.1.insert((is_key, name.to_string())) {
            return;
        }
        let mut watched = WATCHED.lock().unwrap_or_else(|e| e.into_inner());
        if is_key {
            watched.0.key(name);
        } else {
            watched.0.action(name);
        }
        watched.1 = watched.1.wrapping_add(1);
    });
}

// ─── Sticks and buttons ──────────────────────────────────────────────────────

/// What holding a button, or a stick one way, holds.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Drive {
    /// Keys the game reads by name.
    pub keys: Vec<String>,
    /// Actions, driven by name so a rebind doesn't matter.
    pub actions: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Stick {
    /// Left, right, up and down, as [`Side`] counts them.
    pub sides: [Drive; 4],
    /// Two-axis actions that take the whole stick.
    pub vectors: Vec<String>,
    /// One-number actions, with the axis they follow (0 is x).
    pub axes: Vec<(String, usize)>,
    /// The sides that do something.
    pub answers: [bool; 4],
    /// What it is called aloud.
    pub label: String,
    /// The picture on its knob; empty for none.
    pub image: String,
}

impl Stick {
    fn is_empty(&self) -> bool {
        !self.answers.contains(&true)
    }

    fn side(&mut self, side: Side) -> &mut Drive {
        self.answers[side as usize] = true;
        &mut self.sides[side as usize]
    }

    /// Stops following one axis.
    fn drop_axis(&mut self, axis: usize) {
        self.axes.retain(|(_, a)| *a != axis);
        for side in [axis * 2, axis * 2 + 1] {
            self.sides[side] = Drive::default();
            self.answers[side] = false;
        }
    }

    fn join(&mut self, other: Stick) {
        for (i, side) in other.sides.into_iter().enumerate() {
            self.sides[i].keys.extend(side.keys);
            self.sides[i].actions.extend(side.actions);
            self.answers[i] |= other.answers[i];
        }
        self.vectors.extend(other.vectors);
        self.axes.extend(other.axes);
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Button {
    /// What it says, and what it is called aloud when `image` says it.
    pub label: String,
    /// The picture it shows in place of the label; empty for none.
    pub image: String,
    pub drive: Drive,
    /// Belongs in a corner, away from the thumbs: pausing.
    pub menu: bool,
}

impl Button {
    fn dress(&mut self, input: &InputConfig) {
        let mut actions = self.drive.actions.clone();
        if actions.is_empty() {
            // A bare key wears what an action bound to it was given.
            let keys = &self.drive.keys;
            let bound = |action: &&InputAction| {
                let given = !action.touch_image.is_empty() || !action.touch_label.is_empty();
                let mut bindings = action.bindings.iter();
                given
                    && action.player == 0
                    && bindings
                        .any(|b| matches!(b, InputBinding::Key { key } if keys.contains(key)))
            };
            let found = input.actions.iter().find(bound);
            actions.extend(found.map(|action| action.name.clone()));
        }
        dress(&mut self.label, &mut self.image, &actions, input);
    }
}

/// Everything the overlay shows. The first stick sits under the left thumb.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Controls {
    pub sticks: Vec<Stick>,
    pub buttons: Vec<Button>,
    /// A drag outside every control turns the view.
    pub look: bool,
}

impl Controls {
    pub fn is_empty(&self) -> bool {
        self.sticks.is_empty() && self.buttons.is_empty() && !self.look
    }

    /// What is left once the game's own controls drive `taken` actions.
    pub fn without(mut self, taken: &[String], input: &InputConfig) -> Controls {
        if taken.is_empty() {
            return self;
        }
        let gone = |name: &String| taken.iter().any(|t| t.eq_ignore_ascii_case(name));
        self.buttons
            .retain(|button| !button.drive.actions.iter().any(gone));
        self.sticks.retain(|stick| !stick.vectors.iter().any(gone));
        for stick in &mut self.sticks {
            for axis in [0, 1] {
                if stick.axes.iter().any(|(name, a)| *a == axis && gone(name)) {
                    stick.drop_axis(axis);
                }
            }
            for side in 0..4 {
                if stick.sides[side].actions.iter().any(gone) {
                    stick.sides[side] = Drive::default();
                    stick.answers[side] = false;
                }
            }
        }
        self.buttons.extend(lone_sides(&mut self.sticks, input));
        self
    }

    /// What holding `action` holds: all that the control for it here does,
    /// so a control the game draws loses nothing by replacing it.
    fn drive_of(&self, action: &str) -> Drive {
        let named = |drive: &&Drive| drive.actions.iter().any(|a| a.eq_ignore_ascii_case(action));
        let sides = self.sticks.iter().flat_map(|stick| &stick.sides);
        sides
            .chain(self.buttons.iter().map(|button| &button.drive))
            .find(named)
            .cloned()
            .unwrap_or_else(|| Drive {
                keys: Vec::new(),
                actions: vec![action.to_string()],
            })
    }

    /// What a Hold widget holds.
    pub fn hold(&self, touch: &UiTouch) -> Drive {
        match touch.action.trim() {
            "" => Drive::default(),
            action => self.drive_of(action),
        }
    }

    /// What a Stick widget pushes: its own action and one per direction.
    pub fn stick(&self, touch: &UiTouch, input: &InputConfig) -> Stick {
        let mut made = Stick::default();
        let action = touch.action.trim();
        let same = |name: &String| name.eq_ignore_ascii_case(action);
        if let Some(whole) = self.sticks.iter().find(|s| s.vectors.iter().any(same)) {
            made = whole.clone();
        } else if let Some(found) = input.find(action) {
            let along = |stick: &Stick| {
                let axis = stick.axes.iter().find(|(name, _)| same(name));
                axis.map(|(_, axis)| *axis)
            };
            if found.kind == ActionType::Vector2 {
                made.vectors.push(found.name.clone());
                made.answers = [true; 4];
            } else {
                let axis = self.sticks.iter().find_map(along).unwrap_or(0);
                made.axes.push((found.name.clone(), axis));
                made.answers[axis * 2] = true;
                made.answers[axis * 2 + 1] = true;
            }
        }
        for (side, name) in Side::ALL.into_iter().zip(touch.sides()) {
            if !name.is_empty() {
                *made.side(side) = self.drive_of(name);
            }
        }
        made
    }
}

/// The actions the touch widgets in `touches` drive.
pub fn taken<'a>(touches: impl IntoIterator<Item = &'a UiTouch>) -> Vec<String> {
    let actions = touches.into_iter().flat_map(UiTouch::actions);
    let mut taken: Vec<String> = Vec::new();
    for action in actions {
        if !taken.iter().any(|t| t.eq_ignore_ascii_case(action)) {
            taken.push(action.to_string());
        }
    }
    taken
}

/// What is wrong with a touch widget, if anything: what, then what to do.
pub fn problem(touch: &UiTouch, input: &InputConfig) -> Option<String> {
    if touch.control == UiTouchControl::None {
        return None;
    }
    if touch.actions().next().is_none() {
        return Some("its touch control drives nothing: pick an input action for it".into());
    }
    if let Some(name) = touch.actions().find(|name| input.find(name).is_none()) {
        return Some(format!(
            "its touch control drives \"{name}\", which isn't an input action: add it in Project settings or pick another"
        ));
    }
    let main = input.find(touch.action.trim())?;
    match touch.control {
        UiTouchControl::Stick if main.kind == ActionType::Button => Some(format!(
            "its stick pushes \"{}\", which is only on or off: give the stick one action per direction or a two-axis action",
            main.name
        )),
        UiTouchControl::Hold if main.kind == ActionType::Vector2 => Some(format!(
            "it holds \"{}\", which takes two axes: make it a stick or pick a button action",
            main.name
        )),
        _ => None,
    }
}

/// Turns each stick left with one direction, or none, into a button.
fn lone_sides(sticks: &mut Vec<Stick>, input: &InputConfig) -> Vec<Button> {
    let mut buttons = Vec::new();
    sticks.retain(|stick| {
        if stick.answers.iter().filter(|a| **a).count() > 1 {
            return true;
        }
        for drive in &stick.sides {
            let Some(name) = drive.actions.first().or(drive.keys.first()) else {
                continue;
            };
            let mut button = Button {
                label: key_label(name),
                drive: drive.clone(),
                ..Button::default()
            };
            button.dress(input);
            buttons.push(button);
        }
        false
    });
    buttons
}

/// What a button for a key says.
fn key_label(key: &str) -> String {
    match key {
        "escape" => "Esc".into(),
        "control" => "Ctrl".into(),
        "backspace" => "Back".into(),
        _ => {
            let word = key.strip_suffix(" arrow").unwrap_or(key);
            let mut chars = word.chars();
            chars
                .next()
                .map(|c| c.to_uppercase().chain(chars).collect())
                .unwrap_or_default()
        }
    }
}

/// How an action is driven.
enum Shape<'a> {
    /// The pointer or a drag.
    Look,
    /// Both axes of a stick, the right one when `right`.
    Vector {
        right: bool,
    },
    /// One whole axis of a stick.
    Axis {
        right: bool,
        axis: usize,
    },
    /// One way of the move stick.
    Side(Side),
    Button(Option<&'a str>),
}

fn stick_axis(axis: &str) -> Option<(bool, usize)> {
    match axis {
        "leftstickx" => Some((false, 0)),
        "leftsticky" => Some((false, 1)),
        "rightstickx" => Some((true, 0)),
        "rightsticky" => Some((true, 1)),
        _ => None,
    }
}

/// The way every binding of an action points, if they agree on one. A letter
/// alone is only a hint, so it says whether anything firmer agreed.
fn side_of(action: &InputAction) -> Option<(Side, bool)> {
    let mut found: Option<Side> = None;
    let mut firm = false;
    for binding in &action.bindings {
        let (side, sure) = match binding {
            InputBinding::Key { key } => match Side::of_arrow(key) {
                Some(side) => (side, true),
                None => (Side::of_letter(key)?, false),
            },
            InputBinding::GamepadButton { button } => {
                let side = match button.as_str() {
                    "dpadleft" => Side::Left,
                    "dpadright" => Side::Right,
                    "dpadup" => Side::Up,
                    "dpaddown" => Side::Down,
                    _ => return None,
                };
                (side, true)
            }
            InputBinding::GamepadAxis { axis, direction } => {
                let side = match (stick_axis(axis)?, direction) {
                    ((false, 0), -1) => Side::Left,
                    ((false, 0), 1) => Side::Right,
                    ((false, 1), 1) => Side::Up,
                    ((false, 1), -1) => Side::Down,
                    _ => return None,
                };
                (side, true)
            }
            _ => return None,
        };
        if found.is_some_and(|was| was != side) {
            return None;
        }
        found = Some(side);
        firm |= sure;
    }
    found.map(|side| (side, firm))
}

fn first_key(action: &InputAction) -> Option<&str> {
    action.bindings.iter().find_map(|b| match b {
        InputBinding::Key { key } => Some(key.as_str()),
        _ => None,
    })
}

fn shape<'a>(action: &'a InputAction, all: &[&InputAction]) -> Shape<'a> {
    let mut bindings = action.all_bindings();
    if bindings.any(|b| matches!(b, InputBinding::MouseDelta { .. })) {
        return Shape::Look;
    }
    let right = action.all_bindings().any(|b| {
        matches!(b, InputBinding::GamepadAxis { axis, .. }
            if stick_axis(axis).is_some_and(|(right, _)| right))
    });
    if action.kind == ActionType::Vector2 {
        return Shape::Vector { right };
    }
    let whole = action.bindings.iter().find_map(|b| match b {
        InputBinding::GamepadAxis { axis, direction: 0 } => stick_axis(axis),
        _ => None,
    });
    if let Some((right, axis)) = whole {
        return Shape::Axis { right, axis };
    }
    // Two letters point somewhere only as a pair, such as A and D.
    if let Some((side, firm)) = side_of(action)
        && (firm
            || all
                .iter()
                .any(|other| side_of(other).is_some_and(|(s, _)| s == side.opposite())))
    {
        return Shape::Side(side);
    }
    Shape::Button(first_key(action))
}

/// The sticks and buttons for what a game reads, whether or not the project
/// wants them drawn.
pub fn controls(reads: &Reads, input: &InputConfig) -> Controls {
    // Later players only read their own gamepad.
    let actions: Vec<&InputAction> = reads
        .actions
        .iter()
        .filter_map(|name| input.find(name))
        .filter(|action| action.player == 0)
        .collect();
    let has = |key: &str| reads.keys.iter().any(|k| k == key);

    let mut look = reads.look;
    let mut moves = Stick::default();
    let mut aims = Stick::default();
    // The keys the move actions share with a player at a keyboard.
    let mut move_keys: Vec<&str> = Vec::new();
    // A button's key, or its action when it has none, and the button.
    let mut buttons: Vec<(String, Button)> = Vec::new();
    for action in &actions {
        let name = action.name.clone();
        let moving = match shape(action, &actions) {
            Shape::Look => {
                look = true;
                continue;
            }
            Shape::Vector { right } => {
                let stick = if right { &mut aims } else { &mut moves };
                stick.vectors.push(name);
                stick.answers = [true; 4];
                !right
            }
            Shape::Axis { right, axis } => {
                let stick = if right { &mut aims } else { &mut moves };
                stick.axes.push((name, axis));
                stick.answers[axis * 2] = true;
                stick.answers[axis * 2 + 1] = true;
                !right
            }
            Shape::Side(side) => {
                moves.side(side).actions.push(name);
                true
            }
            Shape::Button(key) => {
                let id = key.map_or_else(|| format!("action {name}"), str::to_string);
                let menu = key == Some("escape");
                match buttons.iter_mut().find(|(other, _)| *other == id) {
                    Some((_, button)) => button.drive.actions.push(name),
                    None => buttons.push((
                        id,
                        Button {
                            drive: Drive {
                                keys: Vec::new(),
                                actions: vec![name],
                            },
                            menu,
                            ..Button::default()
                        },
                    )),
                }
                continue;
            }
        };
        if moving {
            move_keys.extend(action.all_bindings().filter_map(|b| match b {
                InputBinding::Key { key } => Some(key.as_str()),
                _ => None,
            }));
        }
    }

    // Keys read by name: any arrow, and the letters only as a full set.
    let mut arrows = Stick::default();
    let mut letters = Stick::default();
    let every_letter = Side::ALL.iter().all(|s| has(s.letter()));
    for side in Side::ALL {
        if has(side.arrow()) {
            arrows.side(side).keys.push(side.arrow().into());
        }
        let letter = side.letter();
        if every_letter || (has(letter) && move_keys.contains(&letter)) {
            letters.side(side).keys.push(letter.into());
        }
    }
    let linked = |stick: &Stick| {
        stick
            .sides
            .iter()
            .any(|side| side.keys.iter().any(|k| move_keys.contains(&k.as_str())))
    };
    let (letters_move, arrows_move) = (linked(&letters), linked(&arrows));
    let mut second = Stick::default();
    for (stick, joins) in [(letters, letters_move), (arrows, arrows_move)] {
        if joins || moves.is_empty() || reads.same_directions {
            moves.join(stick);
        } else {
            second.join(stick);
        }
    }
    aims.join(second);

    let mut sticks: Vec<Stick> = [moves, aims]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect();
    buttons.extend(
        lone_sides(&mut sticks, input)
            .into_iter()
            .map(|button| (button.label.clone(), button)),
    );

    let steers = |key: &str| {
        sticks
            .iter()
            .any(|s| s.sides.iter().any(|d| d.keys.iter().any(|k| k == key)))
    };
    for key in &reads.keys {
        if steers(key) || buttons.iter().any(|(_, b)| b.drive.keys.contains(key)) {
            continue;
        }
        // An action on the same key names the button better than the key does.
        let shared = |b: &Button| {
            b.drive.actions.iter().any(|name| {
                input.find(name).is_some_and(|action| {
                    action
                        .bindings
                        .iter()
                        .any(|b| matches!(b, InputBinding::Key { key: k } if k == key))
                })
            })
        };
        match buttons.iter_mut().find(|(_, b)| shared(b)) {
            Some((_, button)) => button.drive.keys.push(key.clone()),
            None => buttons.push((
                key.clone(),
                Button {
                    label: key_label(key),
                    drive: Drive {
                        keys: vec![key.clone()],
                        actions: Vec::new(),
                    },
                    menu: key == "escape",
                    ..Button::default()
                },
            )),
        }
    }
    // The space bar is most games' main key, so it sits nearest the thumb.
    buttons.sort_by_key(|(id, b)| id != "space" && !b.drive.keys.iter().any(|k| k == "space"));
    let mut buttons: Vec<Button> = buttons.into_iter().map(|(_, button)| button).collect();
    buttons.iter_mut().for_each(|button| button.dress(input));
    for (stick, name) in sticks.iter_mut().zip(["Move", "Aim"]) {
        stick.label = name.into();
        let whole = stick.axes.iter().map(|(name, _)| name);
        let actions: Vec<String> = stick.vectors.iter().chain(whole).cloned().collect();
        dress(&mut stick.label, &mut stick.image, &actions, input);
    }
    Controls {
        sticks,
        buttons,
        look,
    }
}

/// Puts the first of `actions`' words and the first picture any has on a
/// control.
fn dress(label: &mut String, image: &mut String, actions: &[String], input: &InputConfig) {
    let mut found = actions
        .iter()
        .filter_map(|name| input.find(name))
        .peekable();
    if let Some(action) = found.peek() {
        *label = action.touch_name().to_string();
    }
    if let Some(action) = found.find(|action| !action.touch_image.is_empty()) {
        image.clone_from(&action.touch_image);
        // Its words go with its picture.
        *label = action.touch_name().to_string();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blocks::{Instruction, Strand};
    use crate::input::parse_binding;
    use crate::project::Project;
    use crate::scene::Mode;
    use crate::value::Op;

    fn down(op: &str, name: &str) -> Value {
        Value::op(Op::from_name(op), vec![Value::text(name)])
    }

    fn held(condition: Value) -> InstructionKind {
        InstructionKind::If {
            condition,
            body: Default::default(),
        }
    }

    fn pressed(key: &str) -> InstructionKind {
        InstructionKind::WhenKeyPressed { key: key.into() }
    }

    /// A starter project whose one actor has a strand per block, each under
    /// a green flag unless it is an event itself.
    fn project(kinds: Vec<InstructionKind>) -> Project {
        let mut project = Project::starter("Touch", Mode::TwoD);
        project.actors.truncate(1);
        let actor = &mut project.actors[0];
        actor.components = Default::default();
        actor.graph = Default::default();
        for kind in kinds {
            let mut strand = Strand::new(0, 0);
            if !kind.is_header() {
                strand
                    .instructions
                    .push(Instruction::new(InstructionKind::WhenStarted));
            }
            strand.instructions.push(Instruction::new(kind));
            actor.graph.strands.push(strand.into());
        }
        project
    }

    fn made(project: &Project) -> Controls {
        controls(&scene_reads(&project.actors), &project.settings.input)
    }

    /// Each stick's keys and actions, then the button labels.
    fn shown(controls: &Controls) -> (Vec<String>, String) {
        let stick = |stick: &Stick| {
            let sides = stick
                .sides
                .iter()
                .flat_map(|d| d.keys.iter().chain(&d.actions));
            let all: Vec<&str> = sides.chain(&stick.vectors).map(String::as_str).collect();
            all.join(" ")
        };
        let labels: Vec<&str> = controls.buttons.iter().map(|b| b.label.as_str()).collect();
        (
            controls.sticks.iter().map(stick).collect(),
            labels.join(" "),
        )
    }

    fn check(kinds: Vec<InstructionKind>, sticks: &[&str], buttons: &str) {
        let (a, b) = shown(&made(&project(kinds)));
        assert_eq!(
            (a, b.as_str()),
            (sticks.iter().map(|s| s.to_string()).collect(), buttons)
        );
    }

    fn keys(names: &str) -> Vec<InstructionKind> {
        names.split(',').map(|k| held(down("KeyDown", k))).collect()
    }

    #[test]
    fn keys_the_blocks_read_become_controls() {
        assert!(made(&project(vec![])).is_empty());
        check(vec![pressed("x")], &[], "X");
        check(vec![pressed("shift"), pressed("enter")], &[], "Shift Enter");
        check(
            keys("left arrow,right arrow"),
            &["left arrow right arrow"],
            "",
        );
        check(keys("w,a,s,d,7"), &["a d w s"], "7");
        // Letters that are not a full set stay letters.
        check(keys("a,s,d,f"), &[], "A S D F");
        // One way alone is a button.
        check(keys("up arrow"), &[], "Up");
        // The space bar goes first, and the phone has its own back button.
        check(keys("r,space,back"), &[], "Space R");
        check(keys("f5,banana"), &[], "");
    }

    #[test]
    fn a_key_worked_out_while_playing_shows_once_it_is_read() {
        let project = project(vec![held(Value::op(
            Op::from_name("KeyDown"),
            vec![Value::Var { name: "key".into() }],
        ))]);
        let reads = scene_reads(&project.actors);
        assert_eq!(reads, Reads::default());
        let mut later = Reads::default();
        later.key("E");
        let made = controls(&reads.with(&later), &project.settings.input);
        assert_eq!(shown(&made).1, "E");
        // A screen that tries every key is not asking for a button each.
        for c in 'a'..='z' {
            later.key(&c.to_string());
        }
        assert!(controls(&reads.with(&later), &project.settings.input).is_empty());
    }

    #[test]
    fn a_block_that_never_runs_asks_for_nothing() {
        let mut project = project(vec![pressed("x")]);
        let mut loose = Strand::new(0, 0);
        loose
            .instructions
            .push(Instruction::new(held(down("KeyDown", "q"))));
        project.actors[0].graph.strands.push(loose.into());
        assert_eq!(shown(&made(&project)).1, "X");
    }

    #[test]
    fn both_sets_of_directions_are_two_sticks_unless_they_mean_the_same() {
        let both = "w,a,s,d,up arrow,left arrow,down arrow,right arrow";
        let sticks = &["a d w s", "left arrow right arrow up arrow down arrow"];
        check(keys(both), sticks, "");
        let either = |a: &str, b: &str| {
            held(Value::op(
                Op::from_name("Or"),
                vec![down("KeyDown", a), down("KeyDown", b)],
            ))
        };
        let project = project(vec![
            either("a", "left arrow"),
            either("d", "right arrow"),
            either("w", "up arrow"),
            either("s", "down arrow"),
        ]);
        assert_eq!(made(&project).sticks.len(), 1);
    }

    #[test]
    fn actions_name_their_buttons_and_steer_the_stick() {
        let action = |name| held(down("ActionDown", name));
        check(vec![action("Jump")], &[], "Jump");
        check(vec![action("Left"), action("Right")], &["Left Right"], "");
        // An action whose name nobody defined, and one bound to the mouse.
        check(vec![action("Nothing"), action("Fire")], &[], "Fire");
        // The same key read both ways is one control.
        check(vec![action("Jump"), pressed("space")], &[], "Jump");
        check(
            vec![action("Left"), action("Right"), pressed("up arrow")],
            &["Left Right"],
            "Up",
        );
        check(
            [vec![action("Left"), action("Right")], keys("left arrow,a")].concat(),
            &["a left arrow Left Right"],
            "",
        );
    }

    #[test]
    fn letters_alone_steer_when_the_actions_come_in_pairs() {
        let mut project = project(vec![
            held(down("ActionDown", "Back off")),
            held(down("ActionDown", "Go")),
        ]);
        let input = &mut project.settings.input;
        input.actions.clear();
        input.actions.push(InputAction::new(
            "Back off",
            vec![parse_binding("a").unwrap()],
        ));
        input
            .actions
            .push(InputAction::new("Go", vec![parse_binding("e").unwrap()]));
        assert_eq!(shown(&made(&project)).1, "Back off Go");
        project.settings.input.actions[1].bindings = vec![parse_binding("d").unwrap()];
        assert_eq!(shown(&made(&project)).0, ["Back off Go"]);
    }

    #[test]
    fn a_player_motor_and_look_camera_ask_for_their_own() {
        use crate::components::ActorComponent;
        use crate::physics::motor::CharacterMotorSpec;
        let mut project = project(vec![]);
        project.settings.input.add_player_actions();
        let mut motor = CharacterMotorSpec::for_mode(Mode::ThreeD);
        motor.crouch_height = 0.0;
        project.actors[0]
            .components
            .insert(ActorComponent::CharacterMotor {
                motor: motor.clone(),
            });
        let walk = made(&project);
        assert_eq!(shown(&walk), (vec!["Move".into()], "Jump Sprint".into()));
        assert!(!walk.look);
        // Script and later-player motors are not this screen's to drive.
        motor.player = 1;
        project.actors[0].components = Default::default();
        project.actors[0]
            .components
            .insert(ActorComponent::CharacterMotor { motor });
        assert!(made(&project).is_empty());
        let input = &project.settings.input;
        let guest = |seat| {
            controls(
                &scene_reads_for(&project.actors, Some((seat, input))),
                input,
            )
        };
        assert_eq!(shown(&guest(1)), shown(&walk));
        assert!(guest(2).is_empty());
        let mut looks = Reads::default();
        looks.action("Look");
        assert!(controls(&looks, &project.settings.input).look);
    }

    #[test]
    fn guests_get_their_own_action_copies_on_the_local_touch_bindings() {
        let mut input = InputConfig::starter();
        input.add_player_actions();
        input.find_mut("Interact").unwrap().touch_label = "Build".into();
        for (name, seat) in [("Move", 1), ("Jump", 2), ("Interact", 1)] {
            input.actions.push(input.player_copy(name, seat).unwrap());
        }
        let reads = Reads {
            keys: vec!["u".into()],
            actions: ["Fire", "Move", "interact p2", "Jump P3", "Interact P2"]
                .map(String::from)
                .into(),
            look: true,
            ..Reads::default()
        };
        let second = reads.for_guest(&input, 1);
        assert!(second.keys.is_empty() && second.look);
        assert_eq!(second.actions, ["Move", "Interact"]);
        assert_eq!(
            shown(&controls(&second, &input)),
            (vec!["Move".into()], "Build".into())
        );
        assert_eq!(reads.for_guest(&input, 2).actions, ["Jump"]);
        assert_eq!(reads.for_guest(&input, 0).actions, ["Fire", "Move"]);
        assert!(reads.for_guest(&input, 3).actions.is_empty());
    }

    #[test]
    fn escape_goes_to_the_corner() {
        let project = project(vec![pressed("escape"), pressed("e")]);
        let made_ = made(&project);
        let menu: Vec<_> = made_.buttons.iter().filter(|b| b.menu).collect();
        assert_eq!((menu.len(), menu[0].label.as_str()), (1, "Esc"));
    }

    /// Hold and stick widgets, as the designer saves them.
    fn widget(control: UiTouchControl, action: &str) -> UiTouch {
        UiTouch {
            control,
            action: action.into(),
            ..UiTouch::default()
        }
    }

    #[test]
    fn an_action_puts_its_picture_and_words_on_its_control() {
        let mut project = project(vec![pressed("space"), pressed("e")]);
        let input = &mut project.settings.input;
        input.add_player_actions();
        let jump = input.find_mut("Jump").unwrap();
        jump.touch_image = "assets/jump.png".into();
        input.find_mut("Move").unwrap().touch_label = "Walk".into();
        let made_ = |project: &Project| {
            let mut reads = scene_reads(&project.actors);
            reads.action("Move");
            controls(&reads, &project.settings.input)
        };
        let controls = made_(&project);
        let looks: Vec<_> = controls
            .buttons
            .iter()
            .map(|b| (b.label.as_str(), b.image.as_str()))
            .collect();
        // The space key is Jump's, so it wears Jump's picture; E has no action.
        assert_eq!(looks, [("Jump", "assets/jump.png"), ("E", "")]);
        assert_eq!(controls.sticks[0].label, "Walk");
        project.settings.input.find_mut("Jump").unwrap().touch_label = "Leap".into();
        assert_eq!(made_(&project).buttons[0].label, "Leap");
        // Left out of a document that sets neither.
        let bare = serde_json::to_string(&InputAction::new("Dash", Vec::new())).unwrap();
        assert!(!bare.contains("touch"), "{bare}");
    }

    #[test]
    fn a_games_own_control_replaces_the_automatic_one() {
        let action = |name| held(down("ActionDown", name));
        let project = project(vec![
            action("Jump"),
            action("Fire"),
            action("Left"),
            action("Right"),
            pressed("up arrow"),
            pressed("down arrow"),
            pressed("space"),
        ]);
        let input = &project.settings.input;
        let all = made(&project);
        let left = |touches: &[UiTouch]| shown(&all.clone().without(&taken(touches), input));
        let jump = widget(UiTouchControl::Hold, "jump");
        assert_eq!(shown(&all).1, "Jump Fire");
        assert_eq!(left(std::slice::from_ref(&jump)).1, "Fire");
        // The space bar the game also reads comes along with Jump.
        let drive = all.hold(&jump);
        assert_eq!((drive.keys.len(), drive.actions.len()), (1, 1));
        // A widget that isn't a touch control takes nothing.
        assert_eq!(left(&[widget(UiTouchControl::None, "Jump")]), shown(&all));

        let mut pad = widget(UiTouchControl::Stick, "");
        (pad.left, pad.right) = ("Left".into(), "Right".into());
        let stick = all.stick(&pad, input);
        assert_eq!(stick.answers, [true, true, false, false]);
        assert_eq!(left(&[pad]).0, ["up arrow down arrow"]);
        // Taking three of the four leaves a button.
        let hold = |name: &str| widget(UiTouchControl::Hold, name);
        assert_eq!(left(&[hold("Left"), hold("Right")]).0.len(), 1);
    }

    #[test]
    fn a_touch_widget_says_what_it_needs() {
        let mut input = InputConfig::starter();
        input.add_player_actions();
        let says = |touch: &UiTouch| problem(touch, &input).unwrap_or_default();
        assert_eq!(says(&UiTouch::default()), "");
        assert_eq!(says(&widget(UiTouchControl::Hold, "Jump")), "");
        assert_eq!(says(&widget(UiTouchControl::Stick, "Move")), "");
        assert!(says(&widget(UiTouchControl::Hold, "")).contains("drives nothing"));
        assert!(says(&widget(UiTouchControl::Hold, "Dance")).contains("\"Dance\""));
        assert!(says(&widget(UiTouchControl::Stick, "Jump")).contains("on or off"));
        assert!(says(&widget(UiTouchControl::Hold, "Move")).contains("two axes"));
    }

    #[test]
    fn renaming_an_action_follows_it_into_the_interface() {
        let mut project = project(Vec::new());
        project.scenes[0].world.interface.nodes = vec![crate::ui_tree::UiNode {
            name: "jump".into(),
            touch: widget(UiTouchControl::Hold, "Jump"),
            place: crate::ui_tree::LayoutItem {
                mode: crate::ui_tree::Placement::at(Default::default(), [0.0; 2]),
                ..Default::default()
            },
            ..Default::default()
        }];
        project.rename_input_action("Jump", "Leap").unwrap();
        let screen = &project.scenes[0].world.interface;
        assert_eq!(screen.nodes[0].touch.action, "Leap");
        // It survives the flat form the designer edits.
        let flat = screen.lower().unwrap();
        assert_eq!(flat.widgets[0].touch.action, "Leap");
        assert_eq!(&crate::ui_tree::UiScreen::from_edit(screen, &flat), screen);
    }

    #[test]
    fn the_setting_stays_out_of_a_document_that_keeps_it_on() {
        let mut input = InputConfig::starter();
        assert!(!serde_json::to_string(&input).unwrap().contains("touch"));
        let old: InputConfig = serde_json::from_str("{}").unwrap();
        assert!(old.touch_controls);
        input.touch_controls = false;
        let text = serde_json::to_string(&input).unwrap();
        assert_eq!(serde_json::from_str::<InputConfig>(&text).unwrap(), input);
    }

    #[test]
    fn a_running_game_reports_what_it_reads_on_any_thread() {
        crate::init();
        watch();
        let before = watched_revision();
        let read = || {
            let _ = down("KeyDown", "Q").eval();
            let _ = down("ActionValue", "Dash").eval();
        };
        std::thread::spawn(read).join().unwrap();
        read();
        let (reads, now) = watched();
        assert!(reads.keys.contains(&"q".to_string()), "{reads:?}");
        assert!(reads.actions.contains(&"Dash".to_string()));
        assert_ne!(before, now);
        watch();
        assert!(!watched().0.actions.contains(&"Dash".to_string()));
    }
}
