//! The embedded-preview sidecar: an MJPEG server on loopback plus the frame
//! capture and input injection behind it.
//!
//! The editor's viewport reads `http://127.0.0.1:{port}/preview.mjpg`
//! directly, so video never clogs the stdin/stdout control pipe. Control
//! (on/off, resize, input, step) still travels as [`EditorMessage`]s, and the
//! port travels back as [`RuntimeMessage::PreviewReady`]. Windowed mode keeps
//! the OS window up beside the viewport; headless mode hides it and the
//! hidden window keeps rendering the same stream.

use bevy::input::mouse::{MouseScrollUnit, MouseWheel};
use bevy::input::touch::{TouchInput, TouchPhase};
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use blockloom_protocol::{GAME_SIZE, PreviewInput};
use std::io::Write;
use std::sync::{Arc, Mutex, mpsc};
// `std::time::Instant` panics on wasm (no OS clock there); `web_time` reads
// the browser's clock instead and wraps std everywhere else.
use web_time::{Duration, Instant};

/// How often a frame is captured while previewing.
const CAPTURE_INTERVAL: Duration = Duration::from_millis(66);
/// JPEG quality for preview frames: small enough to stream, clear enough to
/// read the game. Keeps the pipe at a few hundred KB/s.
const JPEG_QUALITY: u8 = 60;

// Keep only the newest image while a slow client is writing the previous one.
type LatestFrame = Arc<Mutex<Option<Arc<EncodedFrame>>>>;

struct EncodedFrame {
    #[cfg(all(test, target_os = "linux", feature = "multiplayer"))]
    encoded: i64,
    jpeg: Vec<u8>,
    layout: String,
}

#[derive(Component)]
struct CaptureLayout(Option<blockloom_protocol::InterfaceLayout>);

/// What the world draws at until the view says how big it is.
pub(crate) const SIZE: UVec2 = UVec2::new(GAME_SIZE.0, GAME_SIZE.1);
/// Bounds on a requested size, so a collapsed or huge view can't ask for
/// an image nothing can allocate.
pub(crate) const MIN_SIZE: u32 = 16;
pub(crate) const MAX_SIZE: u32 = 8192;

/// What the view shows the game at: physical pixels, and how many of them
/// make one logical pixel, so a HiDPI view looks the size a player's window
/// would rather than half of it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Viewport {
    pub size: UVec2,
    pub scale: f32,
}

impl Default for Viewport {
    fn default() -> Self {
        Self {
            size: SIZE,
            scale: 1.0,
        }
    }
}

