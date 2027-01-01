//! Maps a command name plus its JSON arguments onto the matching function in
//! `commands.rs`. Argument names are camelCase, as in the wire format.

use crate::commands;
use crate::state::{InstrPath, ValueLocation};
use blockloom_core::blocks::{BlockPiece, BlockShape, Instruction};
use blockloom_core::components::ActorComponent;
use blockloom_core::nav::NavSettings;
use blockloom_core::scene::{
    Camera, DisplayOutput, Lighting, Mode, Physics, Placement, PostProcess, Visual,
};
use blockloom_core::sound::SoundMixer;
use blockloom_core::value::Value as BlockValue;
use blockloom_core::wire;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::Backend;

/// A custom block's optional identifier, description and icon.
fn block_details(args: &Value) -> Result<commands::BlockDetails, String> {
    Ok(commands::BlockDetails {
        identifier: arg(args, "identifier")?,
        description: arg(args, "description")?,
        icon: arg(args, "icon")?,
    })
}

fn arg<T: DeserializeOwned>(args: &Value, name: &str) -> Result<T, String> {
    let value = args.get(name).cloned().unwrap_or(Value::Null);
    serde_json::from_value(value).map_err(|e| format!("invalid argument '{name}': {e}"))
}

/// All arguments as one thing.
fn whole<T: DeserializeOwned>(args: &Value) -> Result<T, String> {
    serde_json::from_value(args.clone()).map_err(|e| format!("invalid arguments: {e}"))
}

fn private_code(args: &Value, field: &str) -> Result<String, String> {
    match (
        arg::<Option<String>>(args, "file")?,
        arg::<Option<String>>(args, field)?,
    ) {
        (Some(file), None) => blockloom_core::multiplayer::read_code(std::path::Path::new(&file)),
        (None, Some(code)) => Ok(code.trim().to_owned()),
        _ => Err(format!(
            "Choose a single multiplayer code: supply file or {field}"
        )),
    }
}

/// An instruction comes in flat (`{"id": _, "type": _, ...}`) and has to be
/// folded back into blockstitch's `{id, kind}` shape - see [`wire`].
fn instruction_arg(args: &Value, name: &str) -> Result<Instruction, String> {
    wire_arg(args, name)
}

fn instructions_arg(args: &Value, name: &str) -> Result<Vec<Instruction>, String> {
    wire_arg(args, name)
}

/// Anything holding instructions in the frontend's flat shape.
fn wire_arg<T: DeserializeOwned>(args: &Value, name: &str) -> Result<T, String> {
    let value = args.get(name).cloned().unwrap_or(Value::Null);
    wire::from_wire(value).map_err(|e| format!("invalid argument '{name}': {e}"))
}

/// A tool run's hits: a list as `hits`, else the one `hit`.
fn tool_hits(args: &Value) -> Result<Vec<Value>, String> {
    match args.get("hits").filter(|v| !v.is_null()) {
        Some(_) => arg(args, "hits"),
        None => Ok(vec![arg(args, "hit")?]),
    }
}

fn to_json<T: serde::Serialize>(value: T) -> Result<Value, String> {
    serde_json::to_value(value).map_err(|e| e.to_string())
}

