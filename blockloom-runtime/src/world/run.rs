//! The editor link and a run's life: messages from the editor, Play and Stop, saves, slots and pause.

use super::*;

pub fn pump_editor(
    mut engine: NonSendMut<Engine>,
    mut preview: Option<ResMut<crate::preview::PreviewState>>,
    mut design: Option<ResMut<crate::ui_design::DesignSession>>,
    mut manager: ResMut<crate::ui::UiManager>,
    mut scene: Option<ResMut<crate::edit::SceneEditor>>,
    mut debug: Option<ResMut<crate::hdr::HdrDebug>>,
    mut volume_debug: Option<ResMut<crate::volumes::VolumeDebugView>>,
    mut captures: Option<ResMut<crate::capture::ExrCaptures>>,
    mut bakes: Option<ResMut<crate::light_probes::ProbeBaker>>,
    real: Res<Time<Real>>,
    mut fixed: ResMut<Time<Fixed>>,
    mut exit: MessageWriter<AppExit>,
    following: Option<Res<crate::server::Following>>,
    (mut workbench, mut level, mut encounters, poses, mut link_request, document): (
        Option<ResMut<crate::workbench::WorkbenchHost>>,
        Option<ResMut<crate::tiles::Level>>,
        Option<ResMut<crate::encounters::EncounterRuntime>>,
        Query<(&ActorId, &Transform)>,
        Option<ResMut<crate::server::LinkRequest>>,
        Option<Res<crate::engine::SceneDocument>>,
    ),
) {
    // The project names its own fixed rate. Step-sized here, once a frame, so
    // the next FixedUpdate runs at whatever the loaded project asked for.
    let rate = engine.project.world.fixed_rate;
    if rate.is_finite() {
        fixed.set_timestep_hz(rate.clamp(1.0, 1000.0) as f64);
    }
    // The run clock is the fixed clock, so a `wait` ends on the same tick
    // however the frames that pressed Play happened to fall.
    let now = fixed.elapsed_secs_f64();
    // A patch that can't respawn actors on their own loads the patched copy.
    let mut again: Option<EditorMessage> =
        std::mem::take(&mut engine.restart).then_some(EditorMessage::Start);
    loop {
        let message = match again
            .take()
            .map(Ok)
            .unwrap_or_else(|| engine.incoming.try_recv())
        {
            Ok(message) => message,
            Err(std::sync::mpsc::TryRecvError::Empty) => break,
            // The editor closed the pipe: nothing left to render for.
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                exit.write(AppExit::Success);
                return;
            }
        };
        let checkpoint = match &message {
            EditorMessage::Load { project, .. } => project.checkpoint.is_some(),
            EditorMessage::Patch { change } => change
                .whole
                .iter()
                .chain(&change.header)
                .any(|swap| swap.after.checkpoint.is_some()),
            EditorMessage::Start => engine.project.checkpoint.is_some(),
            _ => false,
        };
        if checkpoint {
            bridge::send(&RuntimeMessage::Error {
                actor: String::new(),
                message: "Unsupported checkpoint host: use offline Play in the project editor"
                    .into(),
            });
            bridge::send(&RuntimeMessage::Stopped);
            exit.write(AppExit::Success);
            return;
        }
        if matches!(message, EditorMessage::Start)
            && let Err(message) = blockloom_core::pack::validate_native_physics_target(
                &engine.project,
                !cfg!(any(target_arch = "wasm32", target_os = "android")) && !crate::xr::asked(),
            )
            .and_then(|_| {
                blockloom_core::terrain::store::check_supports(
                    &engine.project,
                    engine.project_dir.as_deref(),
                )
            })
        {
            bridge::send(&RuntimeMessage::Error {
                actor: String::new(),
                message,
            });
            bridge::send(&RuntimeMessage::Stopped);
            continue;
        }
        // An edit is of the project as it was authored, not of the world this
        // run grew.
        if matches!(message, EditorMessage::Patch { .. } | EditorMessage::Start) {
            crate::worldgen::restore(&mut engine);
        }
        if let Some(following) = &following {
            match &message {
                // The server hosts LAN; this world only draws.
                EditorMessage::OpenLan { .. }
                | EditorMessage::OpenRelay { .. }
                | EditorMessage::LockLan { .. }
                | EditorMessage::CloseLan
                | EditorMessage::LanStatus
                | EditorMessage::KickGuest { .. } => {
                    following.editor(message);
                    continue;
                }
                // A run with world plugins plays here (`server::switch_link`
                // leaves the server first): start it next frame, once it has.
                EditorMessage::Start
                    if crate::plugins::hosts_world(&engine) && !following.remote() =>
                {
                    engine.restart = true;
                    break;
                }
                // Sent when this world's own run begins (`begin_run`).
                EditorMessage::Start => {}
                EditorMessage::Load { .. }
                | EditorMessage::Patch { .. }
                | EditorMessage::Plugins { .. }
                | EditorMessage::Stop
                | EditorMessage::Pause { .. }
                | EditorMessage::Step
                | EditorMessage::WatchBlocks(_)
                | EditorMessage::WatchLiving(_)
                | EditorMessage::WatchMachine(_)
                | EditorMessage::WatchPlanet(_)
                | EditorMessage::WatchSystem(_)
                | EditorMessage::AskSystem(_)
                | EditorMessage::RestartLiving
                | EditorMessage::Shutdown => following.editor(message.clone()),
                EditorMessage::Workbench(cmd) => {
                    following.editor(message.clone());
                    if matches!(
                        cmd,
                        blockloom_protocol::WorkbenchCommand::RehearseEncounter { .. }
                    ) {
                        continue;
                    }
                }
                _ => {}
            }
        }
        match message {
            EditorMessage::JoinLan { invite } => {
                let error = if !engine.running || !engine.project.multiplayer.enabled {
                    Some("Multiplayer is unavailable: enable it in Project settings and press Play")
                } else if following
                    .as_deref()
                    .is_some_and(crate::server::Following::remote)
                {
                    Some("Already in a game: leave it before joining another host")
                } else if let Some(request) = link_request.as_deref_mut() {
                    request.0 = Some(crate::server::LinkChange::Join(invite.0));
                    None
                } else {
                    Some("No game client: join from the player or editor")
                };
                if let Some(error) = error {
                    crate::lan::report(&engine, Some(error.to_string()));
                }
            }
            EditorMessage::LeaveLan => {
                if following
                    .as_deref()
                    .is_some_and(crate::server::Following::remote)
                    && let Some(request) = link_request.as_deref_mut()
                {
                    request.0 = Some(crate::server::LinkChange::Leave);
                }
            }
            EditorMessage::OpenLan { bind, max_guests } => {
                crate::lan::open(&mut engine, &bind, max_guests)
            }
            EditorMessage::OpenRelay { pass, max_guests } => {
                crate::lan::open_relay(&mut engine, &pass.0, max_guests)
            }
            EditorMessage::CloseLan => crate::lan::close(&mut engine),
            EditorMessage::LockLan { locked } => crate::lan::lock(&mut engine, locked),
            #[cfg(all(target_os = "android", feature = "multiplayer"))]
            EditorMessage::AndroidForeground { active, copied } => {
                crate::lan::foreground(&mut engine, active, copied)
            }
            #[cfg(all(target_os = "android", not(feature = "multiplayer")))]
            EditorMessage::AndroidForeground { .. } => {}
            EditorMessage::LanStatus => crate::lan::report(&engine, None),
            EditorMessage::KickGuest { id } => crate::lan::kick(&mut engine, id),
            EditorMessage::Patch { change } => {
                if crate::lan::status(&engine).open {
                    crate::lan::report(
                        &engine,
                        Some("Close LAN before loading edited content into the runtime".into()),
                    );
                    continue;
                }
                change.apply(&mut engine.project, true);
                engine.document = crate::watched::stamp();
                let idle = !engine.running && !engine.starting && !engine.rebuild;
                // A first finish or a new meter reader changes eligibility for the whole scene.
                let standalone = idle
                    && document.as_ref().is_none_or(|d| {
                        d.allow_finishes == crate::finish::enabled(&engine.project)
                    });
                match respawnable(&engine, &change).filter(|_| standalone) {
                    Some(ids) => {
                        for id in ids {
                            if !engine.respawn.contains(&id) {
                                engine.respawn.push(id);
                            }
                        }
                    }
                    None => {
                        let project = Box::new(engine.project.clone());
                        let dir = engine
                            .project_dir
                            .as_ref()
                            .map(|dir| dir.to_string_lossy().into_owned());
                        again = Some(EditorMessage::Load { project, dir });
                    }
                }
                crate::plugins::preview(&mut engine);
                if let Some(wb) = workbench.as_mut() {
                    let epoch = encounters.as_ref().map_or(1, |e| e.epoch.max(1));
                    wb.sync_from_project(&engine.project, epoch);
                }
            }
            EditorMessage::Load { project, dir } => {
                if crate::lan::status(&engine).open {
                    crate::lan::report(
                        &engine,
                        Some("Close LAN before loading edited content into the runtime".into()),
                    );
                    continue;
                }
                crate::lan::close(&mut engine);
                if engine.running {
                    crate::plugins::end(&mut engine);
                    run_script_stops(&mut engine);
                    engine.stop_program();
                }
                // never carry a save branch across different projects or
                // into a project whose Workbench policy does not allow OwnerFork.
                if engine.project.id != project.id
                    || !project.workbench.is_enabled()
                    || project.workbench.policy
                        != blockloom_core::workbench::WorkbenchPolicy::OwnerFork
                {
                    engine.save_branch = None;
                }
                engine.project = *project;
                engine.authored = None;
                engine.play_origin = None;
                engine.survivor_keep.clear();
                engine.crossing = None;
                engine.document = crate::watched::stamp();
                engine.project_dir = dir.map(std::path::PathBuf::from);
                let loaded = engine.project.clone();
                engine.vm.load(&loaded);
                load_saved_data(&mut engine);
                open_logic(&mut engine);
                engine.speech.clear();
                engine.pending_scene = None;
                engine.scene_start_pending = false;
                engine.veil.reset();
                engine.client_scene_switches.clear();
                engine.scene_switch_wait = 0.0;
                engine.scene_switch_warned = false;
                // The interface goes with the world it belonged to. Cleared
                // here rather than in `rebuild_world`, which runs after the
                // fixed step that builds this run's interface.
                manager.clear();
                engine.running = false;
                engine.starting = false;
                engine.paused = false;
                engine.pause_began = None;
                engine.rebuild = true;
                if let Some(scene) = scene.as_mut() {
                    scene.loaded = true;
                }
                // An open design session outlives the reload: the designer keeps waiting on it.
                if let Some(design) = design.as_mut()
                    && let Err(message) = design.reload(&engine, &mut manager)
                {
                    bridge::send(&RuntimeMessage::Error {
                        actor: String::new(),
                        message,
                    });
                }
                crate::plugins::preview(&mut engine);
                if let Some(wb) = workbench.as_mut() {
                    let epoch = encounters.as_ref().map_or(1, |e| e.epoch.max(1));
                    wb.sync_from_project(&engine.project, epoch);
                }
            }
            EditorMessage::Plugins { loadout } => {
                if engine.plugins.loadout.shaders != loadout.shaders {
                    engine.plugins.shaders_serial += 1;
                }
                #[cfg(feature = "plugins")]
                if engine.plugins.loadout.kernels != loadout.kernels {
                    engine.plugins.kernels_serial += 1;
                }
                let old = std::mem::replace(&mut engine.plugins.loadout, loadout);
                crate::plugins::reload(&mut engine, &old);
                crate::plugins::preview(&mut engine);
                if !engine.running
                    && !engine.starting
                    && let Some(wb) = workbench.as_mut()
                {
                    let epoch = encounters.as_ref().map_or(1, |e| e.epoch.max(1));
                    wb.sync_from_project(&engine.project, epoch);
                }
            }
            EditorMessage::InterfaceDesign { design: request } => {
                if let Some(design) = design.as_mut() {
                    if let Err(message) = design.apply(request, &engine, &mut manager) {
                        bridge::send(&RuntimeMessage::Error {
                            actor: String::new(),
                            message,
                        });
                    } else {
                        engine.preview_inputs.clear();
                    }
                }
            }
            EditorMessage::Start => {
                crate::lan::close(&mut engine);
                if let Some(design) = design.as_mut() {
                    design.clear();
                }
                crate::worldgen::begin(&mut engine);
                let project = engine.project.clone();
                engine
                    .play_origin
                    .get_or_insert_with(|| project.active_scene.clone());
                engine.vm.load(&project);
                load_saved_data(&mut engine);
                crate::worldgen::tell_seeds(&engine);
                if let Some(logic) = &mut engine.logic {
                    logic.reset();
                }
                engine.touching.clear();
                engine.contacts.clear();
                engine.contact_ticks = 0;
                blockloom_core::physics::query::reset();
                engine.speech.clear();
                engine.pending_scene = None;
                engine.scene_start_pending = false;
                engine.veil.reset();
                engine.client_scene_switches.clear();
                engine.scene_switch_wait = 0.0;
                engine.scene_switch_warned = false;
                load_interface(&mut engine, &mut manager);
                engine.rebuild = true;
                engine.paused = false;
                engine.pause_began = None;
                if let Some(enc) = encounters.as_mut() {
                    enc.begin_epoch();
                }
                if let Some(wb) = workbench.as_mut() {
                    let epoch = encounters.as_ref().map_or(1, |e| e.epoch.max(1));
                    wb.sync_from_project(&engine.project, epoch);
                }
                // A rendering world holds the green flag until its first
                // frames can draw without compiling or loading anything.
                if engine.prewarm {
                    engine.running = false;
                    engine.starting = true;
                } else {
                    begin_run(&mut engine, now, real.elapsed_secs_f64());
                }
            }
            EditorMessage::Stop => {
                if let Some(request) = link_request.as_deref_mut() {
                    request.0 = following
                        .as_deref()
                        .is_some_and(crate::server::Following::remote)
                        .then_some(crate::server::LinkChange::Leave);
                }
                crate::lan::close(&mut engine);
                if let Some(design) = design.as_mut() {
                    design.clear();
                }
                if let Some(wb) = workbench.as_mut() {
                    wb.reset_on_stop();
                }
                crate::worldgen::restore(&mut engine);
                end_run(&mut engine, &mut manager);
                bridge::send(&RuntimeMessage::Stopped);
            }
            EditorMessage::Worlds { seeds } => engine.world_seeds = seeds,
            EditorMessage::Pause { paused } => set_paused(&mut engine, paused, now),
            EditorMessage::Step => {
                // One fixed tick while paused, then re-pause at the end of
                // the fixed chain (`finish_step`). Ignored unless paused:
                // a running world is already stepping.
                if engine.running && engine.paused && !engine.pause_after_tick {
                    engine.paused = false;
                    engine.pause_began.take();
                    engine.vm.set_paused(false);
                    if let Some(logic) = &mut engine.logic {
                        logic.set_paused(false);
                    }
                    engine.pause_after_tick = true;
                }
            }
            EditorMessage::Preview { enabled, headless } => {
                let Some(preview) = preview.as_mut() else {
                    continue;
                };
                if enabled {
                    // Recorded before serving so a re-sent toggle applies
                    // while the sidecar stays up; visibility follows next
                    // frame in `apply_preview_visibility`.
                    preview.headless = headless;
                    match crate::preview::start_preview(preview) {
                        Some(port) => bridge::send(&RuntimeMessage::PreviewReady { port }),
                        None => bridge::send(&RuntimeMessage::PreviewStopped),
                    }
                } else {
                    crate::preview::stop_preview(preview);
                    bridge::send(&RuntimeMessage::PreviewStopped);
                }
            }
            EditorMessage::PreviewInput {
                input:
                    blockloom_protocol::PreviewInput::Resize {
                        width,
                        height,
                        scale,
                    },
            } => {
                if let Some(preview) = preview.as_mut() {
                    preview.viewport = crate::preview::Viewport::new(width, height, scale);
                }
            }
            EditorMessage::PreviewInput { input } => {
                if design.as_ref().is_none_or(|d| !d.active()) {
                    engine.preview_inputs.push(input);
                }
            }
            EditorMessage::SceneView(view) => {
                if let Some(debug) = debug.as_mut() {
                    debug.set_if_neq(crate::hdr::HdrDebug(view.debug_view));
                }
                if let Some(volumes) = volume_debug.as_mut() {
                    volumes.set_if_neq(crate::volumes::VolumeDebugView(view.volumes));
                }
                let Some(scene) = scene.as_mut() else {
                    continue;
                };
                // Turning the scene view off shows the game's own camera,
                // which only a rebuild puts back where the project says.
                if scene.view.enabled && !view.enabled && !engine.running {
                    engine.rebuild = true;
                }
                scene.view = view;
            }
            EditorMessage::Select { actor } => {
                if let Some(scene) = scene.as_mut() {
                    scene.selected = actor;
                }
            }
            EditorMessage::Cutscene { view } => {
                if let Some(scene) = scene.as_mut() {
                    scene.show_reel(view);
                }
            }
            EditorMessage::WatchLiving(watch) => engine.living_watch = watch,
            EditorMessage::WatchMachine(watch) => engine.machine_watch = watch,
            EditorMessage::WatchPlanet(watch) => engine.planet_watch = watch,
            EditorMessage::WatchSystem(watch) => engine.system_watch = watch,
            EditorMessage::AskSystem(ask) => engine.system_asks.push(ask),
            EditorMessage::RestartLiving => engine.living_restart = true,
            EditorMessage::WatchBlocks(watch) => {
                engine.vm.trace_blocks(watch.on, watch.actor.as_deref());
                engine.block_watch = watch;
            }
            EditorMessage::FrameSelected => {
                if let Some(scene) = scene.as_mut() {
                    scene.frame = true;
                }
            }
            EditorMessage::CaptureExr { path } => match captures.as_mut() {
                Some(captures) => captures.request(path),
                None => bridge::send(&RuntimeMessage::Error {
                    actor: "Blockloom".into(),
                    message: "This world can't capture EXR screenshots".into(),
                }),
            },
            EditorMessage::BakeProbes { actors } => match bakes.as_mut() {
                Some(bakes) => bakes.request(actors, true),
                None => bridge::send(&RuntimeMessage::Error {
                    actor: "Blockloom".into(),
                    message: "Light probes need a 3D world".into(),
                }),
            },
            EditorMessage::PreviewErosion { actor, erosion } => {
                engine.terrain_previews.push((actor, erosion));
            }
            EditorMessage::Workbench(cmd) => {
                if let Some(wb) = workbench.as_mut() {
                    let emit_events = following.is_none();
                    crate::workbench::handle_command(
                        &mut engine,
                        wb,
                        level.as_deref_mut(),
                        encounters.as_deref_mut(),
                        &poses,
                        cmd,
                        emit_events,
                    );
                }
            }
            EditorMessage::Shutdown => {
                crate::lan::close(&mut engine);
                exit.write(AppExit::Success);
                return;
            }
        }
    }
}

