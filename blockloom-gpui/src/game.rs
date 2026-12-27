pub mod viewport;
use crate::{
    backend::Command,
    stream::{self, Preview},
};
use gpui::{prelude::*, *};
use serde_json::{Value, json};
use std::{cell::Cell, rc::Rc, sync::mpsc::Sender};

pub struct HintChanged;
impl EventEmitter<HintChanged> for Game {}

#[derive(Default)]
struct Capture {
    running: bool,
    requested: bool,
    editing_3d: bool,
    suspended: bool,
}

impl Capture {
    fn set_mode(&mut self, running: bool, requested: bool, three_d: bool) {
        if running != self.running {
            // Stop must not turn a held game button into a scene camera drag.
            self.suspended = !running;
        }
        self.running = running;
        self.requested = running && requested;
        self.editing_3d = !running && three_d;
    }

    fn wanted(&self, focused: bool, right_held: bool) -> bool {
        focused && !self.suspended && (self.requested || (self.editing_3d && right_held))
    }
}

pub struct Game {
    pub parked: bool,
    /// What a run on a VR headset is up to, which draws in its own window.
    headset: Option<&'static str>,
    idle_refresh: Option<Task<()>>,
    pub hint: Option<&'static str>,
    escape_consumed: bool,
    #[cfg(target_os = "linux")]
    native: Option<crate::native::Native>,
    pub viewport: viewport::Request,
    pub frame_info: Option<(u32, u32, u32)>,
    area: Rc<Cell<Bounds<Pixels>>>,
    #[cfg(target_os = "linux")]
    startup_retry: Option<crate::ring::Route>,
    capture: Capture,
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
    pub fn new(
        commands: Sender<Command>,
        _route: &crate::ring::Route,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        cx.on_focus(&focus, window, |game, window, cx| {
            game.focus_changed(window.is_window_active());
            cx.notify();
        })
        .detach();
        cx.on_blur(&focus, window, |game, _, cx| {
            game.focus_changed(false);
            cx.notify();
        })
        .detach();
        cx.observe_window_activation(window, |game, window, cx| {
            cx.notify();
            game.focus_changed(window.is_window_active() && game.focus.is_focused(window))
        })
        .detach();
        Self {
            parked: false,
            headset: None,
            idle_refresh: None,
            hint: None,
            escape_consumed: false,
            viewport: Default::default(),
            frame_info: None,
            area: Default::default(),
            #[cfg(target_os = "linux")]
            native: crate::native::Native::new(window, _route).unwrap_or_else(|e| {
                eprintln!("Game view: {e:#}, using MJPEG");
                None
            }),
            #[cfg(target_os = "linux")]
            startup_retry: Some(_route.retry()),
            capture: Capture::default(),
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

    #[cfg(target_os = "linux")]
    pub fn direct(&self) -> bool {
        self.native.as_ref().is_some_and(|n| n.direct())
    }

    #[cfg(not(target_os = "linux"))]
    pub fn direct(&self) -> bool {
        false
    }

    fn render_size(&self) -> Option<viewport::Size> {
        #[cfg(target_os = "linux")]
        if self.direct() {
            return self.native.as_ref()?.size();
        }
        self.frame.as_ref().map(|f| f.size)
    }

    pub fn set_mode(
        &mut self,
        running: bool,
        requested: bool,
        three_d: bool,
        cx: &mut Context<Self>,
    ) {
        #[cfg(target_os = "linux")]
        if self.capture.running && !running {
            self.sync_touches(false);
        }
        self.capture.set_mode(running, requested, three_d);
        self.sync_refresh(cx);
        cx.notify();
    }

    fn release_lock(&mut self) {
        self.capture.suspended = true;
        #[cfg(target_os = "linux")]
        if let Some(native) = &mut self.native {
            native.unlock();
        }
    }

    pub fn connect(&mut self, port: Option<u16>, window: &mut Window, cx: &mut Context<Self>) {
        if port == self.port {
            return;
        }
        #[cfg(target_os = "linux")]
        self.sync_touches(false);
        self.reader = None;
        self.port = port;
        if !self.direct() {
            self.viewport.sent = viewport::DEFAULT_VIEWPORT;
        }
        self.drop_frame(window);
        self.bounds.set(Bounds::default());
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
                        game.drop_frame(window);
                        match result {
                            Ok(frame) => game.frame = Some(frame),
                            Err(e) => {
                                game.release_lock();
                                #[cfg(target_os = "linux")]
                                game.sync_touches(false);
                                game.bounds.set(Bounds::default());
                                game.status = format!("{e}. Reconnecting…");
                            }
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

    pub fn editing(&self, window: &Window) -> bool {
        self.focus.is_focused(window)
            && !self.parked
            && !self.capture.running
            && !(self.capture.editing_3d && self.held[1])
    }

    /// Follows a run on a headset: `looking`, `on` or `flat` (see the
    /// editor state's `headset`), or none.
    pub fn set_headset(&mut self, state: Option<&str>, cx: &mut Context<Self>) {
        let says = state.map(|state| match state {
            "looking" => "Looking for your VR headset…",
            "on" => "Playing on your VR headset. Its own window shows it here.",
            _ => {
                "No VR headset answered, so the game plays in its own window. The run log says why."
            }
        });
        if self.headset != says {
            self.headset = says;
            cx.notify();
        }
    }

    pub fn park(&mut self, parked: bool, cx: &mut Context<Self>) {
        self.parked = parked;
        self.sync_refresh(cx);
        if parked {
            self.area.set(Bounds::default());
            self.focus_changed(false);
            self.bounds.set(Bounds::default());
        }
        cx.notify();
    }

    // An idle background scene needs to service the socket, but not at display rate.
    fn sync_refresh(&mut self, cx: &mut Context<Self>) {
        if !self.parked || self.capture.running {
            self.idle_refresh = None;
        } else if self.idle_refresh.is_none() {
            self.idle_refresh = Some(cx.spawn(async move |game, cx| {
                loop {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(200))
                        .await;
                    if game.update(cx, |_, cx| cx.notify()).is_err() {
                        break;
                    }
                }
            }));
        }
    }

    pub fn clear_frame(&mut self, window: &mut Window) {
        self.focus_changed(false);
        self.bounds.set(Bounds::default());
        self.drop_frame(window);
    }

    fn drop_frame(&mut self, window: &mut Window) {
        if let Some(old) = self.frame.take() {
            let _ = window.drop_image(old.pixels);
        }
    }

    fn input(&self, value: Value) {
        let _ = self
            .commands
            .send(("preview_input", json!({"input":value})));
    }

    #[cfg(target_os = "linux")]
    fn sync_touches(&mut self, active: bool) -> bool {
        let Some(crate::native::Native::Wayland(host)) = &mut self.native else {
            return false;
        };
        let inputs = host.touches(active.then(|| self.bounds.get()));
        let listening = host.listening_for_touch();
        for input in inputs {
            if std::env::var_os("BLOCKLOOM_GPUI_TRACE").is_some()
                && let blockloom_protocol::PreviewInput::Touch { id, phase, .. } = &input
            {
                eprintln!("Game view: touch {id} {phase:?}");
            }
            self.input(json!(input));
        }
        listening
    }

    fn focus_changed(&mut self, focused: bool) {
        if !focused {
            #[cfg(target_os = "linux")]
            self.sync_touches(false);
            self.release_lock();
            self.escape_consumed = false;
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
            if index == 1 && self.capture.editing_3d {
                self.release_lock();
            }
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(target_os = "linux")]
        if let Some(native) = &mut self.native {
            let bounds = self.bounds.get();
            let want = self.capture.wanted(
                self.focus.is_focused(window) && window.is_window_active(),
                self.held[1],
            ) && bounds.size.width > px(0.)
                && bounds.size.height > px(0.);
            if !want {
                native.unlock();
            }
            let was_locked = native.locked();
            let (lost, delta) = native.motion(bounds, window.scale_factor());
            let acquiring = if lost {
                self.capture.suspended = true;
                native.unlock();
                false
            } else if want {
                native
                    .lock(window, bounds, self.held.contains(&true))
                    .unwrap_or_else(|e| {
                        eprintln!("Game view: {e:#}, click to retry pointer capture");
                        self.capture.suspended = true;
                        false
                    })
            } else {
                false
            };
            if !was_locked && native.locked() && matches!(native, crate::native::Native::Wayland(_))
            {
                // Let GPUI restore its own cursor on the first move after release.
                cx.global::<crate::CursorPlatform>()
                    .0
                    .hide_cursor_until_mouse_moves();
            }
            let hint = if native.locked() {
                Some("Esc to release pointer")
            } else if want && !acquiring {
                Some("Pointer lock unavailable")
            } else if self.capture.requested {
                Some("Click game to capture pointer")
            } else {
                None
            };
            if self.hint != hint {
                self.hint = hint;
                cx.emit(HintChanged);
            }
            if acquiring {
                window.request_animation_frame();
            }
            if native.locked() && delta != (0., 0.) {
                self.input(json!({"kind":"mouse_delta","dx":delta.0,"dy":delta.1}));
            }
        }
        #[cfg(target_os = "linux")]
        if self.sync_touches(
            self.capture.running
                && !self.parked
                && self.focus.is_focused(window)
                && window.is_window_active()
                && (self.frame.is_some() || (self.direct() && self.status.is_empty())),
        ) && !self.direct()
        {
            // MJPEG may stop sending frames while paused. Service the guest queue.
            window.request_animation_frame();
        }
        let previous = self.viewport.sent;
        self.viewport.update(
            self.area.get(),
            window.scale_factor(),
            std::time::Instant::now(),
        );
        if !self.direct() && self.port.is_some() {
            if self.viewport.pending() {
                window.request_animation_frame();
            }
            if self.viewport.sent != previous {
                let (width, height, scale) = self.viewport.sent;
                self.input(json!({"kind":"resize", "width":width, "height":height, "scale":scale}));
            }
        }
        #[cfg(target_os = "linux")]
        if self.headset.is_none()
            && let Some(native) = &mut self.native
            && native.direct()
        {
            if self.idle_refresh.is_none() {
                window.request_animation_frame();
            }
            match native.present(self.bounds.get(), window.scale_factor(), self.viewport.sent) {
                Ok(true) => {
                    self.startup_retry = None;
                    self.status.clear();
                }
                Ok(false) => {}
                Err(e) => {
                    native.fallback();
                    self.sync_touches(false);
                    self.bounds.set(Bounds::default());
                    // A child can exit after a successful import but before its
                    // first frame. Replace the listener before spawning another
                    // child so it cannot inherit the failed ring's slot state.
                    if let Some(route) = self.startup_retry.take() {
                        self.native = None;
                        self.native =
                            crate::native::Native::new(window, &route).unwrap_or_else(|err| {
                                eprintln!("Game view: cannot reopen GPU preview: {err:#}");
                                None
                            });
                    }
                    if self.native.as_ref().is_some_and(|n| n.direct()) {
                        eprintln!("Game view: {e:#}, restarting GPU preview");
                        self.status = "Restarting GPU preview…".into();
                    } else {
                        eprintln!("Game view: {e:#}, retrying with MJPEG");
                        self.status = "Starting compatibility preview…".into();
                    }
                    let _ = self.commands.send(("close_runtime", json!({})));
                    let _ = self.commands.send(("show_game", json!({})));
                }
            }
        }
        if self.parked {
            let sizing = self.viewport.sizing;
            let preview = div().size_full().bg(rgb(0x101014));
            let Some(frame) = &self.frame else {
                return preview;
            };
            let (size, pixels) = (frame.size, frame.pixels.clone());
            return preview.child(
                canvas(
                    |_, _, _| (),
                    move |area, _, window, _| {
                        let fitted = sizing.bounds(area, window.scale_factor(), size);
                        let _ =
                            window.paint_image(area, fitted, Default::default(), pixels, 0, false);
                    },
                )
                .size_full(),
            );
        }
        if let Some(says) = self.headset {
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgb(0x101014))
                .text_color(rgb(0xdddddf))
                .child(says);
        }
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
            .on_key_down(cx.listener(|game, e: &KeyDownEvent, window, cx| {
                #[cfg(target_os = "linux")]
                if e.keystroke.key == "escape"
                    && (game.escape_consumed || game.native.as_ref().is_some_and(|n| n.capturing()))
                {
                    game.escape_consumed = true;
                    game.release_lock();
                    if game.capture.editing_3d {
                        game.release(1, window.mouse_position());
                    }
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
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
                if e.keystroke.key == "escape" && std::mem::take(&mut game.escape_consumed) {
                    return;
                }
                if let Some(code) = key_code(&e.keystroke.key) {
                    game.input(json!({"kind":"key","code":code,"down":false}));
                }
            }))
            .on_mouse_move(cx.listener(|game, e: &MouseMoveEvent, _, _| {
                #[cfg(target_os = "linux")]
                if game.native.as_ref().is_some_and(|n| n.locked()) {
                    return;
                }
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
                        game.capture.suspended = false;
                        game.focus.focus(window, cx);
                        cx.notify();
                        game.held[i] = true;
                        game.pointer(
                            e.position,
                            json!({"kind":"mouse_button","button":i,"down":true}),
                        );
                    }),
                )
                .on_mouse_up(
                    button,
                    cx.listener(move |game, e: &MouseUpEvent, _, cx| {
                        game.release(i, e.position);
                        cx.notify();
                    }),
                )
                .on_mouse_up_out(
                    button,
                    cx.listener(move |game, e: &MouseUpEvent, _, cx| {
                        game.release(i, e.position);
                        cx.notify();
                    }),
                );
        }
        let dimensions = self.render_size();
        let sizing = self.viewport.sizing;
        let info = dimensions.map(|(w, h)| {
            let scale = window.scale_factor();
            let rect = sizing.bounds(self.area.get(), scale, (w, h));
            let percent = (100. * f32::from(rect.size.width) * scale / w as f32).round();
            (w, h, percent.min(100.) as u32)
        });
        if self.frame_info != info {
            self.frame_info = info;
            cx.emit(HintChanged);
        }
        let bounds = self.bounds.clone();
        let available = self.area.clone();
        let pixels = self.frame.as_ref().map(|frame| frame.pixels.clone());
        let direct = self.direct();
        if dimensions.is_none() || direct {
            view = view.child(self.status.clone());
        }
        view.child(
            canvas(
                |_, _, _| (),
                move |area, _, window, _| {
                    if available.replace(area) != area && !direct {
                        window.request_animation_frame();
                    }
                    if dimensions.is_none() && !direct {
                        return;
                    }
                    let fitted = sizing.bounds(
                        area,
                        window.scale_factor(),
                        dimensions.unwrap_or(blockloom_protocol::GAME_SIZE),
                    );
                    bounds.set(fitted);
                    if !direct && let Some(pixels) = pixels {
                        let _ =
                            window.paint_image(area, fitted, Default::default(), pixels, 0, false);
                    }
                },
            )
            .absolute()
            .size_full(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Capture, fit, key_code};

    #[test]
    fn suspend_until_click_even_when_the_running_game_repeats_its_request() {
        let mut capture = Capture::default();
        capture.set_mode(true, true, false);
        assert!(!capture.wanted(false, false));
        assert!(capture.wanted(true, false));
        capture.suspended = true;
        for requested in [true, false, true] {
            capture.set_mode(true, requested, false);
            assert!(!capture.wanted(true, true));
        }
        capture.suspended = false;
        assert!(capture.wanted(true, false));
        capture.set_mode(false, true, true);
        assert!(!capture.wanted(true, true));
    }

    #[test]
    fn right_drag_only_captures_in_a_focused_3d_editor() {
        let mut capture = Capture::default();
        assert!(!capture.wanted(true, true));
        capture.set_mode(false, false, true);
        assert!(!capture.wanted(true, false));
        assert!(!capture.wanted(false, true));
        assert!(capture.wanted(true, true));
        capture.suspended = true;
        capture.set_mode(false, false, true);
        assert!(!capture.wanted(true, true));
        capture.set_mode(true, false, true);
        assert!(!capture.wanted(true, true));
    }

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
