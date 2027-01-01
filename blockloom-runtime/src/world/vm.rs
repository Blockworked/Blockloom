//! Stepping the block VM and switching scenes.

use super::*;

/// One block-program tick per fixed step, through native logic in a fast build
/// and the VM otherwise. Effects take the same path after either scheduler.
pub fn step_vm(
    mut engine: NonSendMut<Engine>,
    time: Res<Time>,
    real: Res<Time<Real>>,
    mut effects: ResMut<PendingEffects>,
    mut manager: Option<ResMut<crate::ui::UiManager>>,
    warmup: Option<Res<crate::streaming::Warmup>>,
    transforms: Query<&Transform, With<ActorId>>,
    queries: crate::queries::QueryAccess,
) {
    // A paused world is still stepped: the scheduler gives a slice to the
    // strands the interface started and skips everything else, which is what
    // keeps a pause menu's own buttons alive.
    if !engine.running {
        return;
    }
    let real_dt = real.delta_secs().max(0.0);
    let elapsed = time.elapsed_secs_f64();
    let now = engine.run_time(elapsed);
    let wall = engine.wall_time(real.elapsed_secs_f64());
    // Cover is a simulation wait on the wall clock, so a headless authority
    // (the integrated server, or a playmode test) advances it without the
    // presentation veil system. The display advances a client's own veil.
    if engine.veil.phase == crate::transition::VeilPhase::Out {
        engine.veil.advance_out(real_dt);
    }
    if engine.veil.phase == crate::transition::VeilPhase::In && warmup.is_none() {
        // No presentation warmup in a headless authority: once the swap is
        // made the reveal can finish here too.
        engine.veil.advance_in(real_dt);
    }
    // A scene switch the blocks asked for earlier: count down so the
    // outgoing scene's `when scene ends` strands run first, then unload and
    // load. Two ticks: one for the ended strands to start, one for them to
    // run before the world goes away. A named transition also covers the
    // outgoing scene on the wall clock first, so the swap waits for cover.
    if engine.pending_scene.is_some() {
        if let Some((_, _, ticks)) = engine.pending_scene.as_mut()
            && *ticks > 0
        {
            *ticks -= 1;
        }
        let due = engine
            .pending_scene
            .as_ref()
            .is_some_and(|(_, _, ticks)| *ticks == 0);
        if due {
            // Keep the outgoing world intact until the hosted page has mounted the incoming files.
            #[cfg(target_arch = "wasm32")]
            if let Some((wanted, _, _)) = &engine.pending_scene
                && let Some(id) = resolve_scene(&engine, wanted)
                && !crate::web::scenes::ready(&id)
            {
                return;
            }
            if engine.veil.ready_to_switch() {
                let (scene, transition, _) = engine.pending_scene.take().expect("checked above");
                engine.scene_switch_wait = 0.0;
                engine.scene_switch_warned = false;
                if let Err(message) = perform_scene_switch(
                    &mut engine,
                    &transforms,
                    &scene,
                    &transition,
                    manager.as_deref_mut(),
                    elapsed,
                ) {
                    bridge::send(&RuntimeMessage::Error {
                        actor: String::new(),
                        message: message.clone(),
                    });
                    effects.0.push(Effect::Error {
                        actor: String::new(),
                        message,
                    });
                }
            } else {
                engine.scene_switch_wait += real_dt;
                if engine.scene_switch_wait > 2.0 && !engine.scene_switch_warned {
                    engine.scene_switch_warned = true;
                    let scene = engine
                        .pending_scene
                        .as_ref()
                        .map(|(scene, _, _)| scene.clone())
                        .unwrap_or_default();
                    let message = format!(
                        "scene switch to \"{scene}\" is waiting for the transition veil to cover"
                    );
                    bridge::send(&RuntimeMessage::Error {
                        actor: String::new(),
                        message: message.clone(),
                    });
                    effects.0.push(Effect::Error {
                        actor: String::new(),
                        message,
                    });
                }
            }
        }
    }
    // Update rebuilds the actors after the fixed loop. A catch-up tick can
    // still see the outgoing entities, which would lose the start effects.
    if engine.scene_start_pending {
        if engine.rebuild {
            return;
        }
        engine.scene_start_pending = false;
        engine.fire(Event::SceneStarted);
    }
    deliver_contacts(&mut engine);
    let scenes: Vec<_> = engine
        .project
        .scenes
        .iter()
        .map(|s| s.name.clone())
        .collect();
    blockloom_core::sense::publish_run(
        now,
        wall,
        engine.paused,
        &engine.project.active_scene().name,
        &scenes,
    );
    // Which slot this run writes to and which slots have files, plus the
    // run's language: sampled with the scenes so the VM, compiled logic
    // and reporters agree on the same tick.
    blockloom_core::sense::publish_saves(&engine.save_slot, &engine.save_slots);
    blockloom_core::sense::publish_language(&engine.language);
    let mut produced = Vec::new();
    let mut messages = Vec::new();
    let tick = engine.contact_ticks;
    queries.scope(tick, || {
        if engine.logic.is_some() {
            let variables = engine.variables.clone();
            let lists = engine.lists.clone();
            let dicts = engine.dicts.clone();
            engine.logic.as_mut().expect("checked above").tick(
                now,
                wall,
                variables,
                lists,
                dicts,
                &mut produced,
                &mut messages,
            );
        } else {
            engine.vm.tick_at(now, wall, &mut produced);
        }
    });
    for message in messages {
        engine.fire(Event::Message(message));
    }
    for effect in &produced {
        // Module statements need the same fixed collider view as their reporters.
        if matches!(effect, Effect::PluginCall { .. }) {
            queries.scope(tick, || {
                apply_engine_effect(&mut engine, effect, &mut effects.0)
            });
        } else {
            apply_engine_effect(&mut engine, effect, &mut effects.0);
        }
    }
    effects.0.extend(produced);

    // An idle VM is still a live play session. It must keep accepting key,
    // click, collision, and broadcast events until Stop or `stop all` ends it.
}