/// Gives every script its `stop` call as the run ends, in component order.
/// Movement and world effects are moot - the world is going away - so only
/// speech, errors and saves are honoured: a `stop` that logs or saves still
/// lands, one that moves does not.
pub(crate) fn run_script_stops(engine: &mut Engine) {
    if !engine.running || engine.scripts.is_empty() {
        return;
    }
    let mut actors: Vec<String> = engine.scripts.keys().cloned().collect();
    actors.sort();
    let mut asked = crate::script::Asked::default();
    crate::script::with_script_stores(&engine.variables, &engine.lists, &engine.dicts, || {
        for actor in &actors {
            let Some(scripts) = engine.scripts.get(actor) else {
                continue;
            };
            for entry in scripts {
                entry.script.stop(actor, &mut asked);
            }
        }
    });
    for effect in asked.effects {
        match effect {
            Effect::Say { actor, text } => {
                engine.note_say(&actor, &text);
                bridge::send(&RuntimeMessage::Say { actor, text });
            }
            Effect::Error { actor, message } => {
                bridge::send(&RuntimeMessage::Error { actor, message })
            }
            Effect::SaveVariable { actor, name, clear } => {
                apply_save_variable(engine, &actor, &name, clear);
            }
            _ => {}
        }
    }
}

/// Both fixed steps and script stops use the same slot and write checks.
fn apply_save_variable(engine: &mut Engine, actor: &str, name: &str, clear: bool) {
    let owner = engine.clones.get(actor).map_or(actor, String::as_str);
    let changed = if clear {
        engine.save_data.clear(&engine.project, owner, name)
    } else {
        engine.save_data.capture(
            &engine.project,
            &engine.variables.snapshot(),
            owner,
            actor,
            name,
        )
    };
    if !changed && !clear {
        bridge::send(&RuntimeMessage::Error {
            actor: actor.to_string(),
            message: format!("there's no variable called \"{name}\" to save"),
        });
        return;
    }
    if changed && let Err(message) = persist_save_data(engine) {
        bridge::send(&RuntimeMessage::Error {
            actor: actor.to_string(),
            message: format!("couldn't save variable \"{name}\": {message}"),
        });
    }
}