impl Viewport {
    pub fn new(width: u32, height: u32, scale: f32) -> Self {
        let size = UVec2::new(width, height).clamp(UVec2::splat(MIN_SIZE), UVec2::splat(MAX_SIZE));
        let scale = if scale.is_finite() {
            scale.clamp(0.25, 8.0)
        } else {
            1.0
        };
        Self { size, scale }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn fit(
        self,
        ui_scale: &mut ResMut<bevy::ui::UiScale>,
        cameras: &mut Query<&mut Projection, With<crate::world::WorldCamera>>,
    ) {
        use bevy::camera::ScalingMode;
        let Viewport { size, scale } = self;
        if ui_scale.0 != scale {
            ui_scale.0 = scale;
        }
        let height = size.y as f32 / scale;
        for mut projection in cameras {
            let fitted = matches!(&*projection, Projection::Orthographic(ortho)
            if matches!(ortho.scaling_mode, ScalingMode::FixedVertical { viewport_height } if viewport_height == height));
            if !fitted && let Projection::Orthographic(ortho) = projection.as_mut() {
                ortho.scaling_mode = ScalingMode::FixedVertical {
                    viewport_height: height,
                };
            }
        }
    }
}

/// Preview streamer state on the main world.
#[derive(Resource)]
pub struct PreviewState {
    pub viewport: Viewport,
    pub enabled: bool,
    /// Hides the OS window while the stream keeps rendering it. The window
    /// stays hidden only while the sidecar is enabled; turning preview off
    /// shows it again.
    pub headless: bool,
    pub port: Option<u16>,
    pub next_capture: Instant,
    pending: Option<Entity>,
    /// Given up on, but Bevy may still finish them, and it panics when the
    /// entity is gone by then.
    late: Vec<(Instant, Entity)>,
    frames: LatestFrame,
    wake: Option<mpsc::SyncSender<()>>,
}

impl Default for PreviewState {
    fn default() -> Self {
        Self {
            viewport: Viewport::default(),
            enabled: false,
            headless: false,
            port: None,
            next_capture: Instant::now(),
            pending: None,
            late: vec![],
            frames: LatestFrame::default(),
            wake: None,
        }
    }
}

/// Pointer forwarded from the embedded viewport, in window pixels. Freshness
/// is tracked so a stale position never steers the game after the user looks
/// away.
#[derive(Resource, Default)]
pub struct PreviewPointer {
    pub pos: Option<Vec2>,
    pub seen: Option<Instant>,
    /// Movement since `publish_sensors` last consumed it, for the mouse-delta
    /// reporter. Drained once a frame.
    pub delta: Vec2,
    /// What the view last said about the keyboard. Once set, hovering no
    /// longer counts as attention.
    pub focus: Option<bool>,
}

/// Buttons held from the embedded viewport. Applied onto Bevy's own
/// [`ButtonInput`]s each frame, so downstream systems read one truth.
#[derive(Resource, Default)]
pub struct PreviewButtons {
    pub left: bool,
    pub right: bool,
    pub middle: bool,
    /// A left press that hasn't been consumed by `detect_clicks` yet. Edges
    /// are levelled by the round trip, so this rebuilds the edge.
    pub left_edge: bool,
}

/// Key codes held from the embedded viewport, by Bevy [`KeyCode`] name.
#[derive(Resource, Default)]
pub struct PreviewKeys {
    pub held: std::collections::HashSet<String>,
}

/// Fingers down on the embedded viewport, in window pixels, so a lost focus
/// can lift every one of them.
#[derive(Resource, Default)]
pub struct PreviewTouches {
    pub held: std::collections::HashMap<u64, Vec2>,
}

/// Starts the sidecar: binds loopback on an ephemeral port, serves MJPEG on a
/// thread, and answers the port. Idempotent while already serving.
pub fn start_preview(state: &mut PreviewState) -> Option<u16> {
    if state.enabled && state.port.is_some() {
        return state.port;
    }
    let listener = std::net::TcpListener::bind("127.0.0.1:0").ok()?;
    let port = listener.local_addr().ok()?.port();
    listener.set_nonblocking(false).ok()?;
    let frames = LatestFrame::default();
    let reader = frames.clone();
    let (wake, ready) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("preview-http".to_string())
        .spawn(move || serve(listener, reader, ready))
        .ok()?;
    state.frames = frames;
    state.wake = Some(wake);
    state.enabled = true;
    state.port = Some(port);
    state.next_capture = Instant::now();
    Some(port)
}

/// Wake a waiting stream even if the world will never draw again.
pub fn stop_preview(state: &mut PreviewState) {
    state.enabled = false;
    state.headless = false;
    state.port = None;
    state.wake = None;
    state.pending = None;
}

/// Minimal HTTP server: `GET /preview.mjpg` streams multipart JPEG,
/// `GET /frame.jpg` serves one frame. Single-threaded and blocking per
/// connection; the editor holds at most one stream plus polls.
fn serve(listener: std::net::TcpListener, frames: LatestFrame, ready: mpsc::Receiver<()>) {
    for stream in listener.incoming() {
        let mut stream = match stream {
            Ok(stream) => stream,
            Err(_) => continue,
        };
        let mut head = [0u8; 1024];
        let Ok(n) = std::io::Read::read(&mut stream, &mut head) else {
            continue;
        };
        let head = String::from_utf8_lossy(&head[..n]);
        let first = head.lines().next().unwrap_or_default();
        if first.starts_with("GET /frame.jpg") {
            serve_single(&mut stream, &frames);
        } else if serve_stream(&mut stream, &frames, &ready).is_ok() {
            break;
        }
    }
}

fn serve_single(stream: &mut std::net::TcpStream, frames: &LatestFrame) {
    let body = frames.lock().ok().and_then(|guard| guard.clone());
    match body {
        Some(frame) => {
            let jpeg = &frame.jpeg;
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                jpeg.len()
            );
            let _ = stream.write_all(jpeg);
        }
        None => {
            let _ = stream.write_all(
                b"HTTP/1.1 503 No frame yet\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
        }
    }
}

// A write error lets the listener accept a reconnect. Channel closure ends the session.
fn serve_stream(
    stream: &mut impl Write,
    frames: &LatestFrame,
    ready: &mpsc::Receiver<()>,
) -> std::io::Result<()> {
    stream.write_all(
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: {}\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n",
            blockloom_protocol::PREVIEW_MIME
        )
        .as_bytes(),
    )?;
    let mut last: Option<Arc<EncodedFrame>> = None;
    loop {
        let latest = frames.lock().unwrap().clone();
        if let Some(frame) = latest
            && last
                .as_ref()
                .is_none_or(|old| old.jpeg != frame.jpeg || old.layout != frame.layout)
        {
            #[cfg(all(test, target_os = "linux", feature = "multiplayer"))]
            eprintln!(
                "092 stream {} {}",
                crate::lan::remote::probe_time(),
                frame.encoded
            );
            write_frame(stream, &frame.jpeg, &frame.layout)?;
            last = Some(frame);
        }
        if ready.recv().is_err() {
            return Ok(());
        }
    }
}

fn write_frame(stream: &mut impl Write, jpeg: &[u8], layout: &str) -> std::io::Result<()> {
    stream.write_all(
        format!(
            "--blockloom-frame\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\nX-Blockloom-Interface: {}\r\n\r\n",
            jpeg.len(), layout
        )
        .as_bytes(),
    )?;
    stream.write_all(jpeg)?;
    stream.write_all(b"\r\n")?;
    stream.flush()
}

/// Whether a frame is due. Throttled so capture costs ~15fps, not every frame.
pub fn capture_due(state: &PreviewState) -> bool {
    state.enabled && Instant::now() >= state.next_capture
}

/// Encodes a Bevy image as JPEG for the stream.
pub fn encode_jpeg(image: &Image) -> Option<Vec<u8>> {
    let dynamic = image.clone().try_into_dynamic().ok()?;
    let rgb = dynamic.to_rgb8();
    let (width, height) = (rgb.width(), rgb.height());
    let mut out = Vec::new();
    let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, JPEG_QUALITY);
    use image::ImageEncoder;
    encoder
        .write_image(rgb.as_raw(), width, height, image::ExtendedColorType::Rgb8)
        .ok()?;
    Some(out)
}