/// Seconds between reports of what the blocks are doing, which is also how
/// long a block that ran once stays lit.
const BLOCK_REPORT_EVERY: f64 = 0.2;

/// Tells the editor which blocks ran, wait and failed since it last heard,
/// from the world that runs them.
pub fn report_blocks(
    mut engine: NonSendMut<Engine>,
    real: Res<Time<Real>>,
    mut last: Local<(f64, blockloom_core::vm::BlockReport)>,
) {
    let now = real.elapsed_secs_f64();
    if !engine.authority || now < last.0 {
        return;
    }
    last.0 = now + BLOCK_REPORT_EVERY;
    let Some(mut report) = engine.vm.take_block_report() else {
        last.1 = Default::default();
        return;
    };
    // Failures are only ever news, so they don't count as the state it left.
    let failed = std::mem::take(&mut report.failed);
    if failed.is_empty() && report == last.1 {
        return;
    }
    last.1 = report.clone();
    report.failed = failed;
    bridge::send(&RuntimeMessage::Blocks(report));
}

/// Applies the effects the engine itself answers, whoever asked: the block
/// VM, scripts and Rust systems all come through here, so a plugin call or a
/// save slot switch from a script does what the same block does. Says and
/// errors go to the editor console. Everything else is left for the world.
pub(crate) fn apply_engine_effect(engine: &mut Engine, effect: &Effect, errors: &mut Vec<Effect>) {
    match effect {
        Effect::CreateActor { .. } | Effect::CreateClone { .. } | Effect::DeleteActor { .. }
            if engine.logic.is_some() =>
        {
            engine.vm.observe_native_lifetime(effect)
        }
        Effect::Say { .. } | Effect::Error { .. } => engine.report_output(effect),
        Effect::PluginCall {
            actor,
            plugin,
            block,
            args,
        } => {
            // A block whose command is a module op runs here, in the
            // plugin's world module; the editor runs the rest.
            if !crate::plugins::run_block(engine, actor, plugin, block, args) {
                bridge::send(&RuntimeMessage::PluginCall {
                    actor: actor.clone(),
                    plugin: plugin.clone(),
                    block: block.clone(),
                    args: args.clone(),
                });
            }
        }
        Effect::SwitchScene {
            actor,
            scene,
            transition,
        } => request_scene_switch(engine, actor, scene, transition, errors),
        Effect::SwitchSaveSlot { actor, slot } => apply_save_slot_switch(engine, actor, slot),
        Effect::DeleteSaveSlot { actor, slot } => apply_save_slot_delete(engine, actor, slot),
        Effect::SetLanguage { language, .. } => apply_set_language(engine, language),
        _ => {}
    }
}