/// Ends the run and puts the world back as the document authored it, so
/// the editor's Game view never keeps what the run did to it.
pub fn end_run(engine: &mut Engine, manager: &mut crate::ui::UiManager) {
    crate::plugins::end(engine);
    run_script_stops(engine);
    engine.systems.clear();
    engine.system_inbox.clear();
    engine.stop_program();
    if let Some(scene) = engine.play_origin.take()
        && engine.project.scene(&scene).is_some()
    {
        engine.project.active_scene = scene;
    }
    engine.survivor_keep.clear();
    engine.crossing = None;
    engine.speech.clear();
    engine.pending_scene = None;
    engine.scene_start_pending = false;
    engine.veil.reset();
    engine.client_scene_switches.clear();
    engine.scene_switch_wait = 0.0;
    engine.scene_switch_warned = false;
    blockloom_core::sense::set_locale_table(None);
    manager.clear();
    engine.running = false;
    engine.starting = false;
    engine.paused = false;
    engine.pause_began = None;
    engine.rebuild = true;
    crate::plugins::preview(engine);
}

/// Presses the green flag: the run's clock starts now.
pub fn begin_run(engine: &mut Engine, now: f64, real_now: f64) {
    crate::script::clear_script_data();
    engine.starting = false;
    engine.running = true;
    engine.started_at = now;
    engine.wall_started_at = real_now;
    if !engine.authority {
        #[cfg(all(feature = "multiplayer", not(target_arch = "wasm32")))]
        crate::lan::prepare(engine);
        // The server runs the game; this world's green flag is its cue.
        engine.start_server = true;
        return;
    }
    crate::lan::begin(engine);
    crate::plugins::begin(engine);
    engine.fire(Event::Started);
    engine.fire(Event::SceneStarted);
}

