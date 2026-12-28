//! The Android player (Phase 6.5): a built game as its APK's native library.
//!
//! A build packs the staged game folder into the APK's assets and the runtime
//! plus scripts into `lib/<abi>/` (see `blockloom_core::android`). There is
//! no Java: the manifest names NativeActivity with this library, and the
//! entry below boots the world straight from the APK.
//!
//! What Android changes versus a desktop player:
//! - The pack comes from the asset manager, never `std::fs` beside a binary.
//!   Game files read through the `vfs` hook registered here, while images and
//!   the like load through Bevy's own Android asset reader.
//! - SDR only, no Solari: the shipped `.so` builds with neither (see
//!   `blockloom_core::android::build_runtime_so`), and `Launch::Android`
//!   refuses HDR the way the web launch does.
//! - Saves and caches live under the app's internal data dir: an APK's assets
//!   are read-only, and probe bakes ship pre-baked and are never rewritten.
//! - The world pauses on focus loss and resumes on return, the back button
//!   arrives as the `back` key (a visible modal swallows it, like clicks),
//!   and a focused text input raises the soft keyboard. Touch and gamepads
//!   are Bevy's own mobile input; there is no second stack.
//! - Display cutout insets come from the activity's content rect each frame
//!   and lay over the authored UI `safe_area`, so HUD widgets clear notches
//!   and gesture bars with no per-phone project padding.

use bevy::prelude::*;
use bevy::window::{PrimaryWindow, WindowFocused};
use blockloom_core::pack::GamePack;
use std::path::{Path, PathBuf};

/// This `.so`'s own file name. The installer unpacks it into the app's lib
/// dir, so scripts ride beside it and resolve the same way.
const OWN_LIB: &str = "libblockloom_runtime.so";

/// Keep the player versions readable by the NDK without loading target code.
#[used]
#[unsafe(no_mangle)]
#[unsafe(link_section = ".blockloom.abi")]
pub static BLOCKLOOM_ANDROID_ABI: [u32; 4] = blockloom_core::android::PLAYER_ABI;

/// The exporter checks this capability before shipping a multiplayer game.
#[cfg(feature = "multiplayer")]
#[unsafe(no_mangle)]
pub static BLOCKLOOM_ANDROID_MULTIPLAYER: u32 = blockloom_net::game::SCHEMA;

#[cfg(openxr)]
#[unsafe(no_mangle)]
pub static BLOCKLOOM_ANDROID_OPENXR: u32 = 1;

/// The NativeActivity entry. `bevy_main` sets `ANDROID_APP` and calls this
/// module's `main`, which boots the game; winit picks the app handle up from
/// there. The generated `android_main` is unmangled, which is the symbol the
/// activity loads.
#[cfg(not(feature = "embedder"))]
#[bevy::prelude::bevy_main]
fn main() {
    crate::run_android();
}

pub use bevy_android::android_activity::AndroidApp;

/// The same entry for a project runtime's own `android_main`, which adds its
/// engine plugins first.
pub fn android_entry(app: bevy_android::android_activity::AndroidApp) {
    let _ = bevy_android::ANDROID_APP.set(app);
    crate::run_android();
}

/// Reads one APK asset by its path in the game folder (`game.pack`,
/// `assets/sprites/ball.png`): what `vfs` calls through its hook. Paths are
/// already forward-slash relative, which is what the asset manager takes.
fn read_asset(key: &str) -> Option<Vec<u8>> {
    let app = bevy_android::ANDROID_APP.get()?;
    let name = std::ffi::CString::new(key).ok()?;
    let mut asset = app.asset_manager().open(&name)?;
    asset.buffer().ok().map(|bytes| bytes.to_vec())
}

