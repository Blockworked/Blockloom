//! A phone's keyboard. Browsers open it only for a real field focused inside
//! the tap, so the page asks what text input is under a finger, focuses a field
//! of its own and hands back what that field holds.

use crate::engine::Engine;
use crate::ui::UiManager;
use bevy::prelude::*;
use bevy::ui::{ComputedNode, UiGlobalTransform};
use bevy::window::PrimaryWindow;
use blockloom_core::ui::{TextCaret, UiAllow, UiKind};
use blockloom_core::value::Evaluated;
use blockloom_core::vm::Event;
use std::cell::RefCell;
use wasm_bindgen::prelude::*;

struct Field {
    id: String,
    /// In CSS pixels from the canvas's corner.
    place: Rect,
    text: String,
    allow: UiAllow,
    ceiling: usize,
}

thread_local! {
    /// The text inputs a finger can reach, the topmost last.
    static FIELDS: RefCell<Vec<Field>> = const { RefCell::new(Vec::new()) };
    /// The input the page types into, and what it typed since the last frame.
    static TYPING: RefCell<Option<(String, Option<String>)>> = const { RefCell::new(None) };
}

/// The words in the text input at a point on the canvas, in CSS pixels.
/// Nothing when there is none. What [`type_text`] says goes there from now on.
#[wasm_bindgen]
pub fn text_input_at(x: f32, y: f32) -> Option<String> {
    let found = FIELDS.with_borrow(|fields| {
        let at = Vec2::new(x, y);
        let field = fields.iter().rev().find(|field| field.place.contains(at))?;
        Some((field.id.clone(), field.text.clone()))
    });
    TYPING.set(found.clone().map(|(id, _)| (id, None)));
    found.map(|(_, text)| text)
}

/// Replaces the words in that input. Answers with what it accepted.
#[wasm_bindgen]
pub fn type_text(text: String) -> String {
    TYPING.with_borrow_mut(|typing| {
        let Some((id, typed)) = typing else {
            return text;
        };
        let kept = FIELDS.with_borrow(|fields| {
            let Some(field) = fields.iter().find(|field| field.id == *id) else {
                return text;
            };
            let (mut kept, mut caret) = (String::new(), TextCaret::default());
            for ch in text.chars().filter(|ch| !ch.is_control()) {
                caret.insert(&mut kept, ch, field.allow, field.ceiling);
            }
            kept
        });
        *typed = Some(kept.clone());
        kept
    })
}

pub(crate) fn register(app: &mut App) {
    app.add_systems(
        Update,
        type_from_page.before(crate::world::type_into_focused_input),
    )
    .add_systems(
        PostUpdate,
        find_fields.after(bevy::ui::UiSystems::PostLayout),
    );
}

fn type_from_page(mut engine: NonSendMut<Engine>, mut manager: ResMut<UiManager>) {
    let typed = TYPING.with_borrow_mut(|typing| {
        let (id, text) = typing.as_mut()?;
        Some((id.clone(), text.take()?))
    });
    let Some((id, text)) = typed.filter(|_| engine.running) else {
        return;
    };
    let Some(value) = manager.changed(&id, Evaluated::Text(text)) else {
        return;
    };
    if let Some(node) = manager.get_mut(&id) {
        let settled = node.value.as_text();
        node.caret.end(&settled, false);
        node.dirty = true;
    }
    engine.fire(Event::UiChanged { id, value });
}

fn find_fields(
    manager: Res<UiManager>,
    windows: Query<&Window, With<PrimaryWindow>>,
    boxes: Query<(&ComputedNode, &UiGlobalTransform)>,
) {
    let scale = windows.iter().next().map_or(1., Window::scale_factor);
    let fields = manager.ids().iter().filter_map(|id| {
        let node = manager.get(id)?;
        if node.kind != UiKind::Input || !manager.answers(id) {
            return None;
        }
        let place = crate::world::screen_rect(&boxes, node.entity)?;
        Some(Field {
            id: id.clone(),
            place: Rect::from_corners(place.min / scale, place.max / scale),
            text: node.value.as_text(),
            allow: node.allow(),
            ceiling: node.max_length(),
        })
    });
    let fields = fields.collect();
    FIELDS.set(fields);
}