/// Where this run's saves live. Desktop uses the data dir; an APK's assets
/// are read-only, so Android uses the app's internal data dir instead.
#[cfg(target_os = "android")]
pub(crate) fn save_path_for(
    project_id: &str,
    slot: &str,
    branch: Option<&str>,
) -> Result<std::path::PathBuf, String> {
    crate::android::save_slot_path_in(project_id, branch, slot)
}

#[cfg(all(not(target_arch = "wasm32"), not(target_os = "android")))]
pub(crate) fn save_path_for(
    project_id: &str,
    slot: &str,
    branch: Option<&str>,
) -> Result<std::path::PathBuf, String> {
    blockloom_core::save::slot_path_in(project_id, branch, slot)
}

/// Persists `engine.save_data` atomically to the active project, branch and slot.
pub(crate) fn persist_save_data(engine: &Engine) -> Result<(), String> {
    if engine.save_read_failed {
        return Err(format!(
            "Save slot \"{}\" could not be read: restore and reload it or switch slots",
            engine.save_slot
        ));
    }
    #[cfg(target_arch = "wasm32")]
    {
        crate::web::store_save_slot_in(
            &engine.project.id,
            engine.save_branch.as_deref(),
            &engine.save_slot,
            &engine.save_data,
        )
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        if engine.save_path.as_os_str().is_empty() {
            let path = save_path_for(
                &engine.project.id,
                &engine.save_slot,
                engine.save_branch.as_deref(),
            )?;
            blockloom_core::save::write(&path, &engine.save_data)
        } else {
            blockloom_core::save::write(&engine.save_path, &engine.save_data)
        }
    }
}

