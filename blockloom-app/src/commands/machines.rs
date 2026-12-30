//! Machines in the editor: every edit is one undo step of the ordinary
//! document. What has to be worked out (a check, an offer, a repair, a try)
//! is worked out on a copy without holding the project, and turned down if
//! the project moved on meanwhile.

use super::{auto_save, emit, lock, project_dir, push_undo, sync_runtime};
use crate::AppHandle;
use crate::state::{AppState, SharedState};
use blockloom_core::machine::check::{self, PortType, bind, claimed, compile, ports, states};
use blockloom_core::machine::draw::strokes;
use blockloom_core::machine::kits::{self, Kit, Made, Spot};
use blockloom_core::machine::make::{self, Brief, Offer, pace, scene_mark};
use blockloom_core::machine::repair::{Fix, describe, repairs};
use blockloom_core::machine::solve::{Budget, Tags, confirm, solve, tell_step};
use blockloom_core::machine::spec::*;
use blockloom_core::machine::survey::{Ground, look};
use blockloom_core::machine::{MachineSpec, Trouble};
use blockloom_core::physics::PhysicsSettings;
use blockloom_core::project::{Project, Scene};
use blockloom_core::scene::Mode;
use blockloom_protocol::MachineWatch;
use glam::Vec3;
use serde_json::{Value, json};

const NO_PROJECT: &str = "No project is open: open or create one on the Dashboard";
const NO_MACHINE: &str =
    "That actor carries no Machine: pick one that does, or make one with create-machine";
const MOVED_ON: &str = "The machine changed meanwhile: look at it again, then change it";

/// What the panel has open, and what was worked out and not taken yet.
#[derive(Debug, Default)]
pub(crate) struct Bench {
    /// The machine that is drawn in the scene and followed while it runs.
    pub(crate) open: Option<String>,
    offers: Vec<Offer>,
    /// The offer that is drawn, by id.
    shown: Option<String>,
    /// Repairs, and the machine they are for.
    fixes: (String, Vec<Fix>),
}

/// What the world should draw and follow, as the project stands.
pub(crate) fn watch(s: &AppState) -> MachineWatch {
    let bench = &s.machines;
    let Some(project) = s.project() else {
        return MachineWatch::default();
    };
    let shown = bench.shown.as_ref();
    if let Some(offer) = shown.and_then(|id| bench.offers.iter().find(|o| o.id == *id)) {
        let mut actors = project.active_scene().actors.clone();
        actors.extend(offer.actors.iter().cloned());
        let ghosts: Vec<String> = offer.actors.iter().map(|a| a.id.clone()).collect();
        let root = ghosts.first().cloned().unwrap_or_default();
        return MachineWatch {
            machine: None,
            strokes: strokes(&actors, &project.physics, &root, &ghosts),
        };
    }
    let Some(open) = &bench.open else {
        return MachineWatch::default();
    };
    MachineWatch {
        machine: Some(open.clone()),
        strokes: if s.running {
            Vec::new()
        } else {
            strokes(&project.active_scene().actors, &project.physics, open, &[])
        },
    }
}

/// What is wrong with the machines of a project, for the Problems panel.
pub(crate) fn troubles(project: &Project) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    for scene in &project.scenes {
        for (id, trouble) in check::in_scene(&scene.actors, &project.living) {
            let name = scene.actor(&id).map_or("Machine", |a| a.name.as_str());
            let severity = if trouble.warning { "warning" } else { "error" };
            out.push((
                severity,
                format!("{}: {name}: {}", scene.name, trouble.message),
            ));
        }
        if scene.world.mode != Mode::ThreeD
            && let Some(actor) = (scene.actors.iter()).find(|a| a.components.machine().is_some())
        {
            let name = &actor.name;
            let line = format!(
                "{}: {name}: machines are 3D only and won't run here",
                scene.name
            );
            out.push(("warning", line));
        }
    }
    out
}

fn machine_of<'a>(scene: &'a Scene, id: &str) -> Result<&'a MachineSpec, String> {
    let actor = scene.actor(id).ok_or(NO_MACHINE)?;
    actor.components.machine().ok_or_else(|| NO_MACHINE.into())
}