impl Backend {
    /// Runs the command named `cmd` with `args` (a JSON object keyed by
    /// camelCase argument name) and returns its result as JSON.
    pub fn dispatch(&self, cmd: &str, args: Value) -> Result<Value, String> {
        // Job controls must stay responsive while any other command holds state.
        match cmd {
            // A checkout check must not heartbeat, attach, reload or save.
            "validate_project" => {
                return to_json(commands::version_control::validate(
                    &self.state,
                    arg(&args, "path")?,
                )?);
            }
            "creature_kit_status"
            | "creature_kit_preview"
            | "creature_kit_cancel"
            | "creature_kit_apply" => {
                if cmd == "creature_kit_apply"
                    && (self.builds.running()? || self.runtime_builds.running()?)
                {
                    return Err("Build in progress: wait before opening a new family".into());
                }
                return commands::creature_kit::dispatch(&self.state, &self.app, cmd, args);
            }
            "layout_status" => return commands::layout::status(&self.state, args),
            "layout_analyze" => return commands::layout::analyze(&self.state, args),
            "layout_preview" => return commands::layout::preview(&self.state, args),
            "layout_cancel" => return commands::layout::cancel(&self.state, args),
            "layout_apply" => {
                if self.builds.running()? || self.runtime_builds.running()? {
                    return Err("Build in progress: wait before opening a layout copy".into());
                }
                return commands::layout::apply(&self.state, &self.app, args);
            }
            // Check the saved copy the author reviewed before any live reload.
            "enable_checkpoint_scene" => {
                if self.builds.running()? || self.runtime_builds.running()? {
                    return Err("Build in progress: wait before enabling checkpoints".into());
                }
                if args.as_object().is_none_or(|fields| fields.len() != 2) {
                    return Err("Invalid project selection: supply only path and projectId".into());
                }
                return to_json(commands::checkpoint::enable_scene(
                    &self.state,
                    &self.app,
                    arg(&args, "path")?,
                    arg(&args, "projectId")?,
                )?);
            }
            "project_git" => {
                if matches!(args["action"].as_str(), Some("switch" | "merge" | "track"))
                    && (self.builds.running()? || self.runtime_builds.running()?)
                {
                    return Err(
                        "Build in progress: wait for it to finish before changing the checkout"
                            .into(),
                    );
                }
                return commands::version_control::run(&self.state, &self.app, args);
            }
            "init_project_git" => {
                return to_json(commands::version_control::initialize(
                    &self.state,
                    arg(&args, "path")?,
                    arg(&args, "objectFormat")?,
                )?);
            }
            "build_job_status" => return to_json(self.builds.status(arg(&args, "id")?)?),
            "cancel_build_job" => return to_json(self.builds.cancel(arg(&args, "id")?)?),
            "project_runtime_build_status" => {
                return to_json(self.runtime_builds.status(arg(&args, "id")?)?);
            }
            "cancel_build_project_runtime" => {
                return self
                    .runtime_builds
                    .cancel(arg(&args, "id")?)
                    .map(|_| Value::Null);
            }
            _ => {}
        }
        let state = &self.state;
        let app = &self.app;
        // Heartbeat first, then live reload: an idle backend follows the
        // folder's saves before running whatever was actually asked.
        commands::note_activity(state);
        commands::poll_live_reload(self);
        if blockloom_core::branches::targeted(cmd, &args) {
            return commands::reporter_branch_edit(state, app, cmd, &args);
        }
        match cmd {
            "get_state" => to_json(commands::get_state(state)?),
            "refresh_library" => to_json(commands::refresh_library(state, app)?),
            "block_vocabulary" => to_json(commands::block_vocabulary()?),
            "sync_status" => to_json(commands::sync_status(state)?),
            "reload_project" => to_json(commands::reload_project(
                state,
                app,
                arg(&args, "take_theirs").unwrap_or_default(),
            )?),
            "take_over_lock" => to_json(commands::take_over_lock(state, app)?),

            // ── Projects ───────────────────────────────────────────────────
            "open_project" => to_json(commands::open_project(
                state,
                app,
                arg(&args, "path")?,
                arg(&args, "force").unwrap_or_default(),
                arg(&args, "other_editor").unwrap_or_default(),
                arg(&args, "discard").unwrap_or_default(),
                arg(&args, "rebind").unwrap_or_default(),
            )?),
            "create_project" => to_json(commands::create_project(
                state,
                app,
                arg(&args, "name")?,
                arg(&args, "location").ok().flatten(),
                arg(&args, "mode").unwrap_or_default(),
                arg(&args, "sample").ok(),
                arg(&args, "discard").unwrap_or_default(),
            )?),
            "create_checkpoint_project" => to_json(commands::checkpoint::create(
                state,
                app,
                arg(&args, "name")?,
                arg(&args, "location")?,
                commands::checkpoint::spec(&args["spec"])?,
                arg::<Option<bool>>(&args, "discard")?.unwrap_or_default(),
            )?),
            "set_checkpoint_room" => to_json(commands::checkpoint::edit(
                state,
                app,
                arg(&args, "path")?,
                commands::checkpoint::spec(&args["expected"])?,
                commands::checkpoint::spec(&args["spec"])?,
            )?),
            "close_project" => to_json(commands::close_project(
                state,
                app,
                arg(&args, "discard").unwrap_or_default(),
            )?),
            "forget_project" => to_json(commands::forget_project(
                state,
                app,
                arg(&args, "path")?,
                arg(&args, "discard").unwrap_or_default(),
            )?),
            "locate_project" => to_json(commands::locate_project(
                state,
                app,
                arg(&args, "path")?,
                arg(&args, "folder")?,
            )?),
            "delete_project" => to_json(commands::delete_project(
                state,
                app,
                arg(&args, "path")?,
                arg(&args, "permanent").unwrap_or_default(),
            )?),
            "take_focus_request" => to_json(commands::take_focus_request(state)?),
            "hub_poll" => to_json(commands::hub_poll(state)?),
            "hub_reply" => to_json(commands::hub_reply(
                &arg::<String>(&args, "id")?,
                arg(&args, "error").ok().filter(|e: &String| !e.is_empty()),
            )?),
            "set_project_name" => {
                to_json(commands::set_project_name(state, app, arg(&args, "name")?)?)
            }
            "add_guest_player" => to_json(commands::setup_guests(
                state,
                app,
                Some(arg(&args, "player")?),
            )?),
            "add_guest_actions" => to_json(commands::setup_guests(state, app, None)?),
            "set_multiplayer" => to_json(commands::set_multiplayer(
                state,
                app,
                arg(&args, "settings")?,
            )?),
            "set_workbench" => to_json(commands::set_workbench(
                state,
                app,
                arg(&args, "settings")?,
            )?),
            "set_systems" => to_json(commands::set_systems(state, app, arg(&args, "systems")?)?),
            "check_simulation" => {
                commands::check_simulation(state, arg(&args, "simulation")?, arg(&args, "preset")?)
            }
            "set_simulation" => {
                if args.get("simulation").is_none() || args.get("expected").is_none() {
                    return Err("Missing graph edit: provide both simulation and expected".into());
                }
                to_json(commands::set_simulation(
                    state,
                    app,
                    arg(&args, "path")?,
                    arg(&args, "scene")?,
                    arg(&args, "expected")?,
                    arg(&args, "simulation")?,
                )?)
            }
            "set_living_world" => {
                let expected = if args.get("expected").is_some() || args.get("path").is_some() {
                    Some((arg(&args, "path")?, arg(&args, "expected")?))
                } else {
                    None
                };
                to_json(commands::set_living_world(
                    state,
                    app,
                    arg(&args, "world")?,
                    expected,
                )?)
            }
            "watch_living_world" => to_json(commands::watch_living_world(
                state,
                app,
                arg(&args, "on")?,
                arg(&args, "region").unwrap_or_default(),
                arg(&args, "person").unwrap_or_default(),
            )?),
            "restart_living_world" => to_json(commands::restart_living_world(state)?),
            "check_living_world" => to_json(commands::check_living_world(
                state,
                arg(&args, "world").ok().flatten(),
            )?),
            "create_system" => to_json(commands::create_system(
                state,
                app,
                arg(&args, "id").ok().flatten(),
                arg(&args, "scenes").ok().flatten(),
                arg(&args, "language").ok().flatten(),
            )?),
            "set_project_icon" => {
                to_json(commands::set_project_icon(state, app, arg(&args, "path")?)?)
            }
            "save_project" => to_json(commands::save_open_project(state, app)?),
            "export_file_name" => to_json(commands::export_file_name(state)?),
            "export_project" => to_json(commands::export_project(state, arg(&args, "path")?)?),
            "import_project" => to_json(commands::import_project(
                state,
                app,
                arg(&args, "path")?,
                arg(&args, "discard").unwrap_or_default(),
            )?),
            "list_build_targets" => to_json(commands::list_build_targets(state)?),
            "list_export_platforms" => commands::list_export_platforms(),
            "add_export_platform" => commands::add_export_platform(
                arg(&args, "platform")?,
                arg(&args, "engine").unwrap_or_default(),
                arg::<Option<std::path::PathBuf>>(&args, "file")?,
            ),
            "remove_export_platform" => commands::remove_export_platform(arg(&args, "platform")?),
            "start_build_game" => to_json(self.builds.start(
                self,
                serde_json::from_value(args).map_err(|e| e.to_string())?,
            )?),
            "build_game" => {
                let mut params: crate::build_jobs::BuildParams =
                    serde_json::from_value(args).map_err(|e| e.to_string())?;
                params.device = None;
                let job = self.builds.start(self, params)?;
                to_json(self.builds.wait(job.id)?)
            }
            "crash_reports" => to_json(commands::crash_reports()),
            "set_crash_reports" => to_json(commands::set_crash_reports(arg(&args, "send")?)?),
            "send_crash_reports" => to_json(commands::send_crash_reports()?),
            "discard_crash_reports" => to_json(commands::discard_crash_reports()?),
            "android_status" => to_json(commands::android_status()?),
            "android_device_status" => to_json(commands::android_device_status()?),
            "android_install_bundletool" => to_json(blockloom_core::android::play::install()?),
            "android_install_page_image" => to_json(blockloom_core::android::install_page_image()?),
            "android_install_players" => {
                let path: Option<std::path::PathBuf> = arg(&args, "path").ok().flatten();
                to_json(blockloom_core::android::players::install(path.as_deref())?)
            }
            "android_install_sdk" => to_json(commands::android_install_sdk()?),
            "android_accept_licenses" => to_json(commands::android_accept_licenses(
                arg(&args, "accept").unwrap_or_default(),
            )?),
            "android_registration" => {
                let request = serde_json::from_value(args).map_err(
                    |_| "Invalid proof settings: check the android-registration arguments",
                )?;
                to_json(blockloom_core::android::registration::build(request)?)
            }
            "android_symbolize" => to_json(blockloom_core::android::crashes::symbolize(
                &arg::<std::path::PathBuf>(&args, "bundle")?,
                &arg::<std::path::PathBuf>(&args, "log")?,
            )?),
            "android_listing" | "android_capture" => {
                let listing = blockloom_core::android::listing::Listing::for_bundle(&arg::<
                    std::path::PathBuf,
                >(
                    &args, "bundle",
                )?)?;
                if cmd == "android_capture" {
                    to_json(listing.capture(&arg::<String>(&args, "device")?)?)
                } else {
                    to_json(listing.prepare()?)
                }
            }
            "android_check_listing" => to_json(blockloom_core::android::listing::check(&arg::<
                std::path::PathBuf,
            >(
                &args, "folder",
            )?)?),
            "android_smoke" => to_json(blockloom_core::android::smoke(
                &arg::<std::path::PathBuf>(&args, "path")?,
                &arg::<String>(&args, "app")?,
                arg::<Option<String>>(&args, "device")
                    .ok()
                    .flatten()
                    .as_deref(),
            )?),
            "android_test_bundle" => to_json(blockloom_core::android::play::test_on_device(
                &arg::<std::path::PathBuf>(&args, "bundle")?,
                &arg::<String>(&args, "device")?,
            )?),
            "android_install" => to_json(commands::android_install(
                arg(&args, "apk")?,
                arg(&args, "app")?,
                arg(&args, "device").ok().flatten(),
            )?),
            "android_logcat" => to_json(commands::android_logcat(
                arg(&args, "device").ok().flatten(),
            )?),
            "android_logcat_tail" => to_json(commands::android_logcat_tail(
                state,
                app,
                arg(&args, "device").ok().flatten(),
            )?),
            "android_keyring_status" => to_json(commands::android_keyring_status(state)?),
            "android_forget_passwords" => to_json(commands::android_forget_passwords(state)?),
            "android_emulator_status" => to_json(commands::android_emulator_status()?),
            "android_create_avd" => to_json(commands::android_create_avd(
                arg(&args, "name").ok().flatten(),
                arg::<Option<bool>>(&args, "page16k")?.unwrap_or(false),
            )?),
            "android_rename_avd" => to_json(commands::android_rename_avd(
                arg(&args, "name")?,
                arg(&args, "newName")?,
            )?),
            "android_delete_avd" => to_json(commands::android_delete_avd(arg(&args, "name")?)?),
            "android_start_emulator" => to_json(commands::android_start_emulator(
                arg(&args, "avd").ok().flatten(),
                arg(&args, "waitSecs").ok().flatten(),
                arg(&args, "headless").ok().flatten().unwrap_or(false),
            )?),
            "android_stop_emulator" => to_json(commands::android_stop_emulator(
                arg(&args, "serial").ok().flatten(),
            )?),
            "android_mirror_frame" => to_json(commands::android_mirror_frame(
                arg(&args, "device").ok().flatten(),
                arg(&args, "maxWidth").ok().flatten(),
            )?),
            "android_mirror_tap" => to_json(commands::android_mirror_tap(
                arg(&args, "device").ok().flatten(),
                arg(&args, "x").unwrap_or(0.5),
                arg(&args, "y").unwrap_or(0.5),
            )?),
            "android_mirror_swipe" => to_json(commands::android_mirror_swipe(
                arg(&args, "device").ok().flatten(),
                arg(&args, "x1").unwrap_or(0.5),
                arg(&args, "y1").unwrap_or(0.5),
                arg(&args, "x2").unwrap_or(0.5),
                arg(&args, "y2").unwrap_or(0.5),
                arg(&args, "durationMs").ok().flatten(),
            )?),
            "android_mirror_key" => to_json(commands::android_mirror_key(
                arg(&args, "device").ok().flatten(),
                arg(&args, "code").unwrap_or_else(|_| "back".to_string()),
            )?),
            "android_set_sdk_path" => to_json(commands::android_set_sdk_path(
                arg(&args, "path").unwrap_or_default(),
            )?),
            "android_set_ndk_path" => to_json(commands::android_set_ndk_path(
                arg(&args, "path").unwrap_or_default(),
            )?),
            "set_android_settings" => to_json(commands::set_android_settings(
                state,
                app,
                serde_json::from_value(args).map_err(|e| {
                    format!("Invalid Android settings ({e}): check the field names and values")
                })?,
            )?),
            "android_create_keystore" => to_json(commands::android_create_keystore(
                state,
                arg(&args, "path")?,
                arg(&args, "alias")?,
                arg(&args, "storePass").ok().flatten(),
                arg(&args, "keyPass").ok().flatten(),
                arg(&args, "rememberPasswords")
                    .ok()
                    .flatten()
                    .unwrap_or(false),
            )?),
            // ── The world ──────────────────────────────────────────────────
            "set_mode" => {
                let mode: Mode = arg(&args, "mode")?;
                to_json(commands::set_mode(self, state, app, mode)?)
            }
            "add_scene" => to_json(commands::add_scene(
                state,
                app,
                arg(&args, "name").unwrap_or_default(),
                arg(&args, "mode").ok(),
            )?),
            "duplicate_scene" => to_json(commands::duplicate_scene(
                state,
                app,
                arg(&args, "sceneId")?,
            )?),
            "rename_scene" => to_json(commands::rename_scene(
                state,
                app,
                arg(&args, "sceneId")?,
                arg(&args, "name")?,
            )?),
            "remove_scene" => to_json(commands::remove_scene(state, app, arg(&args, "sceneId")?)?),
            "set_active_scene" => to_json(commands::set_active_scene(
                self,
                state,
                app,
                arg(&args, "sceneId")?,
            )?),
            "set_default_scene" => to_json(commands::set_default_scene(
                state,
                app,
                arg(&args, "sceneId")?,
            )?),
            "scene_components" => to_json(commands::scene_components(
                state,
                arg(&args, "sceneId").ok(),
            )?),
            "set_scene_component" => to_json(commands::set_scene_component(
                self,
                state,
                app,
                arg(&args, "sceneId").ok(),
                arg(&args, "component")?,
            )?),
            "set_cutscene" => to_json(commands::cutscenes::set_cutscene(
                state,
                app,
                arg(&args, "name")?,
                arg(&args, "cutscene")?,
            )?),
            "remove_cutscene" => to_json(commands::cutscenes::remove_cutscene(
                state,
                app,
                arg(&args, "name")?,
            )?),
            "show_cutscene" => to_json(commands::cutscenes::show_cutscene(
                state,
                arg(&args, "view")?,
            )?),
            "remove_scene_component" => to_json(commands::remove_scene_component(
                state,
                app,
                arg(&args, "sceneId").ok(),
                arg(&args, "name")?,
            )?),
            "import_scene" => to_json(commands::import_scene(state, app, arg(&args, "path")?)?),
            "set_background" => {
                to_json(commands::set_background(state, app, arg(&args, "color")?)?)
            }
            "set_gravity" => {
                let gravity: [f32; 3] = arg(&args, "gravity")?;
                to_json(commands::set_gravity(state, app, gravity)?)
            }
            "set_fixed_rate" => {
                let fixed_rate: f32 = arg(&args, "fixedRate")?;
                to_json(commands::set_fixed_rate(state, app, fixed_rate)?)
            }
            "set_camera" => {
                let camera: Camera = arg(&args, "camera")?;
                to_json(commands::set_camera(state, app, camera)?)
            }
            "read_lighting_asset" => {
                to_json(commands::read_lighting_asset(state, arg(&args, "path")?)?)
            }
            "write_lighting_asset" => to_json(commands::write_lighting_asset(
                state,
                app,
                arg(&args, "path")?,
                arg(&args, "lighting")?,
            )?),
            "set_scene_lighting_asset" => to_json(commands::set_scene_lighting_asset(
                state,
                app,
                arg(&args, "path")?,
                arg(&args, "sceneId").ok(),
            )?),
            "set_lighting" => {
                let lighting: Lighting = arg(&args, "lighting")?;
                to_json(commands::set_lighting(state, app, lighting)?)
            }
            "save_interface_asset" => {
                to_json(commands::save_interface_asset(state, arg(&args, "name")?)?)
            }
            "load_interface_asset" => to_json(commands::load_interface_asset(
                state,
                app,
                arg(&args, "path")?,
            )?),
            "preview_interface" => to_json(commands::preview_interface(
                self,
                state,
                app,
                arg(&args, "design")?,
            )?),
            "begin_interface_edit" => to_json(commands::begin_interface_edit(
                state,
                arg(&args, "revision")?,
                arg::<Option<String>>(&args, "screen")?,
            )?),
            "screen_document" => to_json(commands::screen_document(state, arg(&args, "path")?)?),
            "update_interface_edit" => to_json(commands::update_interface_edit(
                state,
                arg(&args, "token")?,
                arg(&args, "edit")?,
                arg::<Option<bool>>(&args, "patch")?.unwrap_or(false),
            )?),
            "commit_interface_edit" => to_json(commands::commit_interface_edit(
                state,
                app,
                arg(&args, "token")?,
            )?),
            "cancel_interface_edit" => to_json(commands::cancel_interface_edit(
                state,
                arg(&args, "token")?,
            )?),
            "interface_layout" => to_json(commands::interface_layout(state)?),
            "interface_properties" => to_json(commands::interface_properties()),
            "interface_overrides" => to_json(commands::interface_overrides(
                state,
                arg(&args, "id")?,
                arg::<Option<String>>(&args, "screen")?,
            )?),
            "create_screen" => to_json(commands::screens::create_screen(
                state,
                app,
                arg::<Option<String>>(&args, "path")?,
                arg::<Option<String>>(&args, "name")?,
                arg::<Option<bool>>(&args, "fromInterface")?.unwrap_or(false),
            )?),
            "create_style" => to_json(commands::screens::create_style(
                state,
                arg::<Option<String>>(&args, "path")?,
                arg::<Option<String>>(&args, "name")?,
                arg::<Option<blockloom_core::ui::UiTheme>>(&args, "base")?,
            )?),
            "read_screen" => to_json(commands::screens::read_screen(state, arg(&args, "path")?)?),
            "write_screen" => to_json(commands::screens::write_screen(
                state,
                app,
                arg(&args, "path")?,
                arg(&args, "screen")?,
            )?),
            "add_screen_layer" => to_json(commands::screens::add_screen_layer(
                state,
                app,
                arg(&args, "path")?,
                arg::<Option<String>>(&args, "scope")?,
                arg::<Option<bool>>(&args, "open")?,
                arg(&args, "inputs")?,
                arg(&args, "space")?,
            )?),
            "select_screen" => to_json(commands::screens::select_screen(
                state,
                app,
                arg(&args, "path")?,
            )?),
            "place_screen" => to_json(commands::screens::place_screen(
                state,
                app,
                arg(&args, "path")?,
                arg(&args, "space")?,
            )?),
            "remove_screen_layer" => to_json(commands::screens::remove_screen_layer(
                state,
                app,
                arg(&args, "path")?,
                arg::<Option<String>>(&args, "scope")?,
            )?),
            "set_interface" => to_json(commands::set_interface(
                state,
                app,
                arg(&args, "document")?,
            )?),
            "set_sound_mixer" => {
                let mixer: SoundMixer = arg(&args, "mixer")?;
                to_json(commands::set_sound_mixer(state, app, mixer)?)
            }
            "set_soundscape" => to_json(commands::set_soundscape(
                state,
                app,
                arg(&args, "soundscape")?,
            )?),
            "set_display_output" => {
                let display: DisplayOutput = arg(&args, "display")?;
                to_json(commands::set_display_output(state, app, display)?)
            }
            "set_sky" => {
                let sky: blockloom_core::sky::Sky = arg(&args, "sky")?;
                to_json(commands::set_sky(state, app, sky)?)
            }
            "set_fog" => {
                let fog: blockloom_core::fog::Fog = arg(&args, "fog")?;
                to_json(commands::set_fog(state, app, fog)?)
            }
            "set_clouds" => {
                let clouds: blockloom_core::clouds::Clouds = arg(&args, "clouds")?;
                to_json(commands::set_clouds(state, app, clouds)?)
            }
            "set_lighting_2d" => {
                let lighting: blockloom_core::light2d::Lighting2d = arg(&args, "lighting")?;
                to_json(commands::set_lighting_2d(state, app, lighting)?)
            }
            "set_post_2d" => {
                let post: blockloom_core::post2d::Post2d = arg(&args, "post")?;
                to_json(commands::set_post_2d(state, app, post)?)
            }
            "set_camera_2d" => {
                let camera: blockloom_core::camera2d::Camera2dSettings = arg(&args, "camera")?;
                to_json(commands::set_camera_2d(state, app, camera)?)
            }
            "set_cloud_layers" => {
                let layers: Vec<blockloom_core::cloud_layers::CloudLayer> = arg(&args, "layers")?;
                to_json(commands::set_cloud_layers(state, app, layers)?)
            }
            "paint_cloud_layer" => {
                let layer: usize = arg(&args, "layer")?;
                let brush: blockloom_core::cloud_layers::Brush = arg(&args, "brush")?;
                let points: Vec<[f32; 2]> = arg(&args, "points")?;
                to_json(commands::paint_cloud_layer(
                    state, app, layer, brush, points,
                )?)
            }
            "bake_cloud_noise" => to_json(commands::bake_cloud_noise(state, app)?),
            "set_lightning" => {
                let lightning: blockloom_core::lightning::Lightning = arg(&args, "lightning")?;
                to_json(commands::set_lightning(state, app, lightning)?)
            }
            "set_wind" => {
                let wind: blockloom_core::wind::Wind = arg(&args, "wind")?;
                to_json(commands::set_wind(state, app, wind)?)
            }
            "set_director" => {
                let director: blockloom_core::director::Director = arg(&args, "director")?;
                to_json(commands::set_director(state, app, director)?)
            }
            "apply_director_preset" => to_json(commands::apply_director_preset(
                state,
                app,
                arg(&args, "preset")?,
            )?),
            "save_director_preset" => to_json(commands::save_director_preset(
                state,
                app,
                arg(&args, "name")?,
                arg(&args, "from")?,
            )?),
            "set_locale" => to_json(commands::set_locale(
                state,
                app,
                arg(&args, "key")?,
                arg(&args, "language")?,
                arg(&args, "text")?,
            )?),
            "remove_locale" => to_json(commands::remove_locale(state, app, arg(&args, "key")?)?),
            "remove_language" => to_json(commands::remove_language(
                state,
                app,
                arg(&args, "language")?,
            )?),
            "set_default_language" => to_json(commands::set_default_language(
                state,
                app,
                arg(&args, "language")?,
            )?),
            "list_locales" => to_json(commands::list_locales(state)?),
            "save_slots" => to_json(commands::save_slots(state)?),
            "delete_save_slot" => to_json(commands::delete_save_slot(state, arg(&args, "slot")?)?),
            "set_vfx" => {
                let vfx: blockloom_core::vfx::VfxSettings = arg(&args, "vfx")?;
                to_json(commands::set_vfx(state, app, vfx)?)
            }
            "set_quality" => to_json(commands::set_quality(state, app, arg(&args, "quality")?)?),
            "set_post_process" => {
                let post: PostProcess = arg(&args, "post")?;
                to_json(commands::set_post_process(state, app, post)?)
            }
            "set_navigation" => {
                let navigation: NavSettings = arg(&args, "navigation")?;
                to_json(commands::set_navigation(state, app, navigation)?)
            }

            // ── Actors ─────────────────────────────────────────────────────
            "select_actor" => to_json(commands::select_actor(state, app, arg(&args, "actorId")?)?),
            "add_actor" => to_json(commands::add_actor(
                state,
                app,
                arg(&args, "shape")?,
                arg(&args, "name").ok(),
            )?),
            "create_prefab" => to_json(commands::prefabs::create_prefab(
                state,
                app,
                arg(&args, "actorId")?,
                arg::<Option<String>>(&args, "path")?,
            )?),
            "instantiate_prefab" => to_json(commands::prefabs::instantiate_prefab(
                state,
                app,
                arg(&args, "path")?,
                arg::<Option<[f32; 3]>>(&args, "position")?,
            )?),
            "apply_prefab" => to_json(commands::prefabs::apply_prefab(
                state,
                app,
                arg(&args, "actorId")?,
            )?),
            "revert_prefab" => to_json(commands::prefabs::revert_prefab(
                state,
                app,
                arg(&args, "actorId")?,
                arg::<Option<String>>(&args, "path")?,
            )?),
            "unpack_prefab" => to_json(commands::prefabs::unpack_prefab(
                state,
                app,
                arg(&args, "actorId")?,
            )?),
            "create_environment_asset" => {
                to_json(commands::environments::create_environment_asset(
                    state,
                    app,
                    arg::<Option<String>>(&args, "path")?,
                )?)
            }
            "assign_environment" => to_json(commands::environments::assign_environment(
                state,
                app,
                arg(&args, "path")?,
            )?),
            "apply_environment" => to_json(commands::environments::apply_environment(state, app)?),
            "revert_environment" => to_json(commands::environments::revert_environment(
                state,
                app,
                arg::<Option<String>>(&args, "path")?,
            )?),
            "unlink_environment" => {
                to_json(commands::environments::unlink_environment(state, app)?)
            }
            "create_material_asset" => to_json(commands::materials::create_material_asset(
                state,
                app,
                arg(&args, "actorId")?,
                arg::<Option<String>>(&args, "path")?,
            )?),
            "assign_material" => to_json(commands::materials::assign_material(
                state,
                app,
                arg(&args, "actorId")?,
                arg(&args, "path")?,
            )?),
            "apply_material" => to_json(commands::materials::apply_material(
                state,
                app,
                arg(&args, "actorId")?,
            )?),
            "revert_material" => to_json(commands::materials::revert_material(
                state,
                app,
                arg(&args, "actorId")?,
                arg::<Option<String>>(&args, "path")?,
            )?),
            "unlink_material" => to_json(commands::materials::unlink_material(
                state,
                app,
                arg(&args, "actorId")?,
            )?),
            "create_corridor" => to_json(commands::corridors::create_corridor(
                state,
                app,
                arg(&args, "preset")?,
                arg(&args, "points")?,
                arg::<Option<bool>>(&args, "closed")?.unwrap_or(false),
                arg(&args, "name")?,
            )?),
            "add_knot" => to_json(commands::corridors::add_knot(
                state,
                app,
                arg(&args, "actorId")?,
                arg::<Option<bool>>(&args, "start")?.unwrap_or(false),
                arg::<Option<_>>(&args, "knot")?.unwrap_or_default(),
            )?),
            "insert_knot" => to_json(commands::corridors::insert_knot(
                state,
                app,
                arg(&args, "actorId")?,
                arg(&args, "metres")?,
            )?),
            "set_knot" => to_json(commands::corridors::set_knot(
                state,
                app,
                arg(&args, "actorId")?,
                arg(&args, "knot")?,
                arg(&args, "change")?,
            )?),
            "remove_knot" => to_json(commands::corridors::remove_knot(
                state,
                app,
                arg(&args, "actorId")?,
                arg(&args, "knot")?,
            )?),
            "join_corridor" => to_json(commands::corridors::join_corridor(
                state,
                app,
                arg(&args, "actorId")?,
                arg(&args, "end")?,
                arg::<Option<String>>(&args, "to")?.filter(|to| !to.is_empty()),
                arg(&args, "at")?,
            )?),
            "bake_corridor" => to_json(commands::corridors::bake_corridor(
                state,
                app,
                arg(&args, "actorId")?,
            )?),
            "grow_world" => to_json(commands::worldgen::grow_world(
                state,
                app,
                arg::<Option<String>>(&args, "actorId")?.filter(|id| !id.is_empty()),
                arg(&args, "seed")?,
            )?),
            "add_land" => to_json(commands::worldgen::add_land(
                state,
                app,
                arg(&args, "form")?,
                arg(&args, "name")?,
            )?),
            "use_worldgen_graph" => to_json(commands::worldgen::use_graph(
                state,
                app,
                arg(&args, "actorId")?,
                arg(&args, "path")?,
            )?),
            "discard_corridor_edit" => to_json(commands::corridors::discard_edit(
                state,
                app,
                arg(&args, "actorId")?,
            )?),
            "corridor_report" => to_json(commands::corridors::corridor_report(
                state,
                arg(&args, "actorId")?,
            )?),
            "use_corridor_profile" => to_json(commands::corridors::use_profile(
                state,
                app,
                arg(&args, "actorId")?,
                arg(&args, "profile")?,
            )?),
            "save_corridor_profile" => to_json(commands::corridors::save_profile(
                state,
                app,
                arg(&args, "actorId")?,
                arg(&args, "path")?,
            )?),
            "apply_corridor_profile" => to_json(commands::corridors::apply_profile(
                state,
                app,
                arg(&args, "actorId")?,
            )?),
            "unlink_corridor_profile" => to_json(commands::corridors::unlink_profile(
                state,
                app,
                arg(&args, "actorId")?,
            )?),
            "list_captures" => commands::captures::list(state),
            "create_capture" => {
                commands::captures::create(state, app, &arg::<String>(&args, "name")?)
            }
            "read_capture" => commands::captures::read(state, &arg::<String>(&args, "capture")?),
            "add_capture_files" => commands::captures::add_files(
                state,
                app,
                &arg::<String>(&args, "capture")?,
                arg(&args, "files")?,
                arg(&args, "about")?,
            ),
            "edit_capture" => commands::captures::edit(
                state,
                app,
                &arg::<String>(&args, "capture")?,
                &arg::<Value>(&args, "change")?,
                arg(&args, "revision")?,
            ),
            "undo_capture" => {
                commands::captures::undo(state, app, &arg::<String>(&args, "capture")?)
            }
            "work_out_capture" => {
                commands::captures::work_out(state, app, &arg::<String>(&args, "capture")?)
            }
            "same_capture_piece" => commands::captures::same(
                state,
                app,
                &arg::<String>(&args, "capture")?,
                &arg::<String>(&args, "piece")?,
                arg::<Option<String>>(&args, "was")?.filter(|id| !id.is_empty()),
            ),
            "view_capture" => commands::captures::view(
                state,
                &arg::<String>(&args, "capture")?,
                arg(&args, "look")?,
            ),
            "check_capture" => commands::captures::check_it(
                state,
                &arg::<String>(&args, "capture")?,
                arg(&args, "body")?,
            ),
            "adopt_capture" => commands::captures::adopt(
                state,
                app,
                &arg::<String>(&args, "capture")?,
                arg(&args, "revision")?,
                arg::<Option<Vec<String>>>(&args, "again")?.unwrap_or_default(),
                arg::<Option<bool>>(&args, "plan")?.unwrap_or(false),
            ),
            "try_capture" => commands::captures::try_it(state, &arg::<String>(&args, "capture")?),
            "capture_land_reference" => {
                commands::captures::land_reference(state, &arg::<String>(&args, "capture")?)
            }
            "delete_capture" => to_json(commands::captures::delete(
                state,
                app,
                &arg::<String>(&args, "capture")?,
            )?),
            "create_machine" => to_json(commands::machines::create_machine(
                state,
                app,
                arg(&args, "name")?,
                arg(&args, "at")?,
            )?),
            "add_machine_part" => to_json(commands::machines::add_part(
                state,
                app,
                arg(&args, "actorId")?,
                arg(&args, "kit")?,
                arg(&args, "actor")?,
                arg(&args, "does")?,
                arg(&args, "name")?,
                arg(&args, "at")?,
                arg(&args, "turn")?,
            )?),
            "remove_machine_part" => to_json(commands::machines::remove_part(
                state,
                app,
                arg(&args, "actorId")?,
                arg(&args, "part")?,
                arg::<Option<bool>>(&args, "andActor")?.unwrap_or(false),
            )?),
            "wire_machine" => to_json(commands::machines::wire(
                state,
                app,
                arg(&args, "actorId")?,
                arg(&args, "from")?,
                arg(&args, "to")?,
                arg(&args, "ratio")?,
            )?),
            "unwire_machine" => to_json(commands::machines::unwire(
                state,
                app,
                arg(&args, "actorId")?,
                arg(&args, "wire")?,
            )?),
            "edit_machine" => to_json(commands::machines::edit_machine(
                state,
                app,
                arg(&args, "actorId")?,
                arg(&args, "machine")?,
                arg(&args, "revision")?,
            )?),
            "open_machine" => to_json(commands::machines::open_machine(
                state,
                app,
                arg::<Option<String>>(&args, "actorId")?.filter(|id| !id.is_empty()),
            )?),
            "check_machine" => to_json(commands::machines::check_machine(
                state,
                arg(&args, "actorId")?,
            )?),
            "offer_machines" => {
                to_json(commands::machines::offer(state, app, arg(&args, "brief")?)?)
            }
            "show_machine_offer" => to_json(commands::machines::show_offer(
                state,
                app,
                arg::<Option<String>>(&args, "offer")?.filter(|id| !id.is_empty()),
            )?),
            "take_machine_offer" => to_json(commands::machines::take_offer(
                state,
                app,
                arg(&args, "offer")?,
            )?),
            "repair_machine" => to_json(commands::machines::repair(state, arg(&args, "actorId")?)?),
            "use_machine_repair" => to_json(commands::machines::use_repair(
                state,
                app,
                arg(&args, "actorId")?,
                arg(&args, "repair")?,
            )?),
            "try_machine" => to_json(commands::machines::try_machine(
                state,
                arg(&args, "actorId")?,
            )?),
            "create_planet" => to_json(commands::planets::create(state, app, whole(&args)?)?),
            "copy_planet" => to_json(commands::planets::copy(
                state,
                app,
                &arg::<String>(&args, "body")?,
                &arg::<String>(&args, "name").unwrap_or_default(),
            )?),
            "remove_planet" => to_json(commands::planets::remove(
                state,
                app,
                &arg::<String>(&args, "body")?,
                arg(&args, "force").unwrap_or_default(),
            )?),
            "change_planet" => to_json(commands::planets::alter(
                state,
                app,
                &arg::<String>(&args, "body")?,
                arg(&args, "changes")?,
            )?),
            "add_planet" => to_json(commands::planets::add(
                state,
                app,
                &arg::<String>(&args, "body")?,
                arg(&args, "at").unwrap_or([20.0, 0.0]),
                arg(&args, "stands").unwrap_or_default(),
            )?),
            "check_planet" => to_json(commands::planets::look(
                state,
                &arg::<String>(&args, "body")?,
            )?),
            "watch_planet" => to_json(commands::planets::watch_planet(state, app, whole(&args)?)?),
            "hold_planet_tool" => to_json(commands::planets::hold(state, app, whole(&args)?)?),
            "stroke_planet" => to_json(commands::planets::stroke_at(
                state,
                app,
                &arg::<String>(&args, "body")?,
                &arg::<Vec<[f64; 2]>>(&args, "along")?,
            )?),
            "export_planet" => to_json(commands::planets::export(
                state,
                &arg::<String>(&args, "body")?,
                &arg::<String>(&args, "path")?,
            )?),
            "import_planet" => to_json(commands::planets::import(
                state,
                app,
                &arg::<String>(&args, "path")?,
                arg(&args, "replace").unwrap_or_default(),
            )?),
            "create_star_system" => to_json(commands::systems::create(state, app)?),
            "remove_star_system" => to_json(commands::systems::remove(state, app)?),
            "change_star_system" => to_json(commands::systems::alter(
                state,
                app,
                arg(&args, "changes")?,
                // All digits, so a shell may send it as a number.
                match args.get("digest") {
                    None | Some(serde_json::Value::Null) => None,
                    Some(serde_json::Value::String(of)) => Some(of.clone()),
                    Some(other) => Some(other.to_string()),
                },
            )?),
            "check_star_system" => to_json(commands::systems::look(state)?),
            "preview_star_system" => to_json(commands::systems::preview(state, whole(&args)?)?),
            "watch_star_system" => {
                to_json(commands::systems::watch_system(state, app, whole(&args)?)?)
            }
            "ask_star_system" => to_json(commands::systems::ask(state, arg(&args, "ask")?)?),
            "export_star_system" => to_json(commands::systems::export(
                state,
                &arg::<String>(&args, "path")?,
            )?),
            "import_star_system" => to_json(commands::systems::import(
                state,
                app,
                &arg::<String>(&args, "path")?,
                arg(&args, "replace").unwrap_or_default(),
            )?),
            "create_creature_family" => to_json(commands::creatures::create_family(
                state,
                app,
                arg(&args, "starter")?,
                arg(&args, "name")?,
                arg(&args, "region")?,
                arg(&args, "stuff")?,
            )?),
            "edit_creature_family" => to_json(commands::creatures::edit_family(
                state,
                app,
                arg(&args, "id")?,
                arg(&args, "family")?,
                arg(&args, "was")?,
            )?),
            "remove_creature_family" => to_json(commands::creatures::remove_family(
                state,
                app,
                arg(&args, "id")?,
            )?),
            "check_creature_family" => {
                to_json(commands::creatures::check_family(state, arg(&args, "id")?)?)
            }
            "propose_creatures" => to_json(commands::creatures::propose(
                state,
                arg(&args, "id")?,
                arg::<Option<_>>(&args, "wish")?.unwrap_or_default(),
            )?),
            "edit_creature_variant" => to_json(commands::creatures::edit_offer(
                state,
                arg(&args, "variant")?,
                arg(&args, "genes")?,
            )?),
            "reject_creature_variant" => {
                to_json(commands::creatures::reject(state, arg(&args, "variant")?)?)
            }
            "adopt_creature_variant" => to_json(commands::creatures::adopt(
                state,
                app,
                arg(&args, "variant")?,
                arg(&args, "name")?,
            )?),
            "place_creature" => to_json(commands::creatures::place(
                state,
                app,
                arg(&args, "id")?,
                arg(&args, "variant")?,
                arg(&args, "name")?,
                arg(&args, "at")?,
                arg(&args, "turn")?,
            )?),
            "try_creature" => to_json(commands::creatures::try_creature(
                state,
                arg(&args, "id")?,
                arg(&args, "variant")?,
            )?),
            "duplicate_actor" => to_json(commands::duplicate_actor(
                state,
                app,
                arg(&args, "actorId")?,
            )?),
            "remove_actor" => to_json(commands::remove_actor(state, app, arg(&args, "actorId")?)?),
            "move_actor" => to_json(commands::move_actor(
                state,
                app,
                arg(&args, "actorId")?,
                arg(&args, "parent").unwrap_or_default(),
                arg(&args, "before").unwrap_or_default(),
            )?),
            "rename_actor" => to_json(commands::rename_actor(
                state,
                app,
                arg(&args, "actorId")?,
                arg(&args, "name")?,
            )?),
            "type_registry" => commands::registry::type_registry(state),
            "editor_commands" => Ok(crate::keymap::editor_commands()),
            "set_keybinding" => {
                crate::keymap::set_keybinding(&arg::<String>(&args, "action")?, arg(&args, "keys")?)
            }
            "reset_keymap" => crate::keymap::reset_keymap(),
            "problems" => to_json(commands::problems::problems(state)?),
            "set_property" => to_json(commands::registry::set_property(
                state,
                app,
                arg(&args, "target")?,
                arg(&args, "path")?,
                arg(&args, "value")?,
            )?),
            "add_component" => to_json(commands::registry::add_component(
                state,
                app,
                arg(&args, "actorId")?,
                arg(&args, "type")?,
            )?),
            "add_actor_component" => {
                let component: ActorComponent = arg(&args, "component")?;
                to_json(commands::add_actor_component(
                    state,
                    app,
                    arg(&args, "actorId")?,
                    component,
                )?)
            }
            "animate_from_model" => to_json(commands::animate_from_model(
                state,
                app,
                arg(&args, "actorId")?,
            )?),
            "name_body_parts" => to_json(commands::name_body_parts(
                state,
                app,
                arg(&args, "actorId")?,
            )?),
            "set_actor_component" => {
                let component: ActorComponent = arg(&args, "component")?;
                to_json(commands::set_actor_component(
                    state,
                    app,
                    arg(&args, "actorId")?,
                    arg(&args, "name")?,
                    component,
                    arg::<Option<bool>>(&args, "separateUndo")?.unwrap_or(false),
                    arg(&args, "portalRevision")?,
                )?)
            }
            "remove_actor_component" => to_json(commands::remove_actor_component(
                state,
                app,
                arg(&args, "actorId")?,
                arg(&args, "name")?,
                arg(&args, "portalRevision")?,
            )?),
            // ── Physics ────────────────────────────────────────────────────
            "add_collider" => to_json(commands::physics::add_collider(
                state,
                app,
                arg(&args, "actorId")?,
                arg(&args, "collider")?,
            )?),
            "set_collider" => to_json(commands::physics::set_collider(
                state,
                app,
                arg(&args, "collider")?,
            )?),
            "remove_collider" => to_json(commands::physics::remove_collider(
                state,
                app,
                arg(&args, "colliderId")?,
            )?),
            "add_constraint" => to_json(commands::physics::add_constraint(
                state,
                app,
                arg(&args, "actorId")?,
                arg(&args, "constraint")?,
            )?),
            "set_constraint" => to_json(commands::physics::set_constraint(
                state,
                app,
                arg(&args, "constraint")?,
            )?),
            "remove_constraint" => to_json(commands::physics::remove_constraint(
                state,
                app,
                arg(&args, "constraintId")?,
            )?),
            "list_constraints" => to_json(commands::physics::list_constraints(
                state,
                arg(&args, "actorId").ok(),
            )?),
            "fit_collider_to_look" => to_json(commands::physics::fit_collider_to_look(
                state,
                app,
                arg(&args, "colliderId")?,
            )?),
            "set_rigidbody" => to_json(commands::physics::set_rigidbody(
                state,
                app,
                arg(&args, "actorId")?,
                arg(&args, "rigidbody")?,
            )?),
            "remove_rigidbody" => to_json(commands::physics::remove_rigidbody(
                state,
                app,
                arg(&args, "actorId")?,
            )?),
            "set_character_controller" => to_json(commands::physics::set_character_controller(
                state,
                app,
                arg(&args, "actorId")?,
                arg(&args, "controller")?,
            )?),
            "remove_character_controller" => to_json(
                commands::physics::remove_character_controller(state, app, arg(&args, "actorId")?)?,
            ),
            "set_character_motor" => to_json(commands::physics::set_character_motor(
                state,
                app,
                arg(&args, "actorId")?,
                arg(&args, "motor")?,
            )?),
            "remove_character_motor" => to_json(commands::physics::remove_character_motor(
                state,
                app,
                arg(&args, "actorId")?,
            )?),
            "preview_player_preset" => to_json(commands::physics::preview_player_preset(
                state,
                arg(&args, "actorId")?,
                arg(&args, "preset")?,
            )?),
            "apply_player_preset" => to_json(commands::physics::apply_player_preset(
                state,
                app,
                arg(&args, "actorId")?,
                arg(&args, "preset")?,
                arg(&args, "convert").unwrap_or_default(),
            )?),
            "save_player_profile" => to_json(commands::physics::save_player_profile(
                state,
                arg(&args, "actorId")?,
                arg(&args, "name")?,
            )?),
            "list_player_profiles" => to_json(commands::physics::list_player_profiles(state)?),
            "apply_player_profile" => to_json(commands::physics::apply_player_profile(
                state,
                app,
                arg(&args, "actorId")?,
                arg(&args, "name")?,
                arg(&args, "convert").unwrap_or_default(),
            )?),
            "import_player_profile" => to_json(commands::physics::import_player_profile(
                state,
                arg(&args, "path")?,
            )?),
            "set_physics_profile" => to_json(commands::physics::set_physics_profile(
                state,
                app,
                arg(&args, "profile")?,
            )?),
            "set_physics_layer_name" => to_json(commands::physics::set_physics_layer_name(
                state,
                app,
                arg(&args, "layer")?,
                arg(&args, "name")?,
            )?),
            "set_layer_collision" => to_json(commands::physics::set_layer_collision(
                state,
                app,
                arg(&args, "mode")?,
                arg(&args, "a")?,
                arg(&args, "b")?,
                arg(&args, "collides")?,
            )?),
            "physics_plan" => to_json(commands::physics::physics_plan(state)?),
            "add_physics_material" => to_json(commands::physics::add_physics_material(
                state,
                app,
                arg(&args, "name")?,
                arg(&args, "material")?,
            )?),
            "set_physics_material" => to_json(commands::physics::set_physics_material(
                state,
                app,
                arg(&args, "id")?,
                arg(&args, "name").ok(),
                arg(&args, "material")?,
            )?),
            "remove_physics_material" => to_json(commands::physics::remove_physics_material(
                state,
                app,
                arg(&args, "id")?,
            )?),
            "physics_check" => to_json(commands::physics::physics_check(state)?),
            "physics_cook" => to_json(commands::physics::physics_cook(state)?),
            "set_physics_cooking" => to_json(commands::physics::set_physics_cooking(
                state,
                app,
                arg(&args, "weld").ok(),
                arg(&args, "maxHullVertices").ok(),
                arg(&args, "mesh").ok(),
                args.get("decompose").cloned(),
            )?),
            "physics_ownership" => to_json(commands::physics::physics_ownership(state)?),
            "physics_properties" => to_json(commands::physics::physics_properties()),
            "physics_migration_preview" => to_json(commands::physics::physics_migration_preview(
                state,
                arg(&args, "actorId").ok(),
            )?),
            "migrate_physics" => to_json(commands::physics::migrate_physics(
                state,
                app,
                arg(&args, "actorId").ok(),
            )?),
            // ── Plugins ────────────────────────────────────────────────────
            "plugin_list" => to_json(commands::plugins::plugin_list(state)?),
            "plugin_catalog" => to_json(commands::plugins::plugin_catalog(
                state,
                arg(&args, "q")?,
                arg(&args, "offline").unwrap_or_default(),
            )?),
            "plugin_check" => to_json(commands::plugins::plugin_check(state)?),
            "plugin_diagnostics" => to_json(commands::plugins::plugin_diagnostics(state)?),
            "plugin_commands" => to_json(commands::plugins::plugin_commands(state)?),
            "plugin_install" => to_json(commands::plugins::plugin_install(
                state,
                app,
                commands::plugins::InstallRequest {
                    id: arg(&args, "id")?,
                    version: arg(&args, "version")?,
                    source: arg(&args, "source")?,
                    features: arg(&args, "features").unwrap_or_default(),
                    dry_run: arg(&args, "dryRun").unwrap_or_default(),
                    offline: arg(&args, "offline").unwrap_or_default(),
                },
            )?),
            "plugin_remove" => to_json(commands::plugins::plugin_remove(
                state,
                app,
                arg(&args, "id")?,
                arg(&args, "dryRun").unwrap_or_default(),
            )?),
            "plugin_update" => to_json(commands::plugins::plugin_update(
                state,
                app,
                arg(&args, "ids").unwrap_or_default(),
                arg(&args, "dryRun").unwrap_or_default(),
                arg(&args, "offline").unwrap_or_default(),
            )?),
            "plugin_pin" => to_json(commands::plugins::plugin_pin(
                state,
                app,
                arg(&args, "id")?,
                arg(&args, "version")?,
                arg(&args, "offline").unwrap_or_default(),
            )?),
            "plugin_sync" => to_json(commands::plugins::plugin_sync(
                state,
                app,
                arg(&args, "dryRun").unwrap_or_default(),
                arg(&args, "offline").unwrap_or_default(),
            )?),
            "plugin_rollback" => to_json(commands::plugins::plugin_rollback(state, app)?),
            "plugin_registry" => to_json(commands::plugins::plugin_registry(
                state,
                app,
                arg(&args, "name")?,
                arg(&args, "path")?,
            )?),
            "plugin_data_gc" => to_json(commands::plugins::plugin_data_gc(
                state,
                arg(&args, "dryRun").unwrap_or_default(),
            )?),
            "plugin_gc" => to_json(commands::plugins::plugin_gc(state)?),
            "build_project_runtime" => {
                commands::build_project_runtime(state, app, &self.runtime_builds)
            }
            "start_build_project_runtime" => to_json(commands::start_project_runtime_build(
                state,
                app,
                &self.runtime_builds,
            )?),
            "export_manifest" => commands::export_manifest(
                &arg::<std::path::PathBuf>(&args, "out")?,
                arg(&args, "target")?,
            ),
            "engine_kit" => {
                let source = match arg::<Option<String>>(&args, "source")? {
                    Some(source) => std::path::PathBuf::from(source),
                    None => crate::project_runtime::engine_source()
                        .ok_or("No engine source tree: pass source=<checkout>")?,
                };
                // An export platform's folder: the engine for that desktop.
                let platform = match arg::<Option<String>>(&args, "platform")? {
                    Some(folder) => Some(blockloom_core::export::open(folder.as_ref())?),
                    None => None,
                };
                crate::project_runtime::make_kit(
                    &source,
                    std::path::Path::new(&arg::<String>(&args, "out")?),
                    platform.as_ref(),
                )
            }
            "plugin_inspect" => to_json(commands::plugins::plugin_inspect(arg(&args, "path")?)?),
            "plugin_new" => to_json(commands::plugins::plugin_new(
                arg(&args, "path")?,
                arg(&args, "id")?,
                arg(&args, "name")?,
                arg(&args, "template")?,
                arg(&args, "sdk")?,
            )?),
            "plugin_add_native" => to_json(commands::plugins::plugin_add_native(
                arg(&args, "path")?,
                arg(&args, "target")?,
                arg(&args, "library")?,
            )?),
            "plugin_seal" => to_json(commands::plugins::plugin_seal(arg(&args, "path")?)?),
            "plugin_publish" => to_json(commands::plugins::plugin_publish(
                arg(&args, "path")?,
                arg(&args, "registry")?,
            )?),
            "plugin_migrate" => to_json(commands::plugins::plugin_migrate(
                state,
                app,
                arg(&args, "id")?,
                arg(&args, "dryRun").unwrap_or_default(),
            )?),
            "plugin_importers" => to_json(commands::plugins::plugin_importers(state)?),
            "plugin_imports" => to_json(commands::plugins::plugin_imports(state)?),
            "plugin_import" => to_json(commands::plugins::plugin_import(
                state,
                app,
                arg(&args, "path")?,
                arg(&args, "importer").ok(),
            )?),
            "plugin_reimport" => to_json(commands::plugins::plugin_reimport(
                state,
                app,
                arg(&args, "path").ok(),
            )?),
            "plugin_apply_output" => to_json(commands::plugins::output::apply(
                state,
                app,
                arg(&args, "command")?,
                arg(&args, "args")?,
                arg(&args, "expected")?,
            )?),
            "plugin_call" => to_json(commands::plugins::plugin_call(
                state,
                app,
                arg(&args, "command")?,
                arg(&args, "args").unwrap_or(Value::Null),
                args["_scene_drag"].as_u64(),
            )?),
            "plugin_run_block" => to_json(commands::plugins::run_block(
                state,
                app,
                &arg::<String>(&args, "actor").unwrap_or_default(),
                &arg::<String>(&args, "plugin")?,
                &arg::<String>(&args, "block")?,
                arg(&args, "args").unwrap_or_default(),
            )?),
            "plugin_trust" => to_json(commands::plugins::plugin_trust(
                state,
                app,
                &arg::<String>(&args, "id")?,
            )?),
            "plugin_untrust" => to_json(commands::plugins::plugin_untrust(
                state,
                app,
                &arg::<String>(&args, "id")?,
            )?),
            "plugin_run_tool" => to_json(commands::plugins::run_tool(
                state,
                app,
                &arg::<String>(&args, "plugin")?,
                &arg::<String>(&args, "tool")?,
                &tool_hits(&args)?,
                &arg(&args, "options").unwrap_or(Value::Null),
            )?),
            "add_plugin_component" => to_json(commands::plugins::add_plugin_component(
                state,
                app,
                arg(&args, "actorId")?,
                arg(&args, "component")?,
                arg(&args, "payload")?,
            )?),
            "set_plugin_component" => to_json(commands::plugins::set_plugin_component(
                state,
                app,
                arg(&args, "actorId")?,
                arg(&args, "component")?,
                arg(&args, "payload")?,
            )?),
            "set_plugin_resource" => to_json(commands::plugins::set_plugin_resource(
                state,
                app,
                arg(&args, "resource")?,
                arg(&args, "payload")?,
            )?),
            "remove_plugin_resource" => to_json(commands::plugins::remove_plugin_resource(
                state,
                app,
                arg(&args, "resource")?,
            )?),
            // ── Assets ─────────────────────────────────────────────────────
            "find_assets" => to_json(commands::find_assets(state, arg(&args, "query")?)?),
            "list_assets" => to_json(commands::list_assets(
                state,
                arg(&args, "path").unwrap_or_default(),
            )?),
            "create_asset_folder" => to_json(commands::create_asset_folder(
                state,
                arg(&args, "parent").unwrap_or_default(),
                arg(&args, "name")?,
            )?),
            "create_asset" => to_json(commands::create_asset(
                state,
                app,
                arg(&args, "parent").unwrap_or_default(),
                arg(&args, "name")?,
            )?),
            "import_assets" => to_json(commands::import_assets(
                state,
                app,
                arg(&args, "parent").unwrap_or_default(),
                arg(&args, "paths")?,
            )?),
            "rename_asset" => to_json(commands::rename_asset(
                state,
                app,
                arg(&args, "path")?,
                arg(&args, "name")?,
            )?),
            "move_asset" => to_json(commands::move_asset(
                state,
                app,
                arg(&args, "path")?,
                arg(&args, "parent").unwrap_or_default(),
            )?),
            "delete_asset" => to_json(commands::delete_asset(state, app, arg(&args, "path")?)?),
            "asset_used_by" => to_json(commands::asset_used_by(state, arg(&args, "path")?)?),
            "resource_index" => to_json(commands::resource_index(state)?),
            "read_asset" => to_json(commands::read_asset(state, arg(&args, "path")?)?),
            "read_text_asset" => to_json(commands::read_text_asset(state, arg(&args, "path")?)?),
            "write_text_asset" => to_json(commands::write_text_asset(
                state,
                arg(&args, "path")?,
                arg(&args, "text")?,
                arg(&args, "expected")?,
            )?),
            "open_asset_location" => {
                to_json(commands::open_asset_location(state, arg(&args, "path")?)?)
            }
            "inspect_asset" => to_json(commands::inspect_asset(state, arg(&args, "path")?)?),
            "pipeline_status" => to_json(commands::pipeline_status(state)?),
            "set_import_role" => to_json(commands::set_import_role(
                state,
                arg(&args, "path")?,
                arg(&args, "role")?,
            )?),
            "bake_sound_effects" => {
                let mut recipe = crate::sfx::Recipe::new(arg(&args, "preset")?);
                recipe.seed = arg::<Option<u32>>(&args, "seed")?.unwrap_or(recipe.seed);
                recipe.duration_ms =
                    arg::<Option<u16>>(&args, "durationMs")?.unwrap_or(recipe.duration_ms);
                recipe.pitch = arg::<Option<u16>>(&args, "pitch")?.unwrap_or(recipe.pitch);
                to_json(commands::sfx::bake(
                    state,
                    arg(&args, "name")?,
                    recipe,
                    arg(&args, "project")?,
                )?)
            }
            "check_sound_effects" => to_json(commands::sfx::check(state, arg(&args, "path")?)?),
            "add_sound_block" => to_json(commands::sfx::add_block(
                state,
                app,
                arg(&args, "path")?,
                arg(&args, "actorId")?,
            )?),
            "bake_normal_map" => to_json(commands::bake_normal_map(
                state,
                arg(&args, "path")?,
                arg(&args, "strength")?,
            )?),
            "preview_normal_map" => to_json(commands::preview_normal_map(
                state,
                arg(&args, "path")?,
                arg(&args, "x")?,
                arg(&args, "y")?,
                arg(&args, "height")?,
                arg(&args, "size")?,
            )?),
            "set_exposure_bias" => to_json(commands::set_exposure_bias(
                state,
                arg(&args, "path")?,
                arg(&args, "ev")?,
            )?),
            "reimport_assets" => to_json(commands::reimport_assets(
                state,
                arg(&args, "paths").unwrap_or_default(),
            )?),
            "pack_atlas" => to_json(commands::pack_atlas(
                state,
                arg(&args, "paths")?,
                arg(&args, "maxSize").ok().flatten(),
                arg(&args, "padding").ok().flatten(),
                arg(&args, "output").ok().flatten(),
            )?),
            "export_shader" => to_json(commands::export_shader(
                state,
                app,
                arg(&args, "actorId")?,
                arg(&args, "path").ok().flatten(),
            )?),
            "check_shader" => to_json(commands::check_shader(state, app, arg(&args, "actorId")?)?),

            // ── Scripts ────────────────────────────────────────────────────
            "create_script" => to_json(commands::create_script(
                state,
                app,
                arg(&args, "actorId")?,
                arg(&args, "language").ok().flatten(),
            )?),
            "add_script" => to_json(commands::add_script(
                state,
                app,
                arg(&args, "actorId")?,
                arg::<Option<String>>(&args, "path")?,
                arg(&args, "language").ok().flatten(),
            )?),
            "remove_script" => to_json(commands::remove_script(
                state,
                app,
                arg(&args, "actorId")?,
                arg(&args, "path")?,
            )?),
            "move_script" => to_json(commands::move_script(
                state,
                app,
                arg(&args, "actorId")?,
                arg(&args, "path")?,
                arg(&args, "index")?,
            )?),
            "check_script" => to_json(commands::check_script(
                state,
                app,
                arg(&args, "actorId")?,
                arg::<Option<String>>(&args, "path")?,
            )?),
            "read_script" => to_json(commands::read_script(
                state,
                arg(&args, "actorId")?,
                arg::<Option<String>>(&args, "path")?,
            )?),
            "script_toolchain" => to_json(commands::script_toolchain(state)?),
            "script_diagnostics" => to_json(commands::script_diagnostics(
                state,
                arg(&args, "actorId")?,
                arg::<Option<String>>(&args, "path")?,
            )?),
            "format_script" => to_json(commands::format_script(
                state,
                app,
                arg(&args, "actorId")?,
                arg::<Option<String>>(&args, "path")?,
            )?),
            "clippy_script" => to_json(commands::clippy_script(
                state,
                arg(&args, "actorId")?,
                arg::<Option<String>>(&args, "path")?,
            )?),
            "script_completions" => to_json(commands::script_completions(
                state,
                arg(&args, "prefix").unwrap_or_default(),
            )?),
            "script_hover" => to_json(commands::script_hover(state, arg(&args, "symbol")?)?),
            "sync_script_ide" => to_json(commands::sync_script_ide(state)?),
            "open_script_ide" => to_json(commands::open_script_ide(state)?),
            "write_script" => to_json(commands::write_script(
                state,
                app,
                arg(&args, "actorId")?,
                arg(&args, "source")?,
                arg::<Option<String>>(&args, "path")?,
            )?),

            "set_actor_visual" => {
                let visual: Visual = arg(&args, "visual")?;
                to_json(commands::set_actor_visual(
                    state,
                    app,
                    arg(&args, "actorId")?,
                    visual,
                )?)
            }
            "set_actor_placement" => {
                let placement: Placement = arg(&args, "placement")?;
                to_json(commands::set_actor_placement(
                    state,
                    app,
                    arg(&args, "actorId")?,
                    placement,
                )?)
            }
            "set_actor_physics" => {
                let physics: Physics = arg(&args, "physics")?;
                to_json(commands::set_actor_physics(
                    state,
                    app,
                    arg(&args, "actorId")?,
                    physics,
                )?)
            }
            "set_actor_visible" => to_json(commands::set_actor_visible(
                state,
                app,
                arg(&args, "actorId")?,
                arg(&args, "visible")?,
            )?),

            // ── Running ────────────────────────────────────────────────────
            "run_project" => to_json(commands::run_project(
                self,
                state,
                app,
                arg::<Option<bool>>(&args, "headset")?.unwrap_or(false),
            )?),
            "stop_project" => to_json(commands::stop_project(self, state, app)?),
            "open_lan" => {
                let bind: String = arg(&args, "bind")?;
                let max_guests: usize = arg(&args, "max_guests")?;
                let address: std::net::SocketAddr =
                    bind.parse().map_err(|_| "Use a numeric IP:port")?;
                if address.ip().is_unspecified() || address.ip().is_multicast() {
                    return Err("Select a specific LAN interface".into());
                }
                if !(1..=16).contains(&max_guests) {
                    return Err("Guest limit must be 1 to 16".into());
                }
                to_json(commands::lan_command(
                    state,
                    blockloom_protocol::EditorMessage::OpenLan { bind, max_guests },
                )?)
            }
            "open_relay" => {
                let pass = private_code(&args, "pass")?;
                let max_guests: usize = arg(&args, "max_guests")?;
                if pass.len() > 256 || !pass.starts_with("blockloom-host/1|") {
                    return Err("Invalid host pass: paste a pass from your relay operator".into());
                }
                if !(1..=16).contains(&max_guests) {
                    return Err("Invalid guest limit: choose 1 to 16".into());
                }
                to_json(commands::lan_command(
                    state,
                    blockloom_protocol::EditorMessage::OpenRelay {
                        pass: blockloom_protocol::PrivateCode(pass),
                        max_guests,
                    },
                )?)
            }
            "lock_lan" => to_json(commands::lan_command(
                state,
                blockloom_protocol::EditorMessage::LockLan {
                    locked: arg(&args, "locked")?,
                },
            )?),
            "close_lan" => to_json(commands::lan_command(
                state,
                blockloom_protocol::EditorMessage::CloseLan,
            )?),
            "session_status" => to_json(commands::session_status(state)?),
            "join_lan" => {
                let invite = private_code(&args, "invite")?;
                if invite.len() > 512
                    || !(invite.starts_with("blockloom-lan/1|")
                        || invite.starts_with("blockloom-relay/1|"))
                {
                    return Err(
                        "Invalid game invite: copy the current private invite from the host".into(),
                    );
                }
                let status = commands::session_status(state)?;
                if status.open || status.guest_player.is_some() {
                    return Err(
                        "Already in a multiplayer game: stop hosting or leave the game first"
                            .into(),
                    );
                }
                to_json(commands::lan_command(
                    state,
                    blockloom_protocol::EditorMessage::JoinLan {
                        invite: blockloom_protocol::PrivateCode(invite),
                    },
                )?)
            }
            "leave_lan" => to_json(commands::lan_command(
                state,
                blockloom_protocol::EditorMessage::LeaveLan,
            )?),
            "share_edit" => to_json(commands::coedit::share_edit(
                state,
                app,
                arg(&args, "bind").unwrap_or_default(),
            )?),
            "join_edit" => to_json(commands::coedit::join_edit(
                state,
                app,
                arg(&args, "invite")?,
            )?),
            "stop_edit" => to_json(commands::coedit::stop_edit(state, app)?),
            "coedit_status" => to_json(commands::coedit::coedit_status(state)?),
            "kick_guest" => to_json(commands::lan_command(
                state,
                blockloom_protocol::EditorMessage::KickGuest {
                    id: arg(&args, "id")?,
                },
            )?),
            "workbench_command" => to_json(commands::workbench_command(
                state,
                arg::<blockloom_protocol::WorkbenchCommand>(&args, "command")?,
            )?),
            "rehearse_encounter" => to_json(commands::workbench_command(
                state,
                blockloom_protocol::WorkbenchCommand::RehearseEncounter {
                    actor: arg(&args, "actorId")?,
                    subject: arg(&args, "subject").unwrap_or_default(),
                    condition_ok: arg(&args, "conditionOk").ok(),
                },
            )?),
            "pause_project" => to_json(commands::pause_project(state, app, arg(&args, "paused")?)?),
            "step_project" => to_json(commands::step_project(state, app)?),
            "run_tests" => {
                commands::run_tests(state, app, arg(&args, "name")?, arg(&args, "ticks")?)
            }
            "close_runtime" => to_json(commands::close_runtime(state, app)?),
            "open_world" => to_json(commands::open_world(self, state, app)?),
            "set_scene_view" => to_json(commands::set_scene_view(
                state,
                arg::<blockloom_protocol::SceneView>(&args, "view")?,
            )?),
            "watch_blocks" => to_json(commands::watch_blocks(state, app, arg(&args, "on")?)?),
            "frame_selected" => to_json(commands::frame_selected(state)?),
            "capture_exr" => to_json(commands::capture_exr(state)?),
            "bake_probes" => to_json(commands::bake_probes(
                state,
                arg(&args, "actors").unwrap_or_default(),
            )?),
            "probe_status" => to_json(commands::probe_status(state)?),
            "paint_tiles" => to_json(commands::paint_tiles(
                state,
                app,
                arg(&args, "actorId")?,
                arg(&args, "brush")?,
                arg(&args, "segments")?,
            )?),
            "import_tileset" => to_json(commands::import_tileset(
                state,
                app,
                arg(&args, "actorId")?,
                arg(&args, "path")?,
            )?),
            "tilemap_stats" => to_json(commands::tilemap_stats(state, arg(&args, "actorId")?)?),
            "add_autotile" => to_json(commands::add_autotile(
                state,
                app,
                arg(&args, "actorId")?,
                arg(&args, "name")?,
                arg(&args, "mode")?,
                arg(&args, "first")?,
            )?),
            "paint_terrain" => to_json(commands::paint_terrain(
                state,
                app,
                arg(&args, "actorId")?,
                arg(&args, "stroke")?,
            )?),
            "import_terrain_heightmap" => to_json(commands::import_terrain_heightmap(
                state,
                app,
                arg(&args, "actorId")?,
                arg(&args, "path")?,
            )?),
            "erode_terrain" => to_json(commands::erode_terrain(
                state,
                app,
                arg(&args, "actorId")?,
                arg(&args, "erosion")?,
            )?),
            "preview_terrain_erosion" => to_json(commands::preview_terrain_erosion(
                state,
                arg(&args, "actorId")?,
                arg(&args, "erosion").unwrap_or_default(),
            )?),
            "set_preview_enabled" => to_json(commands::set_preview_enabled(
                state,
                app,
                arg(&args, "enabled")?,
            )?),
            "set_preview_headless" => to_json(commands::set_preview_headless(
                state,
                app,
                arg(&args, "headless")?,
            )?),
            "preview_input" => to_json(commands::preview_input(
                state,
                arg::<blockloom_protocol::PreviewInput>(&args, "input")?,
            )?),

            // ── Instructions ───────────────────────────────────────────────
            "add_instruction" => to_json(commands::add_instruction(
                state,
                app,
                arg(&args, "strandId")?,
                arg::<InstrPath>(&args, "path")?,
                instruction_arg(&args, "instruction")?,
                arg(&args, "targetY")?,
            )?),
            "edit_instruction" => to_json(commands::edit_instruction(
                state,
                app,
                arg(&args, "strandId")?,
                arg::<InstrPath>(&args, "path")?,
                instruction_arg(&args, "instruction")?,
            )?),
            "remove_instruction" => to_json(commands::remove_instruction(
                state,
                app,
                arg(&args, "strandId")?,
                arg::<InstrPath>(&args, "path")?,
                arg::<Option<usize>>(&args, "count")?.unwrap_or(1),
            )?),
            "delete_instruction" => to_json(commands::delete_instruction(
                state,
                app,
                arg(&args, "strandId")?,
                arg::<InstrPath>(&args, "path")?,
                arg(&args, "x")?,
                arg(&args, "y")?,
            )?),
            "paste_instructions" => to_json(commands::paste_instructions(
                state,
                app,
                arg(&args, "x")?,
                arg(&args, "y")?,
                instructions_arg(&args, "instructions")?,
            )?),
            "copy_instructions" => wire::to_wire(&commands::copy_instructions(
                state,
                arg(&args, "strandId")?,
                arg::<InstrPath>(&args, "path")?,
                arg(&args, "count")?,
            )?),
            "paste_fragment" => to_json(commands::paste_fragment(
                state,
                app,
                arg(&args, "x")?,
                arg(&args, "y")?,
                wire_arg(&args, "fragment")?,
            )?),
            "duplicate_instruction" => to_json(commands::duplicate_instruction(
                state,
                app,
                arg(&args, "strandId")?,
                arg::<InstrPath>(&args, "path")?,
            )?),

            // ── Strands ────────────────────────────────────────────────────
            "add_strand" => {
                let instruction = match args.get("instruction") {
                    Some(Value::Null) | None => None,
                    Some(_) => Some(instruction_arg(&args, "instruction")?),
                };
                to_json(commands::add_strand(
                    state,
                    app,
                    arg(&args, "x").ok(),
                    arg(&args, "y").ok(),
                    instruction,
                )?)
            }
            "remove_strand" => to_json(commands::remove_strand(
                state,
                app,
                arg(&args, "strandId")?,
            )?),
            "move_strand" => to_json(commands::move_strand(
                state,
                app,
                arg(&args, "strandId")?,
                arg(&args, "x")?,
                arg(&args, "y")?,
            )?),
            "split_strand" => to_json(commands::split_strand(
                state,
                app,
                arg(&args, "strandId")?,
                arg::<InstrPath>(&args, "path")?,
                arg(&args, "x")?,
                arg(&args, "y")?,
            )?),
            "merge_strand" => to_json(commands::merge_strand(
                state,
                app,
                arg(&args, "draggedId")?,
                arg(&args, "targetId")?,
                arg::<InstrPath>(&args, "path")?,
                arg(&args, "targetY")?,
            )?),
            "merge_tail" => to_json(commands::merge_tail(
                state,
                app,
                arg(&args, "strandId")?,
                arg::<InstrPath>(&args, "path")?,
                arg(&args, "targetId")?,
                arg::<InstrPath>(&args, "targetPath")?,
                arg(&args, "targetY")?,
            )?),

            // ── Values ─────────────────────────────────────────────────────
            "edit_value_field" => to_json(commands::edit_value_field(
                state,
                app,
                arg::<ValueLocation>(&args, "location")?,
                arg(&args, "text")?,
            )?),
            "set_value_kind" => to_json(commands::set_value_kind(
                state,
                app,
                arg::<ValueLocation>(&args, "location")?,
                arg(&args, "kind")?,
            )?),
            "take_value" => to_json(commands::take_value(
                state,
                app,
                arg::<ValueLocation>(&args, "location")?,
            )?),
            "put_value" => to_json(commands::put_value(
                state,
                app,
                arg::<ValueLocation>(&args, "location")?,
                arg::<BlockValue>(&args, "value")?,
            )?),
            "move_value" => to_json(commands::move_value(
                state,
                app,
                arg::<ValueLocation>(&args, "from")?,
                arg::<Option<ValueLocation>>(&args, "to")?,
                arg::<Option<i32>>(&args, "x")?.unwrap_or(0),
                arg::<Option<i32>>(&args, "y")?.unwrap_or(0),
                arg(&args, "originBlockId")?,
            )?),
            "preview_value" => to_json(commands::preview_value(
                state,
                arg::<BlockValue>(&args, "value")?,
            )?),
            "create_floating_value" => to_json(commands::create_floating_value(
                state,
                app,
                arg(&args, "x")?,
                arg(&args, "y")?,
                arg::<BlockValue>(&args, "value")?,
                arg(&args, "originBlockId").ok().flatten(),
            )?),
            "move_floating_value" => to_json(commands::move_floating_value(
                state,
                app,
                arg(&args, "floatingId")?,
                arg(&args, "x")?,
                arg(&args, "y")?,
            )?),
            "remove_floating_value" => to_json(commands::remove_floating_value(
                state,
                app,
                arg(&args, "floatingId")?,
            )?),

            // ── Comments ───────────────────────────────────────────────────
            "create_comment" => to_json(commands::create_comment(
                state,
                app,
                arg(&args, "x")?,
                arg(&args, "y")?,
                arg(&args, "text").unwrap_or_default(),
                arg(&args, "attachedTo").ok().flatten(),
            )?),
            "move_comment" => to_json(commands::move_comment(
                state,
                app,
                arg(&args, "commentId")?,
                arg(&args, "x")?,
                arg(&args, "y")?,
            )?),
            "edit_comment_text" => to_json(commands::edit_comment_text(
                state,
                app,
                arg(&args, "commentId")?,
                arg(&args, "text")?,
            )?),
            "set_comment_collapsed" => to_json(commands::set_comment_collapsed(
                state,
                app,
                arg(&args, "commentId")?,
                arg(&args, "collapsed")?,
            )?),
            "remove_comment" => to_json(commands::remove_comment(
                state,
                app,
                arg(&args, "commentId")?,
            )?),

            // ── Variables and custom blocks ────────────────────────────────
            "create_variable" => to_json(commands::create_variable(
                state,
                app,
                arg(&args, "name")?,
                arg(&args, "scope").unwrap_or_else(|_| "actor".to_string()),
            )?),
            "rename_variable" => to_json(commands::rename_variable(
                state,
                app,
                arg(&args, "oldName")?,
                arg(&args, "newName")?,
            )?),
            "delete_variable" => {
                to_json(commands::delete_variable(state, app, arg(&args, "name")?)?)
            }
            "create_input_action" => to_json(commands::create_input_action(
                state,
                app,
                arg(&args, "name")?,
            )?),
            "rename_input_action" => to_json(commands::rename_input_action(
                state,
                app,
                arg(&args, "oldName")?,
                arg(&args, "newName")?,
            )?),
            "delete_input_action" => to_json(commands::delete_input_action(
                state,
                app,
                arg(&args, "name")?,
            )?),
            "add_input_binding" => to_json(commands::add_input_binding(
                state,
                app,
                arg(&args, "name")?,
                arg(&args, "binding")?,
            )?),
            "remove_input_binding" => to_json(commands::remove_input_binding(
                state,
                app,
                arg(&args, "name")?,
                arg(&args, "binding")?,
            )?),
            "clear_input_bindings" => to_json(commands::clear_input_bindings(
                state,
                app,
                arg(&args, "name")?,
            )?),
            "create_list" => to_json(commands::create_list(
                state,
                app,
                arg(&args, "name")?,
                arg(&args, "scope").unwrap_or_else(|_| "actor".to_string()),
            )?),
            "rename_list" => to_json(commands::rename_list(
                state,
                app,
                arg(&args, "oldName")?,
                arg(&args, "newName")?,
            )?),
            "delete_list" => to_json(commands::delete_list(state, app, arg(&args, "name")?)?),
            "set_list_items" => {
                let items: Vec<blockloom_core::blocks::ListItem> = arg(&args, "items")?;
                to_json(commands::set_list_items(
                    state,
                    app,
                    arg(&args, "name")?,
                    items,
                )?)
            }
            "set_list_editor_state" => to_json(commands::set_list_editor_state(
                state,
                app,
                arg(&args, "name")?,
                arg(&args, "visible")?,
                arg(&args, "x")?,
                arg(&args, "y")?,
            )?),
            "create_dict" => to_json(commands::create_dict(
                state,
                app,
                arg(&args, "name")?,
                arg(&args, "scope").unwrap_or_else(|_| "actor".to_string()),
            )?),
            "rename_dict" => to_json(commands::rename_dict(
                state,
                app,
                arg(&args, "oldName")?,
                arg(&args, "newName")?,
            )?),
            "delete_dict" => to_json(commands::delete_dict(state, app, arg(&args, "name")?)?),
            "set_dict_entries" => {
                let entries: Vec<blockloom_core::blocks::DictEntry> = arg(&args, "entries")?;
                to_json(commands::set_dict_entries(
                    state,
                    app,
                    arg(&args, "name")?,
                    entries,
                )?)
            }
            "set_dict_editor_state" => to_json(commands::set_dict_editor_state(
                state,
                app,
                arg(&args, "name")?,
                arg(&args, "visible")?,
                arg(&args, "x")?,
                arg(&args, "y")?,
            )?),
            "create_block" => {
                let pieces: Vec<BlockPiece> = arg(&args, "pieces")?;
                let shape: BlockShape = arg(&args, "shape")?;
                to_json(commands::create_block(
                    state,
                    app,
                    pieces,
                    shape,
                    arg(&args, "color")?,
                    block_details(&args)?,
                )?)
            }
            "edit_block" => {
                let pieces: Vec<BlockPiece> = arg(&args, "pieces")?;
                let shape: BlockShape = arg(&args, "shape")?;
                to_json(commands::edit_block(
                    state,
                    app,
                    arg(&args, "blockId")?,
                    pieces,
                    shape,
                    arg(&args, "color")?,
                    block_details(&args)?,
                )?)
            }
            "delete_block" => to_json(commands::delete_block(state, app, arg(&args, "blockId")?)?),

            // ── Undo, log ──────────────────────────────────────────────────
            "undo" => to_json(commands::undo(state, app)?),
            "redo" => to_json(commands::redo(state, app)?),
            "value_kind_exists" => to_json(commands::value_kind_exists(arg(&args, "kind")?)?),
            "push_log" => to_json(commands::push_log(
                state,
                app,
                arg(&args, "kind")?,
                arg(&args, "text")?,
            )?),
            "clear_log" => to_json(commands::clear_log(state, app)?),

            other => Err(format!(
                "Unknown command: {other} (the shell's `help` lists every command)"
            )),
        }
    }
}