fn read_save_slot(engine: &mut Engine) -> Result<blockloom_core::save::SaveData, String> {
    engine.save_path.clear();
    let project = &engine.project.id;
    let branch = engine.save_branch.as_deref();
    #[cfg(target_arch = "wasm32")]
    {
        crate::web::load_save_slot_in(project, branch, &engine.save_slot)
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        engine.save_path = save_path_for(project, &engine.save_slot, branch)?;
        blockloom_core::save::read(&engine.save_path)
    }
}

fn load_save_slot(engine: &mut Engine, actor: &str) {
    engine.save_serial = engine.save_serial.wrapping_add(1);
    match read_save_slot(engine) {
        Ok(data) => {
            data.apply(&engine.project, &engine.variables);
            engine.save_data = data;
            engine.save_read_failed = false;
        }
        Err(message) => {
            // Keep the requested slot selected so queued writes cannot hit the old one.
            engine.save_read_failed = true;
            engine.save_data = Default::default();
            bridge::send(&RuntimeMessage::Error {
                actor: actor.to_string(),
                message: format!(
                    "Couldn't read slot \"{}\" ({message}): restore it and reload or switch slots",
                    engine.save_slot
                ),
            });
        }
    }
    #[cfg(target_arch = "wasm32")]
    use crate::web::list_save_slots_in as list;
    #[cfg(not(target_arch = "wasm32"))]
    use blockloom_core::save::list_slots_in as list;
    engine.save_slots = list(&engine.project.id, engine.save_branch.as_deref()).unwrap_or_default();
}