/// Folds one forwarded input event into the preview input resources. Window
/// scaling maps preview pixels onto window pixels.
pub fn apply_input(
    input: &PreviewInput,
    pointer: &mut PreviewPointer,
    buttons: &mut PreviewButtons,
    keys: &mut PreviewKeys,
    window_size: Vec2,
) {
    let now = Instant::now();
    match input {
        PreviewInput::MouseMove { x, y, w, h } => {
            move_pointer(pointer, *x, *y, *w, *h, window_size, now);
        }
        PreviewInput::MouseButton {
            button,
            down,
            x,
            y,
            w,
            h,
        } => {
            move_pointer(pointer, *x, *y, *w, *h, window_size, now);
            match button {
                0 => {
                    if *down && !buttons.left {
                        buttons.left_edge = true;
                    }
                    buttons.left = *down;
                }
                1 => buttons.right = *down,
                2 => buttons.middle = *down,
                _ => {}
            }
        }
        PreviewInput::Key { code, down } => {
            if *down {
                keys.held.insert(code.clone());
            } else {
                keys.held.remove(code);
            }
        }
        PreviewInput::MouseDelta { dx, dy } => pointer.delta += Vec2::new(*dx, *dy),
        PreviewInput::Scroll { x, y, w, h, .. } => {
            move_pointer(pointer, *x, *y, *w, *h, window_size, now);
        }
        PreviewInput::Focus { focused } => {
            pointer.focus = Some(*focused);
            // No key-ups follow a lost focus, so nothing may stay held.
            if !focused {
                keys.held.clear();
                *buttons = PreviewButtons::default();
            }
        }
        PreviewInput::Resize { .. } | PreviewInput::Text { .. } | PreviewInput::Touch { .. } => {}
    }
}

/// Turns a forwarded touch into Bevy's own, so `Touches` tracks it the way a
/// real touch screen's would. `None` for a finger nothing knows about.
pub fn touch_input(
    touches: &mut PreviewTouches,
    id: u64,
    phase: blockloom_protocol::TouchPhase,
    at: Vec2,
) -> Option<TouchInput> {
    use blockloom_protocol::TouchPhase as Phase;
    let phase = match phase {
        Phase::Start => {
            touches.held.insert(id, at);
            TouchPhase::Started
        }
        Phase::Move => {
            *touches.held.get_mut(&id)? = at;
            TouchPhase::Moved
        }
        Phase::End => {
            touches.held.remove(&id)?;
            TouchPhase::Ended
        }
        Phase::Cancel => {
            touches.held.remove(&id)?;
            TouchPhase::Canceled
        }
    };
    Some(TouchInput {
        phase,
        position: at,
        window: Entity::PLACEHOLDER,
        force: None,
        id,
    })
}

/// Cancels every finger still down, for a view that lost focus.
fn lift_touches(touches: &mut PreviewTouches) -> Vec<TouchInput> {
    touches
        .held
        .drain()
        .map(|(id, at)| TouchInput {
            phase: TouchPhase::Canceled,
            position: at,
            window: Entity::PLACEHOLDER,
            force: None,
            id,
        })
        .collect()
}

fn move_pointer(
    pointer: &mut PreviewPointer,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    window: Vec2,
    now: Instant,
) {
    let next = preview_to_window(x, y, w, h, window);
    if let Some(prev) = pointer.pos {
        pointer.delta += next - prev;
    }
    pointer.pos = Some(next);
    pointer.seen = Some(now);
}

pub fn preview_to_window(x: f32, y: f32, w: f32, h: f32, window: Vec2) -> Vec2 {
    if w <= 0.0 || h <= 0.0 {
        return Vec2::new(x, y);
    }
    Vec2::new(x / w * window.x, y / h * window.y)
}

/// Whether the preview pointer is fresh enough to steer the game.
pub fn pointer_live(pointer: &PreviewPointer) -> bool {
    pointer.focus != Some(false)
        && pointer.pos.is_some()
        && pointer
            .seen
            .is_some_and(|seen| seen.elapsed() < Duration::from_secs(5))
}

