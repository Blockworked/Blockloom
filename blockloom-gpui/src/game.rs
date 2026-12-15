use crate::{
    backend::Command,
    stream::{self, Preview},
};
use gpui::{prelude::*, *};
use serde_json::{Value, json};
use std::{cell::Cell, rc::Rc, sync::mpsc::Sender};

pub struct Game {
    commands: Sender<Command>,
    pub focus: FocusHandle,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    frame: Option<Preview>,
    status: String,
    held: [bool; 3],
    modifiers: Modifiers,
    port: Option<u16>,
    reader: Option<Task<()>>,
}

impl Game {
    pub fn new(commands: Sender<Command>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        cx.on_focus(&focus, window, |game, _, _| game.focus_changed(true))
            .detach();
        cx.on_blur(&focus, window, |game, _, _| game.focus_changed(false))
            .detach();
        cx.observe_window_activation(window, |game, window, _| {
            game.focus_changed(window.is_window_active() && game.focus.is_focused(window))
        })
        .detach();
        Self {
            commands,
            focus,
            bounds: Default::default(),
            frame: None,
            status: "Starting game…".into(),
            held: [false; 3],
            modifiers: Modifiers::default(),
            port: None,
            reader: None,
        }
    }

    pub fn connect(&mut self, port: Option<u16>, window: &mut Window, cx: &mut Context<Self>) {
        if port == self.port {
            return;
        }
        self.reader = None;
        self.port = port;
        self.clear_frame(window);
        self.status = "Waiting for the game…".into();
        cx.notify();
        let Some(port) = port else { return };
        let frames = match stream::start(port) {
            Ok(frames) => frames,
            Err(e) => {
                self.status = format!("Cannot start preview ({e}): reopen Game");
                return;
            }
        };
        self.reader = Some(cx.spawn_in(window, async move |game, cx| {
            while let Ok(result) = frames.recv().await {
                if game
                    .update_in(cx, |game, window, cx| {
                        if game.port != Some(port) {
                            return;
                        }
                        game.clear_frame(window);
                        match result {
                            Ok(frame) => game.frame = Some(frame),
                            Err(e) => game.status = format!("{e}. Reconnecting…"),
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    pub fn clear_frame(&mut self, window: &mut Window) {
        if let Some(old) = self.frame.take() {
            let _ = window.drop_image(old.pixels);
        }
        self.bounds.set(Bounds::default());
    }

    fn input(&self, value: Value) {
        let _ = self
            .commands
            .send(("preview_input", json!({"input":value})));
    }

    fn focus_changed(&mut self, focused: bool) {
        if !focused {
            self.held.fill(false);
            self.modifiers = Modifiers::default();
        }
        self.input(json!({"kind":"focus","focused":focused}));
    }

    fn set_modifiers(&mut self, next: Modifiers) {
        let previous = std::mem::replace(&mut self.modifiers, next);
        for (code, was, down) in [
            ("ShiftLeft", previous.shift, next.shift),
            ("ControlLeft", previous.control, next.control),
            ("AltLeft", previous.alt, next.alt),
            ("SuperLeft", previous.platform, next.platform),
        ] {
            if was != down {
                self.input(json!({"kind":"key","code":code,"down":down}));
            }
        }
    }

    fn pointer(&self, at: Point<Pixels>, mut event: Value) {
        let b = self.bounds.get();
        if b.size.width <= px(0.) || b.size.height <= px(0.) {
            return;
        }
        event["x"] = json!(f32::from(at.x - b.origin.x));
        event["y"] = json!(f32::from(at.y - b.origin.y));
        event["w"] = json!(f32::from(b.size.width));
        event["h"] = json!(f32::from(b.size.height));
        self.input(event);
    }

    fn release(&mut self, index: usize, at: Point<Pixels>) {
        if std::mem::take(&mut self.held[index]) {
            self.pointer(
                at,
                json!({"kind":"mouse_button","button":index,"down":false}),
            );
        }
    }
}

fn fit(area: Bounds<Pixels>, aspect: f32) -> Bounds<Pixels> {
    let w = area.size.width.min(area.size.height * aspect);
    let h = w / aspect;
    Bounds::new(
        point(
            area.origin.x + (area.size.width - w) * 0.5,
            area.origin.y + (area.size.height - h) * 0.5,
        ),
        size(w, h),
    )
}

fn key_code(key: &str) -> Option<String> {
    if key.len() == 1 && key.as_bytes()[0].is_ascii_alphabetic() {
        return Some(format!("Key{}", key.to_ascii_uppercase()));
    }
    if key.len() == 1 && key.as_bytes()[0].is_ascii_digit() {
        return Some(format!("Digit{key}"));
    }
    if let Some(number) = key.strip_prefix('f').and_then(|s| s.parse::<u8>().ok())
        && (1..=24).contains(&number)
    {
        return Some(format!("F{number}"));
    }
    Some(
        match key {
            "left" => "ArrowLeft",
            "right" => "ArrowRight",
            "down" => "ArrowDown",
            "up" => "ArrowUp",
            "space" => "Space",
            "enter" => "Enter",
            "escape" => "Escape",
            "tab" => "Tab",
            "backspace" => "Backspace",
            "delete" => "Delete",
            "home" => "Home",
            "end" => "End",
            "pageup" => "PageUp",
            "pagedown" => "PageDown",
            "insert" => "Insert",
            "[" => "BracketLeft",
            "]" => "BracketRight",
            ";" => "Semicolon",
            "'" => "Quote",
            "`" => "Backquote",
            "\\" => "Backslash",
            "-" => "Minus",
            "=" => "Equal",
            "," => "Comma",
            "." => "Period",
            "/" => "Slash",
            _ => return None,
        }
        .into(),
    )
}

impl Render for Game {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut view = div()
            .relative()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(0x101014))
            .text_color(rgb(0xdddddf))
            .track_focus(&self.focus)
            .on_modifiers_changed(cx.listener(|game, e: &ModifiersChangedEvent, window, _| {
                if game.focus.is_focused(window) && window.is_window_active() {
                    game.set_modifiers(e.modifiers);
                }
            }))
            .on_key_down(cx.listener(|game, e: &KeyDownEvent, _, _| {
                game.set_modifiers(e.keystroke.modifiers);
                if !e.is_held
                    && let Some(code) = key_code(&e.keystroke.key)
                {
                    game.input(json!({"kind":"key","code":code,"down":true}));
                }
                if !e.keystroke.modifiers.control
                    && let Some(text) = &e.keystroke.key_char
                {
                    game.input(json!({"kind":"text","text":text}));
                }
            }))
            .on_key_up(cx.listener(|game, e: &KeyUpEvent, _, _| {
                if let Some(code) = key_code(&e.keystroke.key) {
                    game.input(json!({"kind":"key","code":code,"down":false}));
                }
            }))
            .on_mouse_move(cx.listener(|game, e: &MouseMoveEvent, _, _| {
                if game.bounds.get().contains(&e.position) || game.held.contains(&true) {
                    game.pointer(e.position, json!({"kind":"mouse_move"}));
                }
            }))
            .on_scroll(cx.listener(|game, e: &ScrollEvent, _, _| {
                if !game.bounds.get().contains(&e.position) {
                    return;
                }
                let (x, y, line) = match e.delta {
                    ScrollDelta::Lines(p) => (p.x, p.y, true),
                    ScrollDelta::Pixels(p) => (f32::from(p.x), f32::from(p.y), false),
                };
                game.pointer(
                    e.position,
                    json!({"kind":"scroll","dx":x,"dy":y,"line":line}),
                );
            }));
        for (i, button) in [MouseButton::Left, MouseButton::Right, MouseButton::Middle]
            .into_iter()
            .enumerate()
        {
            view = view
                .on_mouse_down(
                    button,
                    cx.listener(move |game, e: &MouseDownEvent, window, cx| {
                        if !game.bounds.get().contains(&e.position) {
                            return;
                        }
                        game.focus.focus(window, cx);
                        game.held[i] = true;
                        game.pointer(
                            e.position,
                            json!({"kind":"mouse_button","button":i,"down":true}),
                        );
                    }),
                )
                .on_mouse_up(
                    button,
                    cx.listener(move |game, e: &MouseUpEvent, _, _| game.release(i, e.position)),
                )
                .on_mouse_up_out(
                    button,
                    cx.listener(move |game, e: &MouseUpEvent, _, _| game.release(i, e.position)),
                );
        }
        let Some(frame) = &self.frame else {
            return view.child(self.status.clone());
        };
        let pixels = frame.pixels.clone();
        let aspect = frame.aspect;
        let bounds = self.bounds.clone();
        view.child(
            canvas(
                |_, _, _| (),
                move |area, _, window, _| {
                    let fitted = fit(area, aspect);
                    bounds.set(fitted);
                    let _ = window.paint_image(area, fitted, Default::default(), pixels, 0, false);
                },
            )
            .size_full(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{fit, key_code};
    #[test]
    fn maps_game_keys_to_runtime_codes() {
        for (key, code) in [
            ("w", "KeyW"),
            ("f", "KeyF"),
            ("f12", "F12"),
            ("1", "Digit1"),
            ("left", "ArrowLeft"),
            ("space", "Space"),
        ] {
            assert_eq!(key_code(key).as_deref(), Some(code));
        }
        assert!(key_code("f25").is_none());
    }
    use gpui::{Bounds, point, px, size};
    #[test]
    fn input_uses_the_visible_frame_after_resize() {
        let area = Bounds::new(point(px(20.), px(30.)), size(px(800.), px(600.)));
        assert_eq!(
            fit(area, 2.),
            Bounds::new(point(px(20.), px(130.)), size(px(800.), px(400.)))
        );
        assert_eq!(
            fit(area, 1.),
            Bounds::new(point(px(120.), px(30.)), size(px(600.), px(600.)))
        );
    }
}
