//! A keyboard to point at. It comes up under a headset player's eyes while a
//! text input has the keyboard, and what it types goes the way real keys do,
//! so every input's own rules hold.

use super::Headset;
use crate::panels::{Aimed, KEYBOARD, Panel};
use crate::ui::UiManager;
use bevy::input::ButtonState;
use bevy::input::keyboard::{Key, KeyboardInput, NativeKeyCode};
use bevy::prelude::*;
use bevy::window::PrimaryWindow;

/// Across, and down: every row is this many keys wide.
const ACROSS: f32 = 11.0;
const DOWN: f32 = 5.0;
const GAP: f32 = 3.0;
/// How long a key is held before it repeats, and how often then.
const HOLD: f32 = 0.45;
const REPEAT: f32 = 0.07;

const RESTING: Color = Color::srgb(0.16, 0.18, 0.22);
const POINTED: Color = Color::srgb(0.27, 0.32, 0.4);
const PRESSED: Color = Color::srgb(0.3, 0.6, 1.0);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Cap {
    Write(char),
    Space,
    Delete,
    Left,
    Right,
    Shift,
    /// Between the letters and the signs.
    Signs,
    Done,
}

impl Cap {
    fn face(self, signs: bool) -> String {
        match self {
            Cap::Write(ch) => return ch.to_string(),
            Cap::Space => "space",
            Cap::Delete => "del",
            Cap::Left => "<",
            Cap::Right => ">",
            Cap::Shift => "shift",
            Cap::Signs if signs => "abc",
            Cap::Signs => "#+=",
            Cap::Done => "done",
        }
        .into()
    }

    /// The key a real keyboard would send.
    fn key(self) -> Option<Key> {
        Some(match self {
            Cap::Write(ch) => Key::Character(ch.to_string().into()),
            Cap::Space => Key::Space,
            Cap::Delete => Key::Backspace,
            Cap::Left => Key::ArrowLeft,
            Cap::Right => Key::ArrowRight,
            Cap::Done => Key::Enter,
            Cap::Shift | Cap::Signs => return None,
        })
    }

    fn repeats(self) -> bool {
        matches!(self, Cap::Delete | Cap::Left | Cap::Right)
    }
}

/// What the keyboard shows and what is held on it.
#[derive(Resource, Default)]
pub(super) struct Keyboard {
    signs: bool,
    /// Capitals for one letter.
    shift: bool,
    pointed: Option<usize>,
    held: Option<(usize, f32)>,
}

impl Keyboard {
    /// Every key, and where: in key widths from the top left.
    fn caps(&self) -> Vec<(Cap, Rect)> {
        let written = |row: &str| -> Vec<(Cap, f32)> {
            row.chars()
                .map(|ch| {
                    let ch = if self.shift {
                        ch.to_ascii_uppercase()
                    } else {
                        ch
                    };
                    (Cap::Write(ch), 1.0)
                })
                .collect()
        };
        let mut rows = vec![written("1234567890")];
        rows[0].push((Cap::Delete, 1.0));
        if self.signs {
            rows.extend(["!@#$%^&*()_", "-+=/\\|<>[]~", "`{}:;\"',.?€"].map(written));
        } else {
            rows.extend(["qwertyuiop-", "asdfghjkl'@"].map(written));
            let mut last = vec![(Cap::Shift, 2.0)];
            last.extend(written("zxcvbnm,."));
            rows.push(last);
        }
        rows.push(vec![
            (Cap::Signs, 1.5),
            (Cap::Left, 1.0),
            (Cap::Space, 5.0),
            (Cap::Right, 1.0),
            (Cap::Done, 2.5),
        ]);
        let mut caps = Vec::new();
        for (row, keys) in rows.into_iter().enumerate() {
            let mut x = 0.0;
            for (cap, width) in keys {
                let from = Vec2::new(x, row as f32);
                caps.push((cap, Rect::from_corners(from, from + Vec2::new(width, 1.0))));
                x += width;
            }
        }
        caps
    }

    /// The key at a spot given as a fraction of the panel.
    fn at(&self, spot: Vec2) -> Option<usize> {
        let spot = spot * Vec2::new(ACROSS, DOWN);
        self.caps().iter().position(|(_, at)| at.contains(spot))
    }

    fn cap(&self, index: usize) -> Cap {
        self.caps()[index].0
    }

    /// Follows the pointer for a frame and says what it typed.
    fn step(&mut self, pointed: Option<usize>, pressed: bool, down: bool, dt: f32) -> Option<Cap> {
        self.pointed = pointed;
        if pressed {
            let index = pointed?;
            self.held = Some((index, HOLD));
            let cap = self.cap(index);
            match cap {
                Cap::Shift => self.shift = !self.shift,
                Cap::Signs => (self.signs, self.shift) = (!self.signs, false),
                Cap::Write(_) => self.shift = false,
                _ => {}
            }
            return Some(cap);
        }
        let (index, left) = self.held?;
        if !down || pointed != Some(index) {
            self.held = None;
            return None;
        }
        let left = left - dt;
        if left > 0.0 || !self.cap(index).repeats() {
            self.held = Some((index, left));
            return None;
        }
        self.held = Some((index, REPEAT));
        Some(self.cap(index))
    }
}

pub fn register(app: &mut App) {
    app.init_resource::<Keyboard>()
        .add_systems(Update, draw.after(crate::panels::sync));
}