/// Parses a forwarded key name into a [`KeyCode`]: Bevy's own variant names,
/// which are also `KeyboardEvent.code`'s (`KeyW`, `Space`, `ArrowLeft`).
pub fn parse_key(code: &str) -> Option<KeyCode> {
    Some(match code {
        "KeyA" => KeyCode::KeyA,
        "KeyB" => KeyCode::KeyB,
        "KeyC" => KeyCode::KeyC,
        "KeyD" => KeyCode::KeyD,
        "KeyE" => KeyCode::KeyE,
        "KeyF" => KeyCode::KeyF,
        "KeyG" => KeyCode::KeyG,
        "KeyH" => KeyCode::KeyH,
        "KeyI" => KeyCode::KeyI,
        "KeyJ" => KeyCode::KeyJ,
        "KeyK" => KeyCode::KeyK,
        "KeyL" => KeyCode::KeyL,
        "KeyM" => KeyCode::KeyM,
        "KeyN" => KeyCode::KeyN,
        "KeyO" => KeyCode::KeyO,
        "KeyP" => KeyCode::KeyP,
        "KeyQ" => KeyCode::KeyQ,
        "KeyR" => KeyCode::KeyR,
        "KeyS" => KeyCode::KeyS,
        "KeyT" => KeyCode::KeyT,
        "KeyU" => KeyCode::KeyU,
        "KeyV" => KeyCode::KeyV,
        "KeyW" => KeyCode::KeyW,
        "KeyX" => KeyCode::KeyX,
        "KeyY" => KeyCode::KeyY,
        "KeyZ" => KeyCode::KeyZ,
        "Digit0" => KeyCode::Digit0,
        "Digit1" => KeyCode::Digit1,
        "Digit2" => KeyCode::Digit2,
        "Digit3" => KeyCode::Digit3,
        "Digit4" => KeyCode::Digit4,
        "Digit5" => KeyCode::Digit5,
        "Digit6" => KeyCode::Digit6,
        "Digit7" => KeyCode::Digit7,
        "Digit8" => KeyCode::Digit8,
        "Digit9" => KeyCode::Digit9,
        "Numpad0" => KeyCode::Numpad0,
        "Numpad1" => KeyCode::Numpad1,
        "Numpad2" => KeyCode::Numpad2,
        "Numpad3" => KeyCode::Numpad3,
        "Numpad4" => KeyCode::Numpad4,
        "Numpad5" => KeyCode::Numpad5,
        "Numpad6" => KeyCode::Numpad6,
        "Numpad7" => KeyCode::Numpad7,
        "Numpad8" => KeyCode::Numpad8,
        "Numpad9" => KeyCode::Numpad9,
        "NumpadAdd" => KeyCode::NumpadAdd,
        "NumpadSubtract" => KeyCode::NumpadSubtract,
        "NumpadMultiply" => KeyCode::NumpadMultiply,
        "NumpadDivide" => KeyCode::NumpadDivide,
        "NumpadDecimal" => KeyCode::NumpadDecimal,
        "NumpadEqual" => KeyCode::NumpadEqual,
        "NumpadComma" => KeyCode::NumpadComma,
        "NumpadEnter" => KeyCode::NumpadEnter,
        "NumLock" => KeyCode::NumLock,
        "Minus" => KeyCode::Minus,
        "Equal" => KeyCode::Equal,
        "BracketLeft" => KeyCode::BracketLeft,
        "BracketRight" => KeyCode::BracketRight,
        "Backslash" => KeyCode::Backslash,
        "IntlBackslash" => KeyCode::IntlBackslash,
        "IntlRo" => KeyCode::IntlRo,
        "IntlYen" => KeyCode::IntlYen,
        "Semicolon" => KeyCode::Semicolon,
        "Quote" => KeyCode::Quote,
        "Backquote" => KeyCode::Backquote,
        "Comma" => KeyCode::Comma,
        "Period" => KeyCode::Period,
        "Slash" => KeyCode::Slash,
        "Space" => KeyCode::Space,
        "ArrowUp" => KeyCode::ArrowUp,
        "ArrowDown" => KeyCode::ArrowDown,
        "ArrowLeft" => KeyCode::ArrowLeft,
        "ArrowRight" => KeyCode::ArrowRight,
        "Home" => KeyCode::Home,
        "End" => KeyCode::End,
        "PageUp" => KeyCode::PageUp,
        "PageDown" => KeyCode::PageDown,
        "Insert" => KeyCode::Insert,
        "Delete" => KeyCode::Delete,
        "Enter" => KeyCode::Enter,
        "Escape" => KeyCode::Escape,
        "Tab" => KeyCode::Tab,
        "Backspace" => KeyCode::Backspace,
        "CapsLock" => KeyCode::CapsLock,
        "ScrollLock" => KeyCode::ScrollLock,
        "PrintScreen" => KeyCode::PrintScreen,
        "Pause" => KeyCode::Pause,
        "ContextMenu" => KeyCode::ContextMenu,
        "ShiftLeft" => KeyCode::ShiftLeft,
        "ShiftRight" => KeyCode::ShiftRight,
        "ControlLeft" => KeyCode::ControlLeft,
        "ControlRight" => KeyCode::ControlRight,
        "AltLeft" => KeyCode::AltLeft,
        "AltRight" => KeyCode::AltRight,
        "SuperLeft" | "MetaLeft" => KeyCode::SuperLeft,
        "SuperRight" | "MetaRight" => KeyCode::SuperRight,
        "F1" => KeyCode::F1,
        "F2" => KeyCode::F2,
        "F3" => KeyCode::F3,
        "F4" => KeyCode::F4,
        "F5" => KeyCode::F5,
        "F6" => KeyCode::F6,
        "F7" => KeyCode::F7,
        "F8" => KeyCode::F8,
        "F9" => KeyCode::F9,
        "F10" => KeyCode::F10,
        "F11" => KeyCode::F11,
        "F12" => KeyCode::F12,
        "F13" => KeyCode::F13,
        "F14" => KeyCode::F14,
        "F15" => KeyCode::F15,
        "F16" => KeyCode::F16,
        "F17" => KeyCode::F17,
        "F18" => KeyCode::F18,
        "F19" => KeyCode::F19,
        "F20" => KeyCode::F20,
        "F21" => KeyCode::F21,
        "F22" => KeyCode::F22,
        "F23" => KeyCode::F23,
        "F24" => KeyCode::F24,
        _ => return None,
    })
}

// ─── Systems ─────────────────────────────────────────────────────────────────