/// Registers the APK asset reads with `vfs`, then loads the pack. Runs before
/// the Bevy app exists: the asset manager is usable as soon as `ANDROID_APP`
/// is set, which the entry above did.
pub fn load_pack() -> Result<GamePack, String> {
    blockloom_core::vfs::set_asset_reader(read_asset);
    // A shipped plugin's package is read out of the APK like any game file.
    #[cfg(feature = "plugins")]
    blockloom_plugin_host::files::set_reader(blockloom_core::vfs::read);
    let bytes = blockloom_core::vfs::read(Path::new(blockloom_core::pack::PACK_FILE))
        .map_err(|e| format!("couldn't read the game out of the APK: {e}"))?;
    let text =
        String::from_utf8(bytes).map_err(|e| format!("the APK's gamepack isn't text: {e}"))?;
    let pack = GamePack::from_json(&text, blockloom_core::pack::PACK_FILE)?;
    if pack.project.android.keep_screen_on
        && let Some(app) = bevy_android::ANDROID_APP.get()
    {
        use bevy_android::android_activity::WindowManagerFlags as Flags;
        app.set_window_flags(Flags::KEEP_SCREEN_ON, Flags::empty());
    }
    Ok(pack)
}

/// Where saves and caches live: the app's internal data dir, which survives
/// updates and needs no permission. Falls back to the temp dir when the app
/// handle isn't up yet, so path helpers stay total.
fn data_root() -> PathBuf {
    if let Some(app) = bevy_android::ANDROID_APP.get()
        && let Some(dir) = app.internal_data_path()
    {
        return dir.join("blockloom");
    }
    std::env::temp_dir().join("blockloom")
}

fn saves_root(project_id: &str, branch: Option<&str>) -> Result<PathBuf, String> {
    let base = data_root().join("saves");
    match branch
        .map(blockloom_core::save::normalize_branch)
        .transpose()?
        .flatten()
    {
        Some(b) => Ok(base.join("branches").join(project_id).join(b)),
        None => Ok(base),
    }
}

/// This game's save file. Same shape as `save::path`, rooted on device.
#[cfg_attr(not(feature = "plugins"), allow(dead_code))]
pub fn save_path(project_id: &str) -> PathBuf {
    save_slot_path(project_id, blockloom_core::save::DEFAULT_SLOT)
}

/// One named save slot's file in `branch` (`None` = author). Uses a nested
/// branch directory so branch and slot names can never collide.
pub fn save_slot_path_in(
    project_id: &str,
    branch: Option<&str>,
    slot: &str,
) -> Result<PathBuf, String> {
    let dir = saves_root(project_id, branch)?;
    let slot = blockloom_core::save::normalize_slot(slot);
    Ok(if slot == blockloom_core::save::DEFAULT_SLOT {
        dir.join(format!("{project_id}.json"))
    } else {
        dir.join(format!("{project_id}__{slot}.json"))
    })
}

/// Where plugin save blobs live on Android inside `branch`.
#[cfg_attr(not(feature = "plugins"), allow(dead_code))]
pub fn plugin_save_dir_in(project_id: &str, branch: Option<&str>) -> Result<PathBuf, String> {
    Ok(saves_root(project_id, branch)?.join(format!("{project_id}.plugins")))
}

/// One named save slot's file. Same shape as `save::slot_path`, rooted on
/// device; the default slot is the legacy path above.
pub fn save_slot_path(project_id: &str, slot: &str) -> PathBuf {
    save_slot_path_in(project_id, None, slot).expect("author branch is always valid")
}

/// A cache file under the data dir, e.g. `surfaces/<key>.json`.
pub fn data_file(relative: &str) -> PathBuf {
    let mut path = data_root();
    for part in relative.split('/').filter(|part| !part.is_empty()) {
        path.push(part);
    }
    path
}

/// Whether a shipped `.so` is beside this library in the app's lib dir.
/// A VM-only build ships no logic library, and opening a missing file
/// would log a `dlopen` failure on every run for nothing.
pub fn native_lib_found(file_name: &str) -> bool {
    own_lib_dir().is_some_and(|dir| dir.join(file_name).is_file())
        || read_asset(blockloom_core::android::LOGIC_MARKER).is_some()
}