/// Starts one scene switch: validates the target, ends the outgoing scene and
/// starts the transition veil. Every switch path (the VM, scripts, paused UI
/// strands) comes through here, so invalid and dropped requests report in the
/// editor console instead of vanishing.
pub(crate) fn request_scene_switch(
    engine: &mut Engine,
    actor: &str,
    wanted: &str,
    transition: &str,
    errors: &mut Vec<Effect>,
) {
    let wanted = wanted.trim();
    let Some(target) = resolve_scene(engine, wanted) else {
        let message = format!("there's no scene named \"{wanted}\"");
        report_switch_error(actor, message, errors);
        return;
    };
    if let Some((pending, _, _)) = &engine.pending_scene {
        // The same switch asked twice (a button action and a script answering
        // one click, say) is already on its way; anything else is dropped.
        if resolve_scene(engine, pending).as_deref() == Some(target.as_str()) {
            return;
        }
        let message = format!(
            "can't switch to scene \"{wanted}\": a switch to \"{pending}\" is already pending"
        );
        report_switch_error(actor, message, errors);
        return;
    }
    if target == engine.project.active_scene {
        return;
    }
    engine.fire(Event::SceneEnded);
    let transition = transition.trim().to_string();
    engine.veil.start(&transition);
    engine.pending_scene = Some((wanted.to_string(), transition.clone(), 2));
    engine.scene_serial = engine.scene_serial.wrapping_add(1);
    engine.scene_transition = transition;
    engine.scene_switch_wait = 0.0;
    engine.scene_switch_warned = false;
}

fn report_switch_error(actor: &str, message: String, errors: &mut Vec<Effect>) {
    bridge::send(&RuntimeMessage::Error {
        actor: actor.to_string(),
        message: message.clone(),
    });
    errors.push(Effect::Error {
        actor: actor.to_string(),
        message,
    });
}

/// A scene name as the blocks spell it into the scene id it names, or `None`
/// for nothing by that name. Empty names no scene, the way an empty actor
/// slot means "myself" rather than a scene.
pub(crate) fn resolve_scene(engine: &Engine, wanted: &str) -> Option<String> {
    let wanted = wanted.trim();
    if wanted.is_empty() {
        return None;
    }
    engine
        .project
        .scenes
        .iter()
        .find(|scene| scene.name.eq_ignore_ascii_case(wanted))
        .map(|scene| scene.id.clone())
}

/// Loads the active scene's interface and screens, with the game's, into the
/// manager and updates `engine.interface` for widget actions. Passing no
/// manager still composes the document and leaves the reload flagged for the
/// next UI frame.
pub(crate) fn load_scene_interface(
    engine: &mut Engine,
    manager: Option<&mut crate::ui::UiManager>,
) {
    let composed = blockloom_core::ui_layers::scene_interface(
        engine.project_dir.as_deref(),
        &engine.project.active_scene().world,
        &engine.project.settings,
    );
    engine.interface = composed.document.clone();
    if let Some(manager) = manager {
        engine.interface_stale = false;
        manager.load(&composed.document);
        manager.set_screens(composed.screens, &composed.closed);
        manager.set_spaces(composed.spaces);
    } else {
        engine.interface_stale = true;
    }
    for message in composed.errors {
        bridge::send(&RuntimeMessage::Error {
            actor: String::new(),
            message,
        });
    }
}