/// Switches which save slot this run writes to and loads that slot's saved
/// variables into the run. A name with no file yet starts fresh; future
/// `save variable` blocks write to the new file.
pub(crate) fn apply_save_slot_switch(engine: &mut Engine, actor: &str, slot: &str) {
    use blockloom_core::save;
    let slot = save::normalize_slot(slot);
    if slot == engine.save_slot && !engine.save_read_failed {
        return;
    }
    engine.save_slot = slot.clone();
    load_save_slot(engine, actor);
    // The file may be new: make sure the slot lists even before anything
    // in it is saved.
    if !engine.save_slots.contains(&slot) {
        engine.save_slots.push(slot.clone());
        engine.save_slots.sort();
    }
    blockloom_core::sense::publish_saves(&engine.save_slot, &engine.save_slots);
}

/// Deletes one save slot's file without touching the live run. Quiet when
/// nothing by that name was saved.
pub(crate) fn apply_save_slot_delete(engine: &mut Engine, actor: &str, slot: &str) {
    use blockloom_core::save;
    let slot = save::normalize_slot(slot);
    if slot == engine.save_slot
        && engine.project.living.enabled
        && engine
            .project
            .living
            .materials
            .as_ref()
            .is_some_and(|m| !m.checkpoint_plugin.is_empty())
    {
        bridge::send(&RuntimeMessage::Error {
            actor: actor.to_string(),
            message: "This slot holds the active shared save: start Play in another slot before deleting it".into(),
        });
        return;
    }
    #[cfg(target_arch = "wasm32")]
    {
        if let Err(message) = crate::web::delete_save_slot_in(
            &engine.project.id,
            engine.save_branch.as_deref(),
            &slot,
        ) {
            bridge::send(&RuntimeMessage::Error {
                actor: actor.to_string(),
                message: format!("couldn't delete save slot \"{slot}\": {message}"),
            });
        }
        engine.save_slots =
            crate::web::list_save_slots_in(&engine.project.id, engine.save_branch.as_deref())
                .unwrap_or_default();
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        match save::delete_slot_in(&engine.project.id, engine.save_branch.as_deref(), &slot) {
            Ok(_) => {}
            Err(message) => {
                bridge::send(&RuntimeMessage::Error {
                    actor: actor.to_string(),
                    message: format!("couldn't delete save slot \"{slot}\": {message}"),
                });
                return;
            }
        }
        engine.save_slots = save::list_slots_in(&engine.project.id, engine.save_branch.as_deref())
            .unwrap_or_default();
    }
    blockloom_core::sense::publish_saves(&engine.save_slot, &engine.save_slots);
}