/// One undoable edit of the open scene. `change` works on a copy, so one
/// that is refused leaves nothing behind.
fn edit<T>(
    state: &SharedState,
    app: &AppHandle,
    change: impl FnOnce(&mut Scene, &PhysicsSettings) -> Result<T, String>,
) -> Result<T, String> {
    let mut s = lock(state)?;
    let project = s.project().ok_or(NO_PROJECT)?;
    if project.world.mode != Mode::ThreeD {
        return Err("Machines are 3D: open or make a 3D scene".into());
    }
    let settings = project.physics.clone();
    let mut scene = project.active_scene().clone();
    let out = change(&mut scene, &settings)?;
    push_undo(&mut s);
    if let Some(project) = s.project_mut() {
        *project.active_scene_mut() = scene;
    }
    auto_save(&mut s);
    sync_runtime(&mut s);
    emit(app, &mut s);
    Ok(out)
}

/// An edit of one machine's own document, which moves its revision on.
fn rework<T>(
    state: &SharedState,
    app: &AppHandle,
    id: &str,
    change: impl FnOnce(&mut Scene, &PhysicsSettings, &mut MachineSpec) -> Result<T, String>,
) -> Result<T, String> {
    edit(state, app, |scene, settings| {
        let mut machine = machine_of(scene, id)?.clone();
        let out = change(scene, settings, &mut machine)?;
        machine.revision += 1;
        machine.normalize();
        let actor = scene.actor_mut(id).ok_or(NO_MACHINE)?;
        *actor.components.machine_mut().ok_or(NO_MACHINE)? = machine;
        Ok(out)
    })
}

/// `create-machine`: an empty machine on an actor of its own.
pub(crate) fn create_machine(
    state: &SharedState,
    app: &AppHandle,
    name: Option<String>,
    at: Option<[f32; 3]>,
) -> Result<Value, String> {
    let id = edit(state, app, |scene, _| {
        let name = name.filter(|n| !n.trim().is_empty());
        let name = scene.unique_actor_name(name.as_deref().unwrap_or("Machine"));
        let at = Vec3::from(at.unwrap_or_default());
        Ok(scene.add_actor(kits::root(&name, at, MachineSpec::default())))
    })?;
    open_machine(state, app, Some(id.clone()))?;
    Ok(json!({"actor": id}))
}

/// A kit by its name or as an object, where what is left out is as usual.
fn kit_of(wish: &Value) -> Result<Kit, String> {
    let names = || {
        let all = Kit::ALL.iter().map(|k| k.name().to_lowercase());
        all.collect::<Vec<_>>().join(", ")
    };
    let name = wish.as_str().or(wish["kit"].as_str()).unwrap_or_default();
    let kit = Kit::named(name)
        .ok_or_else(|| format!("There is no kit \"{name}\": pick one of {}", names()))?;
    let mut value = serde_json::to_value(kit).map_err(|e| e.to_string())?;
    for (key, given) in wish.as_object().into_iter().flatten() {
        if key != "kit" {
            if value[key].is_null() {
                return Err(format!("A {name} has no \"{key}\": leave it out"));
            }
            value[key] = given.clone();
        }
    }
    serde_json::from_value(value).map_err(|e| format!("That {name} can't be read: {e}"))
}