/// Loads the active scene's interface and screens, with the game's, into the manager.
pub(crate) fn load_interface(engine: &mut Engine, manager: &mut crate::ui::UiManager) {
    load_scene_interface(engine, Some(manager));
}

/// Moves the live state from the current scene to `target`: survivors, their
/// converted placements, live actor maps and the active scene id.
fn carry_scene_state(
    engine: &mut Engine,
    transforms: &Query<&Transform, With<ActorId>>,
    target: &str,
) -> std::collections::HashSet<String> {
    // Opt-in survivors: authored or spawned actors carrying `Persist` stay
    // alive across the switch with live position, variables, lists, dicts
    // and attached components. Clones die even when their template survives.
    let keep = collect_survivors(engine);
    // Snapshot live placements into the carried docs before the world goes.
    for id in &keep {
        let live = engine
            .entities
            .get(id)
            .and_then(|entity| transforms.get(*entity).ok())
            .map(|transform| transform.translation.to_array());
        if let Some(position) = live {
            if let Some(actor) = engine.spawned.get_mut(id) {
                actor.components.placement_mut().position = position;
            } else if let Some(actor) = engine.project.active_scene().actor(id).cloned() {
                let mut carried = actor;
                carried.components.placement_mut().position = position;
                // A survivor whose parent didn't survive (and isn't in the
                // new scene) hangs off nothing rather than a ghost.
                if let Some(parent) = carried.parent().map(str::to_string) {
                    let parent_survives = keep.contains(&parent);
                    let parent_in_new = engine
                        .project
                        .scene(target)
                        .is_some_and(|scene| scene.actor(&parent).is_some());
                    if !parent_survives && !parent_in_new {
                        carried.components.remove("Parent");
                    }
                }
                engine.spawned.insert(id.clone(), carried);
            }
        } else if !engine.spawned.contains_key(id) {
            // Alive without a transform (unseen)? Carry the authored doc.
            if let Some(actor) = engine.project.active_scene().actor(id).cloned() {
                engine.spawned.insert(id.clone(), actor);
            }
        }
    }
    // Who flies on comes out where the other ground has them.
    if let Some(over) = &engine.crossing {
        for id in &keep {
            if let Some(actor) = engine.spawned.get_mut(id) {
                over.place(id, actor);
            }
        }
    }
    // Survivors carry live pixels or metres: put them in the new scene's.
    let from = engine.project.active_scene().world.mode;
    let to = engine.project.scene(target).map_or(from, |s| s.world.mode);
    for id in &keep {
        if let Some(actor) = engine.spawned.get_mut(id) {
            actor.convert_units(from, to);
        }
    }
    engine.project.active_scene = target.to_string();
    // Run-made actors die with the scene they were made in, survivors
    // excepted; a clone's template lives in the new scene's document or in
    // the carried survivors, or not at all.
    engine.spawned.retain(|id, _| keep.contains(id));
    engine.survivor_keep = keep.clone();
    engine.clones.clear();
    engine.last_created.clear();
    engine.speech.retain(|id, _| keep.contains(id));
    engine.touching.clear();
    engine.contacts.clear();
    engine.contact_ticks = 0;
    engine.driven.retain(|id| keep.contains(id));
    keep
}