/// Speaks the run's language for the rest of the run. Empty reads as the
/// project's default language.
pub(crate) fn apply_set_language(engine: &mut Engine, language: &str) {
    use blockloom_core::locale::Localization;
    let language = Localization::normalize_language(language);
    engine.language = if language.is_empty() {
        Localization::normalize_language(engine.project.localization.language_or_default())
    } else {
        language
    };
    if engine.language.is_empty() {
        engine.language = blockloom_core::locale::DEFAULT_LANGUAGE.to_string();
    }
    blockloom_core::sense::publish_language(&engine.language);
}

pub(crate) fn load_saved_data(engine: &mut Engine) {
    use blockloom_core::locale::{DEFAULT_LANGUAGE, Localization};
    use blockloom_core::save;
    // A shared checkpoint needs both owners in the chosen slot before the first script.
    let living = &engine.project.living;
    engine.save_slot = living
        .materials
        .as_ref()
        .filter(|m| living.enabled && !m.checkpoint_plugin.is_empty())
        .map_or_else(
            || save::DEFAULT_SLOT.to_string(),
            |m| save::normalize_slot(&m.checkpoint_slot),
        );
    let language =
        Localization::normalize_language(engine.project.localization.language_or_default());
    engine.language = if language.is_empty() {
        DEFAULT_LANGUAGE.to_string()
    } else {
        language
    };
    blockloom_core::sense::set_locale_table(Some(engine.project.localization.clone()));
    load_save_slot(engine, "");
    blockloom_core::sense::publish_saves(&engine.save_slot, &engine.save_slots);
    blockloom_core::sense::publish_language(&engine.language);
}

/// Persists the variable slots named by this step's save-data effects. This
/// runs while paused too, since a settings menu is the common caller.
pub fn apply_saved_data(effects: Res<PendingEffects>, mut engine: NonSendMut<Engine>) {
    if !engine.running {
        return;
    }
    for effect in &effects.0 {
        let Effect::SaveVariable { actor, name, clear } = effect else {
            continue;
        };
        apply_save_variable(&mut engine, actor, name, *clear);
    }
}

/// Freezes or thaws the world. The editor's Pause button and the `pause
/// game` block both land here, so the timer is shifted forward by the paused
/// span exactly once however the pause was asked for.
pub fn set_paused(engine: &mut Engine, paused: bool, now: f64) {
    if paused == engine.paused {
        return;
    }
    engine.paused = paused;
    if paused {
        engine.pause_began = Some(now);
    } else if let Some(began) = engine.pause_began.take() {
        // Shift the start forward by the paused span so the timer resumes
        // where it froze instead of jumping.
        engine.started_at += now - began;
    }
    // The schedulers keep their own copy: a paused world still gives a slice
    // to strands the interface started, so a pause menu's buttons work.
    engine.vm.set_paused(paused);
    if let Some(logic) = &mut engine.logic {
        logic.set_paused(paused);
    }
}