/// `add-machine-part`: a part made from a kit, one that an actor in the scene
/// already is, or one that is nowhere in the world, such as a latch.
#[allow(clippy::too_many_arguments)]
pub(crate) fn add_part(
    state: &SharedState,
    app: &AppHandle,
    id: String,
    kit: Option<Value>,
    actor: Option<String>,
    does: Option<Value>,
    name: Option<String>,
    at: Option<[f32; 3]>,
    turn: Option<f32>,
) -> Result<Value, String> {
    rework(state, app, &id, |scene, settings, machine| {
        let named = name.filter(|n| !n.trim().is_empty());
        let given = |does: Value| -> Result<Does, String> {
            serde_json::from_value(does).map_err(|e| format!("That part can't be read: {e}"))
        };
        let made = match (kit, actor, does) {
            (Some(kit), None, None) => {
                let kit = kit_of(&kit)?;
                let label = named.unwrap_or_else(|| kit.name().to_string());
                let root = Vec3::from(scene.actor(&id).ok_or(NO_MACHINE)?.placement().position);
                // Beside what is there, until somebody moves it.
                let beside = root + Vec3::X * 3.0 * (machine.parts.len() + 1) as f32;
                let spot = Spot::new(at.map_or(beside, Vec3::from), turn.unwrap_or(0.0));
                let name = scene.unique_actor_name(&label);
                let made = kits::add(scene, &settings.materials, &id, kit, &name, spot)?;
                (label, made)
            }
            (None, Some(actor), does) => {
                let found = (scene.actors.iter()).find(|a| a.id == actor || a.name == actor);
                let found = found.ok_or("That actor isn't in this scene: pick another")?;
                if machine.parts.iter().any(|p| p.actor == found.id) {
                    return Err(format!("{} is a part of it already", found.name));
                }
                let does = match does {
                    Some(does) => given(does)?,
                    None => kits::adopt(found),
                };
                let made = Made {
                    actor: found.id.clone(),
                    does: Some(does),
                    others: Vec::new(),
                };
                (named.unwrap_or_else(|| found.name.clone()), made)
            }
            (None, None, Some(does)) => {
                let does = given(does)?;
                let label = named.unwrap_or_else(|| does.name().to_string());
                let made = Made {
                    actor: String::new(),
                    does: Some(does),
                    others: Vec::new(),
                };
                (label, made)
            }
            _ => {
                return Err(
                    "Say what to add: a kit, an actor of the scene, or what it does".into(),
                );
            }
        };
        let (label, made) = made;
        let part = kits::join(machine, &label, &made);
        if part.is_none() {
            // A crate is no part. It is something to carry.
            let cargo = machine.fresh_id(&label);
            let place = machine.start.clone();
            machine.cargo.push(Cargo {
                id: cargo.clone(),
                label,
                actor: made.actor.clone(),
                place,
                counts_as: String::new(),
            });
            return Ok(json!({"cargo": cargo, "actor": made.actor}));
        }
        Ok(json!({"part": part, "actor": made.actor}))
    })
}

/// `remove-machine-part`: the part and what names it. The actor stays unless
/// it was asked to go too.
pub(crate) fn remove_part(
    state: &SharedState,
    app: &AppHandle,
    id: String,
    part: String,
    and_actor: bool,
) -> Result<(), String> {
    rework(state, app, &id, |scene, _, machine| {
        let at = machine.parts.iter().position(|p| p.id == part);
        let at =
            at.ok_or_else(|| format!("There is no part \"{part}\": it may be gone already"))?;
        let gone = machine.parts.remove(at);
        machine.forget(&part);
        if and_actor && !gone.actor.is_empty() {
            let hangs =
                |a: &blockloom_core::project::Actor| a.parent() == Some(gone.actor.as_str());
            if let Some(other) = scene.actors.iter().find(|a| hangs(a)) {
                return Err(format!("{} hangs off it: move that first", other.name));
            }
            scene.actors.retain(|a| a.id != gone.actor);
        }
        Ok(())
    })
}

fn end_of(machine: &MachineSpec, text: &str, output: bool) -> Result<(End, PortType), String> {
    let side = if output { "output" } else { "input" };
    let Some((part, port)) = text.split_once('.') else {
        return Err(format!(
            "\"{text}\" is no {side}: write part.port, such as lever.on"
        ));
    };
    let found = machine
        .part(part)
        .ok_or_else(|| format!("There is no part \"{part}\": add it first"))?;
    let all = ports(&found.does);
    let Some(at) = all.iter().find(|p| p.name == port && p.output == output) else {
        let names: Vec<&str> = (all.iter().filter(|p| p.output == output))
            .map(|p| p.name.as_str())
            .collect();
        return Err(format!(
            "{} has no {side} \"{port}\": it has {}",
            found.title(),
            if names.is_empty() {
                "none".into()
            } else {
                names.join(", ")
            }
        ));
    };
    Ok((End::new(part, port), at.kind))
}