/// Sends Rust panics to logcat with the `blockloom` tag: stderr never
/// reliably arrives there, so a crash without this leaves no log at all.
/// Runs before anything else on boot, std-only through liblog.
pub fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        let message = format!("blockloom: panic: {info}");
        eprintln!("{message}");
        ndk_log(&message);
        let trace = std::backtrace::Backtrace::force_capture();
        for (i, line) in format!("{trace}").lines().take(40).enumerate() {
            let message = format!("blockloom: bt[{i}] {line}");
            eprintln!("{message}");
            ndk_log(&message);
        }
    }));
}

/// One line to logcat through liblog, or nothing when the string won't
/// cross the C boundary. stderr already tried above; this is the copy the
/// device can't swallow.
fn ndk_log(message: &str) {
    use std::ffi::CString;
    use std::os::raw::{c_char, c_int};
    #[link(name = "log")]
    unsafe extern "C" {
        fn __android_log_write(prio: c_int, tag: *const c_char, text: *const c_char) -> c_int;
    }
    let priority: c_int =
        if message.starts_with("blockloom: panic:") || message.starts_with("blockloom: bt[") {
            6
        } else {
            4
        };
    let (Ok(tag), Ok(text)) = (
        CString::new("blockloom"),
        CString::new(message.replace('\0', "")),
    ) else {
        return;
    };
    // SAFETY: liblog is on every device, and both pointers outlive the call.
    unsafe {
        __android_log_write(priority, tag.as_ptr(), text.as_ptr());
    }
}

/// Finds a shipped `.so` by its file name: beside this library in the app's
/// lib dir when `/proc/self/maps` names it, else the bare name, which the
/// linker resolves through the app's own library path.
pub fn native_lib_path(file_name: &str) -> PathBuf {
    if let Some(dir) = own_lib_dir() {
        let candidate = dir.join(file_name);
        if candidate.is_file() {
            return candidate;
        }
    }
    PathBuf::from(file_name)
}

fn own_lib_dir() -> Option<PathBuf> {
    let maps = std::fs::read_to_string("/proc/self/maps").ok()?;
    for line in maps.lines() {
        let path = line.split_whitespace().last()?;
        if path.ends_with(&format!("/{OWN_LIB}")) {
            return Path::new(path).parent().map(Path::to_path_buf);
        }
    }
    None
}

/// Whether the last focus loss paused us. A game the player paused stays
/// paused across a suspend; only our own pause lifts on return.
#[derive(Resource, Default)]
struct AutoPaused(bool);

#[derive(Resource, Default)]
pub(crate) struct Background(pub bool);

/// Two smoke markers per run. Only a debug APK logs actor positions.
#[derive(Resource)]
struct SmokeLog {
    stage: u8,
    at: f64,
}

impl Default for SmokeLog {
    fn default() -> Self {
        Self { stage: 0, at: 0.0 }
    }
}

pub fn register(app: &mut App) {
    app.init_resource::<Background>()
        .add_systems(Last, single_sample_gles)
        .add_systems(PreUpdate, suspend_session);
    app.init_resource::<AutoPaused>()
        .init_resource::<SmokeLog>()
        .add_systems(Startup, crate::touch_controls::no_touch_screen)
        .add_systems(
            Update,
            (
                auto_pause.run_if(not(resource_exists::<crate::xr::Headset>)),
                sync_soft_keyboard,
                sync_device_insets,
                smoke_log,
            ),
        );
    #[cfg(openxr)]
    if app.world().contains_resource::<crate::xr::Headset>() {
        use bevy::render::{Render, RenderApp, RenderSystems};
        use bevy_mod_openxr::poll_events::OxrEventHandlerExt;
        app.sub_app_mut(RenderApp).add_systems(
            Render,
            note_eye_frames
                .after(RenderSystems::Render)
                .before(bevy_mod_xr::session::XrRenderSystems::PostRender),
        );
        app.init_resource::<HeadsetFocus>()
            .add_oxr_event_handler(note_focus)
            .add_systems(Update, pause_unworn);
    }
}

