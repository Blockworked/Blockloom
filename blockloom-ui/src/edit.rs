//! Typing into the focused input and the scroll wheel over a list, for a
//! player that hands the core its keys and wheel instead of keeping its own
//! text fields: Loom's browser player and anything else the core drives.
//! The desktop player's typing follows the same caret rules.

use crate::input::{Boxes, Fired};
use crate::tree::Screen;
use blockloom_core::ui::UiProp;
use blockloom_core::value::Evaluated;

/// One thing a keyboard or an input method did to the focused input.
#[derive(Debug, Clone, PartialEq)]
pub enum TextEdit {
    /// Characters typed or pasted, each through the input's own rules.
    Insert(String),
    Backspace,
    Delete,
    /// Arrow keys: characters to move, and whether Shift grows the selection.
    Step {
        delta: isize,
        extend: bool,
    },
    Home {
        extend: bool,
    },
    End {
        extend: bool,
    },
    SelectAll,
    /// Enter, Escape or the phone's back button: the keyboard goes back.
    Release,
    /// An input method's composition so far, shown but not yet typed.
    Preedit(String),
    /// An input method's finished run, typed like `Insert`.
    Commit(String),
}

/// How far one line of a wheel scrolls, in logical pixels, as on the desktop.
pub const WHEEL_LINE: f32 = 24.;

impl Screen {
    /// Applies edits to the input that holds the keyboard, in order. A
    /// refused character is simply not typed. Answers the change, if the
    /// text changed, and nothing when no input is focused.
    pub fn edit(&mut self, edits: &[TextEdit]) -> Vec<Fired> {
        let mut out = Vec::new();
        let Some(id) = self.focus().map(str::to_string) else {
            return out;
        };
        let Some(node) = self.get(&id) else {
            return out;
        };
        let (allow, ceiling) = (node.allow(), node.max_length());
        let mut text = node.value.as_text();
        let before = text.clone();
        let mut caret = node.caret;
        caret.clamp(&text);
        let mut preedit = node.preedit.clone();
        let mut release = false;
        for edit in edits {
            match edit {
                TextEdit::Insert(typed) | TextEdit::Commit(typed) => {
                    if matches!(edit, TextEdit::Commit(_)) {
                        preedit.clear();
                    }
                    for ch in typed.chars().filter(|c| !c.is_control()) {
                        caret.insert(&mut text, ch, allow, ceiling);
                    }
                }
                TextEdit::Backspace => {
                    caret.backspace(&mut text);
                }
                TextEdit::Delete => {
                    caret.delete(&mut text);
                }
                TextEdit::Step { delta, extend } => caret.step(&text, *delta, *extend),
                TextEdit::Home { extend } => caret.home(*extend),
                TextEdit::End { extend } => caret.end(&text, *extend),
                TextEdit::SelectAll => caret.select_all(&text),
                TextEdit::Release => release = true,
                TextEdit::Preedit(shown) => {
                    preedit = shown.chars().filter(|c| !c.is_control()).collect();
                }
            }
        }
        if let Some(node) = self.get_mut(&id) {
            node.caret = caret;
            node.preedit = preedit;
        }
        if text != before
            && let Some(value) = self.changed(&id, Evaluated::Text(text))
        {
            if let Some(node) = self.get_mut(&id) {
                let settled = node.value.as_text();
                node.caret.clamp(&settled);
            }
            out.push(Fired::Changed {
                id: id.clone(),
                value,
            });
        }
        if release {
            self.focus_on(None);
        }
        out
    }

    /// Scrolls the list under a point by `dy` logical pixels of wheel (down
    /// is positive), kept between its top and the end of what it holds.
    /// Answers the list's `scroll` event, or nothing when no list is there.
    pub fn wheel(&mut self, point: [f32; 2], dy: f32, boxes: &Boxes) -> Vec<Fired> {
        if !dy.is_finite() || dy == 0. {
            return Vec::new();
        }
        let Some(hit) = self.hit(point, boxes) else {
            return Vec::new();
        };
        let Some(list) = self.scroll_owner(hit) else {
            return Vec::new();
        };
        let id = list.spec.id.clone();
        let Some([_, top, _, height]) = boxes.rect(&id) else {
            return Vec::new();
        };
        // Window pixels shrink with a screen that scales; scroll is the
        // screen's own.
        let scale = boxes.scale().max(0.01);
        let view = height / scale;
        let end = if list.kind.selectable() {
            let row = list.layout.as_ref().map_or(32., |l| l.row_height).max(1.);
            list.items.len() as f32 * row
        } else {
            // What its children reach below its top, as if it were not
            // scrolled at all.
            let bottom = self
                .ids()
                .iter()
                .filter(|child| self.get(child).is_some_and(|n| n.parent == id))
                .filter_map(|child| boxes.rect(child))
                .map(|[_, y, _, h]| (y + h - top) / scale)
                .fold(0f32, f32::max);
            bottom + list.scroll
        };
        let max = (end - view).max(0.);
        let next = (list.scroll + dy).clamp(0., max);
        if next != list.scroll {
            self.set(&id, UiProp::Scroll, &Evaluated::Number(next as f64));
        }
        vec![Fired::Event {
            id,
            event: "scroll",
        }]
    }
}