/// `wire-machine`: joins an output to an input of the same kind. An input
/// that takes one wire lets go of the one it had.
pub(crate) fn wire(
    state: &SharedState,
    app: &AppHandle,
    id: String,
    from: String,
    to: String,
    ratio: Option<f32>,
) -> Result<Value, String> {
    rework(state, app, &id, |_, _, machine| {
        let (from, out) = end_of(machine, &from, true)?;
        let (to, takes) = end_of(machine, &to, false)?;
        if out != takes {
            return Err(format!(
                "That puts out a {} and the other takes a {}: join two of a kind",
                out.name(),
                takes.name()
            ));
        }
        if machine.wires.iter().any(|w| w.from == from && w.to == to) {
            return Err("Those two are joined already".into());
        }
        let many = machine.part(&to.part).is_some_and(|p| {
            (ports(&p.does).iter()).any(|port| port.name == to.port && !port.output && port.many)
        });
        if !many {
            machine.wires.retain(|w| w.to != to);
        }
        let wire = machine.wire((&from.part, &from.port), (&to.part, &to.port));
        if let (Some(ratio), Some(last)) = (ratio, machine.wires.last_mut()) {
            last.ratio = ratio;
        }
        if (machine.wires.last()).is_some_and(|w| check::goes_round(machine, w)) {
            return Err("That goes round in a circle: put a Delay or a Latch in between".into());
        }
        Ok(json!({"wire": wire}))
    })
}

/// `unwire-machine`: takes a wire out.
pub(crate) fn unwire(
    state: &SharedState,
    app: &AppHandle,
    id: String,
    wire: String,
) -> Result<(), String> {
    rework(state, app, &id, |_, _, machine| {
        let had = machine.wires.len();
        machine.wires.retain(|w| w.id != wire);
        if machine.wires.len() == had {
            return Err(format!(
                "There is no wire \"{wire}\": it may be gone already"
            ));
        }
        Ok(())
    })
}

/// `edit-machine`: the whole document at once, made from the one with that
/// revision.
pub(crate) fn edit_machine(
    state: &SharedState,
    app: &AppHandle,
    id: String,
    machine: Value,
    revision: u64,
) -> Result<Value, String> {
    let next: MachineSpec =
        serde_json::from_value(machine).map_err(|e| format!("That machine can't be read: {e}"))?;
    if next.version > FORMAT {
        return Err("That machine was made by a newer Blockloom: update to open it".into());
    }
    rework(state, app, &id, |_, _, machine| {
        if machine.revision != revision {
            return Err(MOVED_ON.into());
        }
        *machine = next;
        machine.revision = revision;
        Ok(json!({"revision": revision + 1}))
    })
}

/// `open-machine`: draws one in the scene view and follows it while the game
/// runs, or none.
pub(crate) fn open_machine(
    state: &SharedState,
    app: &AppHandle,
    id: Option<String>,
) -> Result<(), String> {
    let mut s = lock(state)?;
    s.machines.open = id;
    app.publish(&mut s);
    Ok(())
}

/// The open scene and its physics, to work something out on.
fn copy(state: &SharedState) -> Result<(Scene, PhysicsSettings), String> {
    let s = lock(state)?;
    let project = s.project().ok_or(NO_PROJECT)?;
    Ok((project.active_scene().clone(), project.physics.clone()))
}

fn said(machine: &MachineSpec, troubles: &[Trouble]) -> Value {
    let one = |t: &Trouble| {
        let title = machine.title(&t.at);
        json!({"at": t.at, "title": title, "message": t.message, "warning": t.warning})
    };
    troubles.iter().map(one).collect()
}