// The Android 10 GLES translator rejects multisample texture storage.
fn single_sample_gles(
    adapter: Res<bevy::render::renderer::RenderAdapterInfo>,
    mut cameras: Query<&mut Msaa, Changed<Msaa>>,
) {
    if adapter.backend == wgpu::Backend::Gl {
        for mut msaa in &mut cameras {
            msaa.set_if_neq(Msaa::Off);
        }
    }
}

// Count completed GPU work only for frames with both eye targets.
#[cfg(openxr)]
fn note_eye_frames(
    queue: Res<bevy::render::renderer::RenderQueue>,
    eyes: Query<&bevy::render::view::ViewTarget, With<bevy_mod_xr::camera::XrCamera>>,
    mut frames: Local<u32>,
) {
    if *frames >= 1200 || eyes.iter().len() != 2 {
        return;
    }
    *frames += 1;
    let frame = *frames;
    if matches!(frame, 1 | 60 | 300 | 600 | 1200) {
        queue.on_submitted_work_done(move || info!("OpenXR: GPU completed stereo frame {frame}"));
    }
}

// OpenXR keeps rendering behind the system menu even after input focus leaves.
#[cfg(openxr)]
#[derive(Resource, Default)]
struct HeadsetFocus(bool);

#[cfg(openxr)]
fn note_focus(event: bevy_mod_openxr::poll_events::OxrEventIn, mut focus: ResMut<HeadsetFocus>) {
    if let openxr::Event::SessionStateChanged(state) = *event {
        info!("OpenXR session {:?}", state.state());
        focus.0 = state.state() == openxr::SessionState::FOCUSED;
    }
}

/// The same for a headset's game, whose window never has the player's focus:
/// it waits while the headset shows something else or is off their head.
#[cfg(openxr)]
fn pause_unworn(
    mut engine: NonSendMut<crate::engine::Engine>,
    time: Res<Time<Fixed>>,
    focus: Res<HeadsetFocus>,
    mut state: ResMut<AutoPaused>,
) {
    let playing = focus.0;
    if !engine.running || playing != state.0 {
        return;
    }
    if playing {
        crate::world::set_paused(&mut engine, false, time.elapsed_secs_f64());
        state.0 = false;
    } else if !engine.paused {
        crate::world::set_paused(&mut engine, true, time.elapsed_secs_f64());
        state.0 = true;
    }
}

/// Refreshes the display cutout insets from the activity's content rect:
/// whatever of the window the rect leaves out is notch, punch hole or
/// gesture bar. Physical pixels over the window's scale factor, so the UI
/// canvas (which works logical) can lay them over the authored `safe_area`.
/// An empty rect - before the first layout - leaves the last reading alone
/// rather than insetting the whole window.
fn sync_device_insets(
    mut insets: ResMut<crate::ui::DeviceInsets>,
    windows: Query<&Window, With<PrimaryWindow>>,
) {
    let Some(app) = bevy_android::ANDROID_APP.get() else {
        return;
    };
    let Ok(window) = windows.single() else {
        return;
    };
    let rect = app.content_rect();
    if rect.right <= rect.left || rect.bottom <= rect.top {
        return;
    }
    let scale = window.scale_factor().max(0.01);
    let next = [
        rect.left.max(0) as f32 / scale,
        rect.top.max(0) as f32 / scale,
        (window.physical_width() as f32 - rect.right as f32).max(0.0) / scale,
        (window.physical_height() as f32 - rect.bottom as f32).max(0.0) / scale,
    ];
    if insets.0 != next {
        insets.0 = next;
    }
}