/// Unloads the current scene and loads `wanted` (a scene name as the block
/// spelled it): globals and save data carry over, actor locals start fresh
/// except opt-in survivors, and the new scene rebuilds and warms up like a
/// fresh Play before its `when scene starts` strands run. Works across
/// dimensions too: the rebuild swaps the dim2/dim3 pipeline live under the
/// veil's cover.
pub(crate) fn perform_scene_switch(
    engine: &mut Engine,
    transforms: &Query<&Transform, With<ActorId>>,
    wanted: &str,
    transition: &str,
    manager: Option<&mut crate::ui::UiManager>,
    now: f64,
) -> Result<(), String> {
    let _ = transition;
    let Some(target) = resolve_scene(engine, wanted) else {
        engine.veil.reset();
        return Err(format!("there's no scene named \"{}\"", wanted.trim()));
    };
    if target == engine.project.active_scene {
        engine.veil.reset();
        return Ok(());
    }
    let keep = carry_scene_state(engine, transforms, &target);
    let project = engine.project.clone();
    if let Some(logic) = &mut engine.logic {
        // The generated program carries every scene, so it switches the way
        // the VM does below. A stale build that never saw this scene - or one
        // from before multi-scene logic - falls back to the VM instead. So
        // does a switch carrying survivors: native survivors ride the VM
        // until the runner learns them.
        let stale = !logic.load_scene(&target);
        if stale || !keep.is_empty() {
            engine.logic = None;
        }
    }
    engine.vm.load_scene_keep(&project, &keep);
    // The incoming scene's screens must be live before its scene-start
    // strands run, or their open/close/set effects land on the old interface.
    load_scene_interface(engine, manager);
    crate::plugins::scene_changed(engine);
    engine.rebuild = true;
    // A new scene starts running: its when-scene-starts strands must not be
    // skipped by a pause menu's frozen world.
    crate::world::set_paused(engine, false, now);
    engine.vm.set_paused(false);
    if let Some(logic) = &mut engine.logic {
        logic.set_paused(false);
    }
    engine.scene_start_pending = true;
    // The swap lands under cover; the reveal waits out the rebuild's warmup.
    engine.veil.begin_reveal();
    Ok(())
}

/// Applies a scene swap another world already made (the integrated server or
/// a LAN host): same carried state and incoming interface, but the simulation
/// belongs to the server, so no scene-started event is fired here.
pub(crate) fn apply_remote_scene_switch(
    engine: &mut Engine,
    transforms: &Query<&Transform, With<ActorId>>,
    target: &str,
    manager: Option<&mut crate::ui::UiManager>,
    now: f64,
) {
    let Some(target) = (if engine.project.scene(target).is_some() {
        Some(target.to_string())
    } else {
        resolve_scene(engine, target)
    }) else {
        bridge::send(&RuntimeMessage::Error {
            actor: String::new(),
            message: format!("there's no scene named \"{}\"", target.trim()),
        });
        return;
    };
    if target == engine.project.active_scene {
        engine.veil.begin_reveal();
        return;
    }
    let keep = carry_scene_state(engine, transforms, &target);
    let project = engine.project.clone();
    if let Some(logic) = &mut engine.logic
        && !logic.load_scene(&target)
    {
        engine.logic = None;
    }
    engine.vm.load_scene_keep(&project, &keep);
    load_scene_interface(engine, manager);
    crate::plugins::scene_changed(engine);
    engine.rebuild = true;
    crate::world::set_paused(engine, false, now);
    engine.vm.set_paused(false);
    if let Some(logic) = &mut engine.logic {
        logic.set_paused(false);
    }
    engine.veil.begin_reveal();
}

/// Who survives the switch: live authored or spawned actors carrying
/// `Persist` (authored or attached mid-run). Clones never do, even of a
/// survivor - they die with the scene they were made in.
pub(crate) fn collect_survivors(engine: &Engine) -> std::collections::HashSet<String> {
    let mut keep = std::collections::HashSet::new();
    // Authored survivors: in the old scene's document, alive, persisting.
    for actor in &engine.project.active_scene().actors {
        if engine.clones.contains_key(&actor.id) {
            continue;
        }
        if !engine.entities.contains_key(&actor.id) {
            continue;
        }
        let authored = actor.persists();
        let attached = engine
            .attached
            .get(&actor.id)
            .is_some_and(|held| held.contains("Persist"));
        if authored || attached {
            keep.insert(actor.id.clone());
        }
    }
    // Spawned survivors: created mid-run and given `Persist` since. Clones
    // still die - only non-clone spawned actors can carry.
    for (id, actor) in &engine.spawned {
        if engine.clones.contains_key(id) {
            continue;
        }
        if !engine.entities.contains_key(id) {
            continue;
        }
        let authored = actor.persists();
        let attached = engine
            .attached
            .get(id)
            .is_some_and(|held| held.contains("Persist"));
        if authored || attached {
            keep.insert(id.clone());
        }
    }
    keep
}