/// `check-machine`: everything that is wrong with it, the shortest way
/// through and the shortest way to get stuck. Changes nothing.
pub(crate) fn check_machine(state: &SharedState, id: String) -> Result<Value, String> {
    let (scene, settings) = copy(state)?;
    let machine = machine_of(&scene, &id)?;
    let actor = scene.actor(&id).ok_or(NO_MACHINE)?;
    let parts: Vec<Value> = (machine.parts.iter())
        .map(|part| {
            json!({
                "id": part.id,
                "title": part.title(),
                "kind": part.does.name(),
                "ports": ports(&part.does),
                "states": states(&part.does),
            })
        })
        .collect();
    let mut out = json!({
        "actor": id,
        "name": actor.name,
        "revision": machine.revision,
        "parts": parts,
        "through": "unknown",
        "neverStuck": "unknown",
        "steps": [],
        "wants": [],
    });
    let (bound, mut found) = bind(machine, actor, &scene.actors);
    if let Some(project) = lock(state)?.project() {
        found.extend(claimed(machine, &bound, &project.living));
    }
    found.extend(look(machine, &bound, &scene.actors, &settings));
    let plan = match compile(machine) {
        Err(troubles) => {
            found.splice(0..0, troubles);
            out["ok"] = json!(false);
            out["troubles"] = said(machine, &found);
            return Ok(out);
        }
        Ok((plan, warnings)) => {
            found.splice(0..0, warnings);
            plan
        }
    };
    let tags = Tags::of(machine);
    let verdict = solve(&plan, tags.clone(), Budget::default());
    found.extend(verdict.troubles(&plan));
    let tell =
        |steps: &[Step]| -> Vec<String> { steps.iter().map(|s| tell_step(&plan, s)).collect() };
    if !plan.goal.is_empty() {
        out["through"] = json!(verdict.through);
        out["neverStuck"] = json!(verdict.never_stuck);
    }
    out["steps"] = json!(tell(&verdict.steps));
    out["trap"] = json!(verdict.trap.as_deref().map(tell));
    out["states"] = json!(verdict.states);
    out["complete"] = json!(verdict.complete);
    out["wants"] = json!(verdict.wants);
    if !verdict.steps.is_empty() {
        let ground = Ground::of(&scene.actors, &settings);
        let played = confirm(
            &plan,
            &tags,
            &verdict.steps,
            &pace(machine, &bound, &ground),
        );
        out["seconds"] = json!(played.seconds);
        if !played.through {
            found.push(Trouble::new("", played.why));
        }
    }
    found.sort_by_key(|t| t.warning);
    out["ok"] = json!(found.iter().all(|t| t.warning));
    out["troubles"] = said(machine, &found);
    Ok(out)
}

/// `offer-machines`: whole machines that fit between places of the scene.
/// They are kept until the next time, and nothing is added yet.
pub(crate) fn offer(state: &SharedState, app: &AppHandle, brief: Brief) -> Result<Value, String> {
    let (scene, settings) = copy(state)?;
    if scene.world.mode != Mode::ThreeD {
        return Err("Machines are 3D: open or make a 3D scene".into());
    }
    let found = make::offers(&scene, &settings, &brief);
    let mut s = lock(state)?;
    s.machines.shown = None;
    s.machines.offers = found.as_ref().cloned().unwrap_or_default();
    app.publish(&mut s);
    let list = s.machines.offers.iter().map(|offer| {
        let plan = offer.machine().and_then(|m| compile(m).ok());
        let steps: Vec<String> = plan.map_or_else(Vec::new, |(plan, _)| {
            (offer.verdict.steps.iter())
                .map(|s| tell_step(&plan, s))
                .collect()
        });
        json!({
            "id": offer.id,
            "about": offer.about,
            "steps": steps,
            "seconds": offer.seconds,
            "states": offer.verdict.states,
            "neverStuck": offer.verdict.never_stuck,
            "actors": offer.actors.len(),
        })
    });
    let list: Value = list.collect();
    found.map(|_| json!({"offers": list}))
}

/// `show-machine-offer`: draws one in the scene view, or none.
pub(crate) fn show_offer(
    state: &SharedState,
    app: &AppHandle,
    offer: Option<String>,
) -> Result<(), String> {
    let mut s = lock(state)?;
    if let Some(id) = &offer
        && !s.machines.offers.iter().any(|o| o.id == *id)
    {
        return Err("That offer is gone: ask for some again".into());
    }
    s.machines.shown = offer;
    app.publish(&mut s);
    Ok(())
}