/// Drains the editor-forwarded input queue onto the preview input resources
/// and Bevy's own button inputs, so the unchanged downstream systems
/// (`detect_clicks`, `publish_sensors`) read one truth. Runs first in the
/// Update chain, right after `pump_editor`.
pub fn drain_preview_inputs(
    mut engine: NonSendMut<crate::engine::Engine>,
    mut pointer: ResMut<PreviewPointer>,
    mut buttons: ResMut<PreviewButtons>,
    mut keys: ResMut<PreviewKeys>,
    mut touches: ResMut<PreviewTouches>,
    mut touch_out: MessageWriter<TouchInput>,
    mut wheel_out: MessageWriter<MouseWheel>,
    mut manager: ResMut<crate::ui::UiManager>,
    mut mouse_buttons: ResMut<ButtonInput<MouseButton>>,
    mut key_buttons: ResMut<ButtonInput<KeyCode>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    target: Option<Res<PreviewTarget>>,
    workbench: Option<Res<crate::workbench::WorkbenchHost>>,
    thumbs: Option<Res<crate::touch_controls::TouchControls>>,
    #[cfg(any(target_os = "linux", target_os = "windows"))] surface: Option<
        Res<crate::embed::GameSurface>,
    >,
) {
    let inputs = std::mem::take(&mut engine.preview_inputs);
    if inputs.is_empty() {
        return;
    }
    let fenced = workbench.is_some_and(|w| w.is_fenced());
    let window_size = windows
        .single()
        .map(|window| Vec2::new(window.width(), window.height()))
        .unwrap_or_else(|_| target.map_or(SIZE, |target| target.size).as_vec2());
    // Embedded, the pointer lands on the shared image rather than a window.
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    let window_size = surface.map_or(window_size, |surface| surface.size());
    for input in inputs {
        match &input {
            PreviewInput::Text { text } => {
                if !fenced {
                    type_preview_text(&mut manager, &mut engine, text);
                }
            }
            PreviewInput::Touch {
                id,
                phase,
                x,
                y,
                w,
                h,
            } => {
                let at = preview_to_window(*x, *y, *w, *h, window_size);
                if let Some(touch) = touch_input(&mut touches, *id, *phase, at) {
                    touch_out.write(touch);
                }
            }
            _ => {
                apply_input(&input, &mut pointer, &mut buttons, &mut keys, window_size);
                match input {
                    // Read by `scroll_ui_lists` later this same frame.
                    PreviewInput::Scroll { dx, dy, line, .. } => {
                        wheel_out.write(MouseWheel {
                            unit: if line {
                                MouseScrollUnit::Line
                            } else {
                                MouseScrollUnit::Pixel
                            },
                            x: dx,
                            y: dy,
                            window: Entity::PLACEHOLDER,
                            phase: TouchPhase::Moved,
                        });
                    }
                    // No touch-ends follow a lost focus either.
                    PreviewInput::Focus { focused: false } => {
                        touch_out.write_batch(lift_touches(&mut touches));
                    }
                    _ => {}
                }
            }
        }
    }
    // Forwarded input means attention on the preview, which the OS window
    // behind the editor would otherwise never report, unless the view says.
    engine.window_focused = pointer.focus.unwrap_or(true);
    // Mirror onto Bevy's inputs. Repeated presses are transition-only inside
    // `ButtonInput`, so holding doesn't retrigger an edge.
    set_button(&mut mouse_buttons, MouseButton::Left, buttons.left);
    set_button(&mut mouse_buttons, MouseButton::Right, buttons.right);
    set_button(&mut mouse_buttons, MouseButton::Middle, buttons.middle);
    let mut wanted: std::collections::HashSet<KeyCode> = std::collections::HashSet::new();
    for code in &keys.held {
        if let Some(key) = parse_key(code) {
            wanted.insert(key);
        }
    }
    // Release whatever the preview no longer holds, press what it does.
    for held in key_buttons.get_pressed().copied().collect::<Vec<_>>() {
        // An on-screen button holds its own keys down.
        if !wanted.contains(&held) && !thumbs.as_ref().is_some_and(|t| t.holds(held)) {
            key_buttons.release(held);
        }
    }
    for key in wanted {
        key_buttons.press(key);
    }
}

fn set_button(input: &mut ButtonInput<MouseButton>, button: MouseButton, down: bool) {
    if down {
        input.press(button);
    } else {
        input.release(button);
    }
}

/// Types forwarded text into the focused in-game input, through the same
/// per-character rules a physical keystroke goes through.
fn type_preview_text(
    manager: &mut crate::ui::UiManager,
    engine: &mut crate::engine::Engine,
    text: &str,
) {
    if !engine.running {
        return;
    }
    let Some(focused) = manager.focus().map(str::to_string) else {
        return;
    };
    let Some(node) = manager.get(&focused) else {
        return;
    };
    let (allow, ceiling) = (node.allow(), node.max_length());
    let mut current = node.value.as_text();
    let before = current.clone();
    for ch in text.chars() {
        if let Some(next) = blockloom_core::ui::typed(&current, ch, allow, ceiling) {
            current = next;
        }
    }
    if current != before
        && let Some(value) =
            manager.changed(&focused, blockloom_core::value::Evaluated::Text(current))
    {
        engine.fire(blockloom_core::vm::Event::UiChanged { id: focused, value });
    }
}

#[derive(Resource)]
pub(crate) struct PreviewTarget {
    image: Handle<Image>,
    pub size: UVec2,
}

#[cfg(not(target_arch = "wasm32"))]
impl PreviewTarget {
    fn new(images: &mut Assets<Image>, size: UVec2) -> Self {
        let mut image = Image::new_target_texture(
            size.x,
            size.y,
            bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb,
            None,
        );
        image.texture_descriptor.usage |= bevy::render::render_resource::TextureUsages::COPY_SRC;
        Self {
            image: images.add(image),
            size,
        }
    }
}