/// Re-pauses after a stepped tick (`EditorMessage::Step`). Runs last in the
/// fixed chain, so the one tick simulated fully before freezing again.
pub fn finish_step(mut engine: NonSendMut<Engine>, time: Res<Time>) {
    if !engine.pause_after_tick {
        return;
    }
    engine.pause_after_tick = false;
    if engine.running && !engine.paused {
        set_paused(&mut engine, true, time.elapsed_secs_f64());
    }
}

#[cfg(all(test, not(any(target_arch = "wasm32", target_os = "android"))))]
#[test]
fn ordinary_save_guard() {
    use crate::engine::InsertEngine;
    use blockloom_core::save;
    use std::{env, fs, process::Command};

    // Set the data root on a child only. Other tests share this process.
    let Ok(id) = env::var("BLOCKLOOM_SAVE_GUARD_TEST") else {
        let id = blockloom_core::sync::new_session();
        let root = env::temp_dir().join(format!("blockloom-save-{id}"));
        fs::create_dir(&root).unwrap();
        let status = Command::new(env::current_exe().unwrap())
            .args(["--exact", "world::run::ordinary_save_guard"])
            .env("BLOCKLOOM_SAVE_GUARD_TEST", id)
            .env("BLOCKLOOM_DATA_DIR", &root)
            .status()
            .unwrap();
        assert!(status.success() && root.join("checked").is_file());
        fs::remove_dir_all(root).unwrap();
        return;
    };
    let root = env::temp_dir().join(format!("blockloom-save-{id}"));
    assert_eq!(blockloom_core::project::data_dir(), root.join("blockloom"));
    let (_, incoming) = std::sync::mpsc::channel();
    let mut engine = Engine::new(incoming, Mode::TwoD);
    engine.project.create_global("cargo").unwrap();
    engine.vm.load(&engine.project);
    engine.running = true;
    let project = engine.project.id.clone();
    let main = save::path(&project);
    fs::create_dir_all(main.parent().unwrap()).unwrap();
    fs::write(&main, "{").unwrap();
    load_saved_data(&mut engine);
    assert!(persist_save_data(&engine).is_err());
    apply_save_variable(&mut engine, "", "cargo", false);
    assert_eq!(fs::read_to_string(&main).unwrap(), "{");

    // Even a readable replacement needs a successful reload before writes.
    let mut restored = save::SaveData::default();
    restored
        .globals
        .insert("cargo".into(), Evaluated::Number(17.0));
    let bytes = serde_json::to_vec(&restored).unwrap();
    fs::write(&main, &bytes).unwrap();
    let mut app = App::new();
    app.insert_engine(engine);
    app.insert_resource(PendingEffects(vec![Effect::SaveVariable {
        actor: String::new(),
        name: "cargo".into(),
        clear: false,
    }]));
    app.add_systems(Update, apply_saved_data);
    app.update();
    assert_eq!(fs::read(&main).unwrap(), bytes);
    let mut engine = app.world_mut().non_send_mut::<Engine>();
    apply_save_slot_switch(&mut engine, "", save::DEFAULT_SLOT);
    assert_eq!(engine.variables.read("", "cargo"), Evaluated::Number(17.0));
    assert!(!engine.save_read_failed);

    let other = save::slot_path(&project, "other");
    fs::write(&other, "damaged").unwrap();
    apply_save_slot_switch(&mut engine, "", "other");
    engine.variables.write("", "cargo", Evaluated::Number(9.0));
    apply_save_variable(&mut engine, "", "cargo", false);
    assert!(persist_save_data(&engine).is_err());
    assert_eq!(fs::read_to_string(&other).unwrap(), "damaged");
    assert_eq!(fs::read(&main).unwrap(), bytes);

    let living = other.with_extension("living");
    fs::create_dir(&living).unwrap();
    assert!(save::delete_slot(&project, "other").is_err());
    assert!(living.exists());
    fs::write(&other, &bytes).unwrap();
    apply_save_slot_switch(&mut engine, "", "other");
    engine.variables.write("", "cargo", Evaluated::Number(21.0));
    apply_save_variable(&mut engine, "", "cargo", false);
    assert_eq!(
        save::read(&other).unwrap().globals["cargo"],
        Evaluated::Number(21.0)
    );
    assert!(save::delete_slot(&project, "other").unwrap());
    assert!(!other.exists() && !living.exists());
    assert_eq!(fs::read(&main).unwrap(), bytes);
    fs::write(root.join("checked"), "").unwrap();
}