/// `take-machine-offer`: puts one in the scene it was made for, as ordinary
/// actors, in one undo step.
pub(crate) fn take_offer(
    state: &SharedState,
    app: &AppHandle,
    offer: String,
) -> Result<Value, String> {
    let kept = {
        let s = lock(state)?;
        let found = s.machines.offers.iter().find(|o| o.id == offer).cloned();
        found.ok_or("That offer is gone: ask for some again")?
    };
    let id = edit(state, app, |scene, _| make::take(scene, &kept))?;
    let mut s = lock(state)?;
    s.machines.offers.clear();
    s.machines.shown = None;
    s.machines.open = Some(id.clone());
    app.publish(&mut s);
    Ok(json!({"actor": id}))
}

/// `repair-machine`: the smallest changes that put one right. None is made.
pub(crate) fn repair(state: &SharedState, id: String) -> Result<Value, String> {
    let (scene, _) = copy(state)?;
    let machine = machine_of(&scene, &id)?;
    if machine.goal.is_empty() {
        return Err(
            "It has no goal, so nobody can say what is wrong with it: set one first".into(),
        );
    }
    let found = repairs(machine)?;
    let plans = found.iter().map(|fix| {
        let steps: Vec<String> = compile(&fix.machine).map_or_else(
            |_| Vec::new(),
            |(plan, _)| fix.steps.iter().map(|s| tell_step(&plan, s)).collect(),
        );
        json!({"about": describe(fix), "steps": steps})
    });
    let list: Vec<Value> = plans.collect();
    let mut s = lock(state)?;
    s.machines.fixes = (id, found);
    Ok(json!({"repairs": list}))
}

/// `use-machine-repair`: makes one of the changes that were found last.
pub(crate) fn use_repair(
    state: &SharedState,
    app: &AppHandle,
    id: String,
    repair: usize,
) -> Result<(), String> {
    let fix = {
        let s = lock(state)?;
        let (of, fixes) = &s.machines.fixes;
        let fix = fixes.get(repair).filter(|_| *of == id).cloned();
        fix.ok_or("That repair is gone: look for repairs again")?
    };
    edit(state, app, |scene, settings| {
        make::mend(scene, settings, &id, &fix)
    })?;
    lock(state)?.machines.fixes = Default::default();
    Ok(())
}

/// `try-machine`: plays the shortest way through in a world of its own, with
/// real bodies and someone who walks it. Changes nothing.
pub(crate) fn try_machine(state: &SharedState, id: String) -> Result<Value, String> {
    let (project, dir, runtime, mark) = {
        let s = lock(state)?;
        let project = s.project().cloned().ok_or(NO_PROJECT)?;
        let dir = project_dir(&s)?;
        machine_of(project.active_scene(), &id)?;
        let runtime =
            super::project_runtime_for(&s)?.unwrap_or_else(blockloom_protocol::runtime_path);
        let mark = scene_mark(&project.active_scene().actors);
        (project, dir, runtime, mark)
    };
    let pack = blockloom_core::pack::GamePack::new(project);
    let text = serde_json::to_string(&pack).map_err(|e| e.to_string())?;
    let file = tempfile::Builder::new()
        .prefix("blockloom-machine-")
        .suffix(".json")
        .tempfile()
        .and_then(|file| std::fs::write(file.path(), text).map(|()| file))
        .map_err(|e| format!("couldn't write the scene to try: {e}"))?;
    let output = blockloom_core::process::background_command(runtime)
        .arg("--try-machine")
        .arg(file.path())
        .arg(&id)
        .arg(&dir)
        .output()
        .map_err(|e| format!("couldn't start the game runtime to try it: {e}"))?;
    let text = String::from_utf8_lossy(&output.stdout);
    let mut trial: Value = (text.lines().rev())
        .find_map(|line| serde_json::from_str(line).ok())
        .ok_or_else(|| {
            let why = String::from_utf8_lossy(&output.stderr);
            let why = why.trim().lines().last().unwrap_or_default().to_string();
            if why.is_empty() {
                "The try ended without a result: play it by hand".to_string()
            } else {
                why
            }
        })?;
    let (now, _) = copy(state)?;
    trial["stale"] = json!(scene_mark(&now.actors) != mark);
    Ok(trial)
}