/// Render to an image when the host owns the only window. Hidden window
/// surfaces can disappear from the renderer or stay mapped on Wayland.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn run_offscreen(mode: blockloom_core::scene::Mode, engine: crate::engine::Engine) {
    use bevy::{app::ScheduleRunnerPlugin, window::ExitCondition};
    let mut app = App::new();
    crate::worldgen::add_source(&mut app);
    app.add_plugins(
        DefaultPlugins
            .set(WindowPlugin {
                primary_window: None,
                exit_condition: ExitCondition::DontExit,
                ..default()
            })
            .set(crate::asset_plugin())
            .disable::<bevy::winit::WinitPlugin>(),
    )
    .add_plugins(ScheduleRunnerPlugin::run_loop(Duration::from_secs_f64(
        1.0 / 60.0,
    )));
    crate::add_world(&mut app, mode, engine);
    let target = PreviewTarget::new(&mut app.world_mut().resource_mut::<Assets<Image>>(), SIZE);
    app.insert_resource(target)
        .add_systems(Update, aim_preview.after(crate::world::rebuild_world));
    app.run();
}

#[cfg(not(target_arch = "wasm32"))]
fn aim_preview(
    state: Res<PreviewState>,
    mut target: ResMut<PreviewTarget>,
    mut images: ResMut<Assets<Image>>,
    mut ui_scale: ResMut<bevy::ui::UiScale>,
    mut projections: Query<&mut Projection, With<crate::world::WorldCamera>>,
    mut cameras: Query<&mut bevy::camera::RenderTarget, With<crate::world::WorldCamera>>,
) {
    use bevy::camera::RenderTarget;
    if target.size != state.viewport.size {
        *target = PreviewTarget::new(&mut images, state.viewport.size);
    }
    state.viewport.fit(&mut ui_scale, &mut projections);
    for mut current in &mut cameras {
        if !matches!(&*current,RenderTarget::Image(image) if image.handle == target.image) {
            *current = RenderTarget::from(target.image.clone());
        }
    }
}

/// Captures after layout, so geometry is frozen with the screenshot request.
pub fn capture_preview_frame(
    in_flight: Query<(), With<bevy::render::view::window::screenshot::Capturing>>,
    target: Option<Res<PreviewTarget>>,
    mut state: ResMut<PreviewState>,
    design: Res<crate::ui_design::DesignSession>,
    mut commands: Commands,
) {
    if !capture_due(&state) {
        return;
    }
    if let Some(id) = state.pending
        && let Ok(mut capture) = commands.get_entity(id)
    {
        // Bevy can skip a retired render target without a completion event.
        if state.next_capture.elapsed() < Duration::from_secs(1) {
            return;
        }
        // Retire the request before it can compete with the next one on the same target.
        capture.try_remove::<(
            bevy::render::view::window::screenshot::Screenshot,
            CaptureLayout,
        )>();
        state.late.push((Instant::now(), id));
    }
    state.late.retain(|&(since, id)| {
        // Bevy adds Captured on the original entity, even after a long GPU stall.
        let Ok(mut capture) = commands.get_entity(id) else {
            return false;
        };
        if in_flight.contains(id) {
            return false;
        }
        if since.elapsed() < Duration::from_secs(60) {
            return true;
        }
        capture.try_despawn();
        false
    });
    #[cfg(all(test, target_os = "linux", feature = "multiplayer"))]
    eprintln!("092 request {}", crate::lan::remote::probe_time());
    // Count GPU readback and encoding toward the 66 ms budget.
    state.next_capture = Instant::now() + CAPTURE_INTERVAL;
    state.pending = Some(
        commands
            .spawn((
                target.map_or_else(
                    bevy::render::view::window::screenshot::Screenshot::primary_window,
                    |target| {
                        bevy::render::view::window::screenshot::Screenshot::image(
                            target.image.clone(),
                        )
                    },
                ),
                CaptureLayout(design.last.clone()),
            ))
            .observe(on_screenshot)
            .id(),
    );
}

fn on_screenshot(
    trigger: On<bevy::render::view::window::screenshot::ScreenshotCaptured>,
    mut state: ResMut<PreviewState>,
    captures: Query<&CaptureLayout>,
) {
    if !state.enabled || state.pending != Some(trigger.entity) {
        return;
    }
    state.pending = None;
    if let Some(jpeg) = encode_jpeg(&trigger.image) {
        let layout = captures.get(trigger.entity).ok().and_then(|v| v.0.as_ref());
        state.publish(EncodedFrame {
            #[cfg(all(test, target_os = "linux", feature = "multiplayer"))]
            encoded: crate::lan::remote::probe_time(),
            jpeg,
            layout: layout
                .and_then(|v| serde_json::to_string(v).ok())
                .unwrap_or_default(),
        });
    }
}

impl PreviewState {
    fn publish(&self, frame: EncodedFrame) {
        *self.frames.lock().unwrap() = Some(Arc::new(frame));
        if let Some(wake) = &self.wake {
            // A pending notification already covers this replacement.
            let _ = wake.try_send(());
        }
    }
}