/// A suspended app cannot maintain a real-time connection or a guest's input.
fn suspend_session(
    mut lifecycle: MessageReader<bevy::window::AppLifecycle>,
    mut background: ResMut<Background>,
    #[cfg(feature = "multiplayer")] mut engine: NonSendMut<crate::engine::Engine>,
    link: Option<Res<crate::server::Following>>,
    mut request: Option<ResMut<crate::server::LinkRequest>>,
) {
    use bevy::window::AppLifecycle;
    for event in lifecycle.read() {
        let suspended = match event {
            AppLifecycle::WillSuspend | AppLifecycle::Suspended => true,
            AppLifecycle::Running => false,
            _ => continue,
        };
        if background.0 == suspended {
            continue;
        }
        background.0 = suspended;
        let active = !suspended;
        #[cfg(feature = "multiplayer")]
        let copied = engine.lan.copied.take();
        #[cfg(not(feature = "multiplayer"))]
        let copied = None;
        if let Some(server) = &link {
            if server.remote() {
                if !active && let Some(request) = request.as_mut() {
                    request.0 = Some(crate::server::LinkChange::Leave);
                }
            } else {
                server.editor(blockloom_protocol::EditorMessage::AndroidForeground {
                    active,
                    copied,
                });
            }
        } else {
            #[cfg(feature = "multiplayer")]
            crate::lan::foreground(&mut engine, active, copied);
        }
    }
}

/// Freezes the world when the activity loses focus (home button, task
/// switcher) and thaws it on return. `set_paused` shifts the clock, so
/// timers resume where they froze instead of jumping.
fn auto_pause(
    mut engine: NonSendMut<crate::engine::Engine>,
    time: Res<Time<Fixed>>,
    mut focus: MessageReader<WindowFocused>,
    link: Option<Res<crate::server::Following>>,
    mut state: ResMut<AutoPaused>,
) {
    let pause_server = |paused| {
        if let Some(server) = &link
            && !server.remote()
        {
            server.editor(blockloom_protocol::EditorMessage::Pause { paused });
        }
    };
    for event in focus.read() {
        if event.focused {
            if state.0 && engine.running {
                crate::world::set_paused(&mut engine, false, time.elapsed_secs_f64());
                pause_server(false);
                state.0 = false;
            }
        } else if engine.running && !engine.paused {
            crate::world::set_paused(&mut engine, true, time.elapsed_secs_f64());
            pause_server(true);
            state.0 = true;
        }
    }
}

/// Raises the soft keyboard while a text input holds it, and lowers it
/// otherwise. Bevy forwards the flag to winit, which shows or hides the
/// input method; commits arrive as IME text (see
/// `world::type_into_focused_input`).
fn sync_soft_keyboard(
    manager: Res<crate::ui::UiManager>,
    mut windows: Query<&mut Window, With<PrimaryWindow>>,
) {
    let typing = manager.focus().is_some();
    for mut window in &mut windows {
        if window.ime_enabled != typing {
            window.ime_enabled = typing;
        }
    }
}

fn smoke_log(
    engine: NonSendMut<crate::engine::Engine>,
    time: Res<Time<Real>>,
    mut state: ResMut<SmokeLog>,
) {
    if state.stage >= 2 || !engine.running {
        return;
    }
    let now = time.elapsed_secs_f64();
    let snapshot = || {
        if read_asset(blockloom_core::android::RELEASE_MARKER).is_some() {
            ndk_log("blockloom: game frame");
        } else {
            ndk_log(&format!("blockloom: actors {}", actor_snapshot()));
        }
    };
    if state.stage == 0 {
        ndk_log("blockloom: run started");
        snapshot();
        state.stage = 1;
        state.at = now + 5.0;
    } else if now >= state.at {
        snapshot();
        state.stage = 2;
    }
}

/// Every actor the blocks last sensed, as `{id: [x, y]}`. Same shape as the
/// web player's `game_actors`, on stderr where logcat keeps it.
fn actor_snapshot() -> String {
    let actors: serde_json::Map<String, serde_json::Value> =
        blockloom_core::sense::read(|sensors| {
            sensors
                .actors
                .iter()
                .map(|(id, actor)| {
                    (
                        id.clone(),
                        serde_json::json!([actor.position[0], actor.position[1]]),
                    )
                })
                .collect()
        });
    serde_json::Value::Object(actors).to_string()
}