/// Types what the pointing hand presses. Runs with the controllers, ahead of
/// everything that reads keys.
pub(super) fn type_keys(
    mut keyboard: ResMut<Keyboard>,
    headset: Option<Res<Headset>>,
    manager: Res<UiManager>,
    aimed: Res<Aimed>,
    time: Res<Time<Real>>,
    panels: Query<&Panel>,
    windows: Query<Entity, With<PrimaryWindow>>,
    mut typed: MessageWriter<KeyboardInput>,
) {
    if headset.is_none() || manager.focus().is_none() {
        if keyboard.held.is_some() || keyboard.signs || keyboard.shift {
            *keyboard = Keyboard::default();
        }
        return;
    }
    let pointed = aimed
        .at
        .as_ref()
        .filter(|at| at.panel == KEYBOARD)
        .zip(panels.iter().find(|panel| panel.key == KEYBOARD))
        .and_then(|(at, panel)| keyboard.at(at.physical / panel.pixels()));
    let (pressed, down) = aimed.press();
    let Some(cap) = keyboard.step(pointed, pressed, down, time.delta_secs()) else {
        return;
    };
    let (Some(key), Some(window)) = (cap.key(), windows.iter().next()) else {
        return;
    };
    let text = match &key {
        Key::Character(text) => Some(text.clone()),
        Key::Space => Some(" ".into()),
        _ => None,
    };
    for state in [ButtonState::Pressed, ButtonState::Released] {
        typed.write(KeyboardInput {
            // Nowhere on a real keyboard, so a game's own keys stay up.
            key_code: KeyCode::Unidentified(NativeKeyCode::Unidentified),
            logical_key: key.clone(),
            state,
            text: text.clone(),
            repeat: false,
            window,
        });
    }
}

#[derive(Component)]
struct CapNode(usize);

/// Draws the keys, afresh when what is on them changes.
fn draw(
    mut commands: Commands,
    keyboard: Res<Keyboard>,
    panels: Query<&Panel>,
    mut caps: Query<(&CapNode, &mut BackgroundColor)>,
    mut drawn: Local<Option<(Entity, bool, bool)>>,
) {
    let root = panels
        .iter()
        .find(|panel| panel.key == KEYBOARD)
        .and_then(Panel::root);
    let Some(root) = root else {
        *drawn = None;
        return;
    };
    let look = |index: usize| {
        if keyboard.held.is_some_and(|(held, _)| held == index) {
            PRESSED
        } else if keyboard.pointed == Some(index) {
            POINTED
        } else {
            RESTING
        }
    };
    let now = Some((root, keyboard.signs, keyboard.shift));
    if *drawn == now {
        for (cap, mut color) in &mut caps {
            color.set_if_neq(BackgroundColor(look(cap.0)));
        }
        return;
    }
    *drawn = now;
    commands
        .entity(root)
        .despawn_related::<Children>()
        .with_children(|root| {
            for (index, (cap, at)) in keyboard.caps().into_iter().enumerate() {
                let part = |of: f32, whole: f32| Val::Percent(of / whole * 100.0);
                root.spawn((
                    CapNode(index),
                    Node {
                        position_type: PositionType::Absolute,
                        left: part(at.min.x, ACROSS),
                        top: part(at.min.y, DOWN),
                        width: part(at.width(), ACROSS),
                        height: part(at.height(), DOWN),
                        border: UiRect::all(Val::Px(GAP)),
                        border_radius: BorderRadius::all(Val::Px(12.0)),
                        align_items: AlignItems::Center,
                        justify_content: JustifyContent::Center,
                        ..default()
                    },
                    BorderColor::all(Color::srgb(0.07, 0.08, 0.1)),
                    BackgroundColor(look(index)),
                ))
                .with_child((
                    Text::new(cap.face(keyboard.signs)),
                    TextFont::from_font_size(FontSize::Px(34.0)),
                    TextColor(Color::WHITE),
                ));
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(keyboard: &mut Keyboard, cap: Cap) -> Option<Cap> {
        let index = keyboard.caps().iter().position(|(c, _)| *c == cap).unwrap();
        let typed = keyboard.step(Some(index), true, true, 0.01);
        keyboard.step(None, false, false, 0.01);
        typed
    }

    #[test]
    fn every_key_is_under_its_own_spot_and_the_rows_are_full() {
        for signs in [false, true] {
            let keyboard = Keyboard { signs, ..default() };
            let caps = keyboard.caps();
            let covered: f32 = caps.iter().map(|(_, at)| at.width()).sum();
            assert_eq!(covered, ACROSS * DOWN);
            for (index, (_, at)) in caps.iter().enumerate() {
                let spot = at.center() / Vec2::new(ACROSS, DOWN);
                assert_eq!(keyboard.at(spot), Some(index));
            }
        }
    }

    #[test]
    fn shift_is_for_one_letter() {
        let mut keyboard = Keyboard::default();
        press(&mut keyboard, Cap::Shift);
        assert_eq!(press(&mut keyboard, Cap::Write('Q')), Some(Cap::Write('Q')));
        assert_eq!(press(&mut keyboard, Cap::Write('q')), Some(Cap::Write('q')));
    }

    #[test]
    fn delete_repeats_while_it_is_held_and_a_letter_never_does() {
        let mut keyboard = Keyboard::default();
        let index = |cap: Cap| {
            let caps = Keyboard::default().caps();
            caps.iter().position(|(c, _)| *c == cap)
        };
        let mut held = |cap: Cap| {
            let at = index(cap);
            let first = keyboard.step(at, true, true, 0.0).is_some() as usize;
            let more = (0..60).filter(|_| keyboard.step(at, false, true, 0.02).is_some());
            first + more.count()
        };
        assert!(held(Cap::Delete) > 6);
        assert_eq!(held(Cap::Write('a')), 1);
    }
}