/// Hides the OS window while headless previewing, shows it otherwise. The
/// hidden window keeps rendering, so screenshots keep flowing; on platforms
/// where hiding is unsupported (Wayland) the window simply stays up.
pub fn apply_preview_visibility(
    state: Res<PreviewState>,
    mut windows: Query<&mut Window, With<PrimaryWindow>>,
) {
    let wanted = !(state.enabled && state.headless);
    if let Ok(mut window) = windows.single_mut()
        && window.visible != wanted
    {
        window.visible = wanted;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn offscreen_resize_updates_the_image_and_logical_camera_height() {
        use crate::world::WorldCamera;
        use bevy::camera::{RenderTarget, ScalingMode};

        let mut app = App::new();
        let mut images = Assets::default();
        let target = PreviewTarget::new(&mut images, SIZE);
        app.insert_resource(images)
            .insert_resource(target)
            .init_resource::<bevy::ui::UiScale>()
            .init_resource::<PreviewState>()
            .add_systems(Update, aim_preview);
        let id = app
            .world_mut()
            .spawn((
                WorldCamera,
                Projection::Orthographic(OrthographicProjection::default_2d()),
                RenderTarget::default(),
            ))
            .id();
        for (width, height, scale) in [(798, 1768, 2.), (1280, 720, 1.), (1280, 720, 2.)] {
            app.world_mut().resource_mut::<PreviewState>().viewport =
                Viewport::new(width, height, scale);
            app.update();
            let world = app.world();
            let target = world.resource::<PreviewTarget>();
            let image = world
                .resource::<Assets<Image>>()
                .get(&target.image)
                .unwrap();
            assert_eq!(image.size(), UVec2::new(width, height));
            assert_eq!(world.resource::<bevy::ui::UiScale>().0, scale);
            let camera = world.entity(id);
            assert!(
                matches!(camera.get::<RenderTarget>(), Some(RenderTarget::Image(t)) if t.handle == target.image)
            );
            let Some(Projection::Orthographic(ortho)) = camera.get::<Projection>() else {
                panic!()
            };
            assert!(
                matches!(ortho.scaling_mode, ScalingMode::FixedVertical { viewport_height } if viewport_height == height as f32 / scale)
            );
        }
    }

    #[test]
    fn stream_coalesces_replacements_and_keeps_layout_changes() {
        let (wake, ready) = mpsc::sync_channel(1);
        let mut state = PreviewState {
            wake: Some(wake),
            ..default()
        };
        let frame = |pixel, layout: &str| EncodedFrame {
            #[cfg(all(test, target_os = "linux", feature = "multiplayer"))]
            encoded: 0,
            jpeg: vec![pixel],
            layout: layout.into(),
        };
        state.publish(frame(1, "old"));
        state.publish(frame(2, "new"));
        assert_eq!(ready.try_recv(), Ok(()));
        assert_eq!(ready.try_recv(), Err(mpsc::TryRecvError::Empty));
        let (sent, read) = mpsc::channel();
        struct Sink(Vec<u8>, mpsc::Sender<Vec<u8>>);
        impl Write for Sink {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.0.extend_from_slice(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                self.1.send(std::mem::take(&mut self.0)).unwrap();
                Ok(())
            }
        }
        let frames = state.frames.clone();
        let worker =
            std::thread::spawn(move || serve_stream(&mut Sink(Vec::new(), sent), &frames, &ready));
        let next = || read.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(next().ends_with(b"new\r\n\r\n\x02\r\n"));
        state.publish(frame(2, "new"));
        state.publish(frame(2, "layout"));
        assert!(next().ends_with(b"layout\r\n\r\n\x02\r\n"));
        stop_preview(&mut state);
        worker.join().unwrap().unwrap();
        assert!(read.try_recv().is_err());
    }

    #[test]
    fn slow_readback_cannot_queue_another_screenshot() {
        let mut app = App::new();
        app.insert_resource(PreviewState {
            enabled: true,
            ..default()
        })
        .init_resource::<crate::ui_design::DesignSession>()
        .add_systems(Last, capture_preview_frame);
        app.update();
        let mut query = app
            .world_mut()
            .query_filtered::<Entity, With<CaptureLayout>>();
        let id = query.single(app.world()).unwrap();
        app.world_mut().resource_mut::<PreviewState>().next_capture = Instant::now();
        app.update();
        assert_eq!(query.single(app.world()).unwrap(), id);
        app.world_mut().despawn(id);
        app.update();
        let second = query.single(app.world()).unwrap();
        assert_ne!(second, id);
        app.world_mut().resource_mut::<PreviewState>().next_capture =
            Instant::now() - Duration::from_secs(2);
        app.update();
        assert_ne!(query.single(app.world()).unwrap(), second);
        assert!(app.world().get_entity(second).is_ok());
        assert!(
            app.world()
                .get::<bevy::render::view::window::screenshot::Screenshot>(second)
                .is_none()
        );
        let state = app.world().resource::<PreviewState>();
        assert_ne!(state.pending, Some(second));
        assert_eq!(state.late[0].1, second);
        let mut state = app.world_mut().resource_mut::<PreviewState>();
        state.late[0].0 = Instant::now() - Duration::from_secs(61);
        state.pending = None;
        state.next_capture = Instant::now();
        app.update();
        assert!(app.world().get_entity(second).is_err());
    }

    #[test]
    fn late_gpu_completion_can_retire_the_old_request_without_replacing_the_new_frame() {
        use bevy::render::view::window::screenshot::*;
        let (tx, rx) = std::sync::mpsc::channel();
        let mut app = App::new();
        app.insert_resource(PreviewState {
            enabled: true,
            ..default()
        })
        .init_resource::<crate::ui_design::DesignSession>()
        .insert_resource(CapturedScreenshots(Arc::new(Mutex::new(rx))))
        .add_systems(Update, trigger_screenshots)
        .add_systems(Last, capture_preview_frame);
        app.update();
        let first = app.world().resource::<PreviewState>().pending.unwrap();
        app.world_mut().entity_mut(first).insert(Capturing);
        app.world_mut().resource_mut::<PreviewState>().next_capture =
            Instant::now() - Duration::from_secs(2);
        app.update();
        let second = app.world().resource::<PreviewState>().pending.unwrap();
        assert_ne!(first, second);
        assert!(app.world().get::<Screenshot>(first).is_none());
        assert!(app.world().get::<CaptureLayout>(first).is_none());
        tx.send((first, Image::default())).unwrap();
        app.update();
        assert!(app.world().get::<Captured>(first).is_some());
        assert_eq!(app.world().resource::<PreviewState>().pending, Some(second));
    }

    #[test]
    fn streamed_frame_carries_its_frozen_layout_even_for_identical_pixels() {
        let mut stream = Vec::new();
        let layout = serde_json::json!({"revision": 9, "generation": 3, "viewport": [960,720], "widgets": [{"id": "line\nbreak"}]}).to_string();
        write_frame(&mut stream, &[1, 2, 3], &layout).unwrap();
        let header_end = stream.windows(4).position(|p| p == b"\r\n\r\n").unwrap();
        let headers = std::str::from_utf8(&stream[..header_end]).unwrap();
        assert!(headers.contains("Content-Length: 3"));
        let metadata = headers
            .lines()
            .find_map(|l| l.strip_prefix("X-Blockloom-Interface: "))
            .unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(metadata).unwrap()["revision"],
            9
        );
        assert_eq!(&stream[header_end + 4..header_end + 7], &[1, 2, 3]);
    }

    #[test]
    fn a_locked_view_moves_by_raw_motion_and_a_lost_focus_lets_go() {
        let mut pointer = PreviewPointer::default();
        let mut buttons = PreviewButtons::default();
        let mut keys = PreviewKeys::default();
        let size = Vec2::new(960.0, 720.0);
        let mut apply = |input: PreviewInput, pointer: &mut PreviewPointer| {
            apply_input(&input, pointer, &mut buttons, &mut keys, size)
        };
        apply(PreviewInput::Focus { focused: true }, &mut pointer);
        apply(
            PreviewInput::MouseMove {
                x: 10.0,
                y: 10.0,
                w: 960.0,
                h: 720.0,
            },
            &mut pointer,
        );
        apply(
            PreviewInput::Key {
                code: "KeyW".into(),
                down: true,
            },
            &mut pointer,
        );
        apply(PreviewInput::MouseDelta { dx: 3.5, dy: -2.0 }, &mut pointer);
        apply(PreviewInput::MouseDelta { dx: 1.5, dy: 0.0 }, &mut pointer);
        // Raw motion isn't scaled onto the window, and never moves the position.
        assert_eq!(pointer.delta, Vec2::new(5.0, -2.0));
        assert_eq!(pointer.pos, Some(Vec2::new(10.0, 10.0)));
        assert!(pointer_live(&pointer));

        apply(PreviewInput::Focus { focused: false }, &mut pointer);
        // No key-up ever comes for a key held while focus left.
        assert!(keys.held.is_empty());
        // Hovering an unfocused view steers nothing.
        assert!(!pointer_live(&pointer));
    }

    #[test]
    fn touches_track_their_finger_and_a_lost_focus_lifts_them() {
        use blockloom_protocol::TouchPhase as Phase;
        let mut touches = PreviewTouches::default();
        // A finger nothing started is not news.
        assert!(touch_input(&mut touches, 1, Phase::Move, Vec2::ZERO).is_none());
        let start = touch_input(&mut touches, 1, Phase::Start, Vec2::new(4.0, 5.0)).unwrap();
        assert_eq!(start.phase, TouchPhase::Started);
        touch_input(&mut touches, 2, Phase::Start, Vec2::ONE).unwrap();
        let moved = touch_input(&mut touches, 1, Phase::Move, Vec2::new(6.0, 5.0)).unwrap();
        assert_eq!(moved.position, Vec2::new(6.0, 5.0));
        touch_input(&mut touches, 2, Phase::End, Vec2::ONE).unwrap();
        let lifted = lift_touches(&mut touches);
        assert_eq!(lifted.len(), 1);
        assert_eq!(lifted[0].phase, TouchPhase::Canceled);
        assert_eq!(lifted[0].position, Vec2::new(6.0, 5.0));
        assert!(touches.held.is_empty());
    }

    #[test]
    fn keys_the_old_mapping_dropped_now_arrive() {
        assert_eq!(parse_key("Numpad1"), Some(KeyCode::Numpad1));
        assert_eq!(parse_key("BracketLeft"), Some(KeyCode::BracketLeft));
        assert_eq!(parse_key("Backquote"), Some(KeyCode::Backquote));
        assert_eq!(parse_key("ShiftRight"), Some(KeyCode::ShiftRight));
        // F13-F24 arrive from the view too, F23 being the Copilot key's tap.
        assert_eq!(parse_key("F13"), Some(KeyCode::F13));
        assert_eq!(parse_key("F23"), Some(KeyCode::F23));
        assert_eq!(parse_key("F24"), Some(KeyCode::F24));
        assert_eq!(parse_key("F25"), None);
    }
}
