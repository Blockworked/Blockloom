//! Actor `Script` components in the browser player. The export carries each
//! script's core wasm build as a Library file and names it in the component;
//! here every scripted actor gets its own instance in the shared script
//! host's sandbox, which is the same one desktop Play falls back to, so a
//! script reads the frame snapshot blocks read and asks for the same effects.
//!
//! A step runs `start` once, then the events the VM queued since the last
//! step, then `tick` and `frame` while unpaused, and `ui` always, so a
//! script's menu still answers while the game is paused.
//!
//! The scene's game systems run here too, first in each step and in list
//! order, the way desktop Play runs them: they hear the broadcast-shaped
//! events of the step before, do nothing while paused, and a system that
//! traps loses that step's asks and store writes and stops for the scene.

use blockloom_core::project::Project;
use blockloom_core::vm::{Effect, Event, Vm};
use blockloom_protocol::RuntimeMessage;
use blockloom_script_host::sandbox::WasmScript;
use blockloom_script_host::{Asked, ScriptEvent};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};

/// Scripts one game may run at once, clones of scripted actors included.
const MAX_RUNNING: usize = 64;

thread_local! {
    /// Run-log lines the host sends while a script runs.
    static SENT: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn sent(message: &RuntimeMessage) {
    if let RuntimeMessage::Error { message, .. } = message {
        SENT.with(|sent| sent.borrow_mut().push(message.clone()));
    }
}

struct Running {
    actor: String,
    script: WasmScript,
    started: bool,
}

/// One game system open for the scene.
struct System {
    id: String,
    owner: String,
    script: WasmScript,
    started: bool,
    /// Already told it asked to change itself, so the log says it once.
    warned: bool,
}

#[derive(Default)]
pub(crate) struct Scripts {
    systems: Vec<System>,
    running: Vec<Running>,
    /// Run-log lines for the page.
    pub log: Vec<String>,
}

impl Scripts {
    /// Opens every script the scene's actors carry. `files` are the game's
    /// Library files by served path, as plugins read them.
    pub(crate) fn open(project: &Project, files: &BTreeMap<String, Vec<u8>>) -> Scripts {
        blockloom_script_host::set_messenger(sent);
        blockloom_script_host::clear_script_data();
        let mut scripts = Scripts::default();
        scripts.open_systems(project, files);
        for actor in &project.actors {
            scripts.add(project, &actor.id, files);
        }
        scripts
    }

    /// Opens the scripts of one actor, as when a clone of a scripted actor
    /// starts. Each starts fresh on the next step.
    pub(crate) fn add(&mut self, project: &Project, id: &str, files: &BTreeMap<String, Vec<u8>>) {
        let Some(actor) = project.actor(id) else {
            return;
        };
        for path in actor.components.scripts() {
            if self.running.len() == MAX_RUNNING {
                self.log
                    .push(format!("Only {MAX_RUNNING} scripts run at once in Loom."));
                return;
            }
            let name = name_of_file(project, path);
            let Some(bytes) = files.get(&format!("assets/{path}")) else {
                self.log.push(format!(
                    "{}'s script {name} isn't in this game.",
                    actor.name
                ));
                continue;
            };
            match WasmScript::load_bytes(bytes, &name) {
                Ok(script) => self.running.push(Running {
                    actor: actor.id.clone(),
                    script,
                    started: false,
                }),
                Err(error) => self.log.push(error),
            }
        }
    }

    /// Closes a deleted actor's scripts. Each gets its `destroy` call first,
    /// and only its speech and errors count, since the actor is gone.
    pub(crate) fn remove(&mut self, vm: &Vm, id: &str, out: &mut Vec<Effect>) {
        if !self.running.iter().any(|entry| entry.actor == id) {
            return;
        }
        let mut asked = Asked::default();
        blockloom_script_host::with_script_stores(
            &vm.variable_store(),
            &vm.list_store(),
            &vm.dict_store(),
            || {
                for entry in self.running.iter().filter(|entry| entry.actor == id) {
                    entry.script.destroy(id, &mut asked);
                }
            },
        );
        self.running.retain(|entry| entry.actor != id);
        SENT.with(|sent| self.log.append(&mut sent.borrow_mut()));
        for effect in asked.effects {
            match effect {
                Effect::Error { message, .. } => self.log.push(message),
                effect @ Effect::Say { .. } => out.push(effect),
                _ => {}
            }
        }
    }

    /// Opens the active scene's systems, each by the Library file the
    /// export named in its place.
    fn open_systems(&mut self, project: &Project, files: &BTreeMap<String, Vec<u8>>) {
        // Loom checked the list when the game was published, and the paths
        // here are Library ids rather than files under assets/scripts.
        for system in blockloom_core::systems::for_scene(project, &project.active_scene) {
            let name = name_of_file(project, &system.path);
            let Some(bytes) = files.get(&format!("assets/{}", system.path)) else {
                self.log.push(format!(
                    "System \"{}\" isn't in this game.",
                    system.id
                ));
                continue;
            };
            match WasmScript::load_bytes(bytes, &name) {
                Ok(script) => self.systems.push(System {
                    id: system.id.clone(),
                    owner: system.owner(),
                    script,
                    started: false,
                    warned: false,
                }),
                Err(error) => self
                    .log
                    .push(format!("System \"{}\" couldn't load: {error}", system.id)),
            }
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.running.is_empty() && self.systems.is_empty()
    }

    /// Runs one step of every script and turns what they asked for into
    /// effects for `out`. `heard` is what the VM queued for this tick and
    /// `names` each actor's name by id.
    pub(crate) fn step(
        &mut self,
        names: &HashMap<String, String>,
        vm: &mut Vm,
        heard: &[Event],
        dt: f32,
        out: &mut Vec<Effect>,
    ) {
        if self.is_empty() {
            return;
        }
        let paused = vm.is_paused();
        let name_of = |id: &str| names.get(id).cloned().unwrap_or_default();
        let mut asked = Asked::default();
        if !paused && !self.systems.is_empty() {
            self.step_systems(vm, heard, name_of, dt, &mut asked);
        }
        let heard: Vec<(Option<String>, ScriptEvent)> = heard
            .iter()
            .flat_map(|event| {
                let touch = ScriptEvent::contact_of(event, name_of).map(|(to, e)| (Some(to), e));
                ScriptEvent::of(event, name_of).into_iter().chain(touch)
            })
            .collect();
        let running = &mut self.running;
        blockloom_script_host::with_script_stores(
            &vm.variable_store(),
            &vm.list_store(),
            &vm.dict_store(),
            || {
                for entry in running.iter_mut() {
                    let (actor, script) = (entry.actor.as_str(), &entry.script);
                    if !entry.started && !paused {
                        script.start(actor, &mut asked);
                        entry.started = true;
                    }
                    for (to, event) in &heard {
                        if to.as_deref().is_none_or(|to| to == actor) {
                            script.event(actor, &mut asked, event);
                        }
                    }
                    if !paused {
                        script.tick(actor, &mut asked, dt);
                        script.frame(actor, &mut asked, dt);
                    }
                    script.ui(actor, &mut asked, dt);
                }
            },
        );
        self.running.retain(|entry| !entry.script.is_stopped());
        SENT.with(|sent| self.log.append(&mut sent.borrow_mut()));
        for message in asked.messages.drain(..) {
            vm.fire(Event::Message(message));
        }
        // Making and deleting actors is the VM's to do, as on desktop, so
        // their strands start and stop; the player then adds or drops them.
        for (actor, wanted) in asked.clones.drain(..) {
            match vm.clone_actor(&actor, &wanted) {
                Some((clone, of)) => out.push(Effect::CreateClone { actor, clone, of }),
                None => self
                    .log
                    .push(format!("There's no actor named \"{wanted}\" to clone.")),
            }
        }
        for (actor, name, position) in asked.created.drain(..) {
            let id = vm.create_actor(&name);
            out.push(Effect::CreateActor {
                actor,
                id,
                name,
                position,
            });
        }
        for (actor, wanted) in asked.deleted.drain(..) {
            match vm.delete_actor(&actor, &wanted) {
                Some(gone) => out.push(Effect::DeleteActor { actor: gone }),
                None => self
                    .log
                    .push(format!("There's no actor named \"{wanted}\" to delete.")),
            }
        }
        for effect in asked.effects {
            match effect {
                Effect::Error { message, .. } => self.log.push(message),
                effect => out.push(effect),
            }
        }
    }
}


impl Scripts {
    /// One step of every open system. Each call keeps its asks apart, so a
    /// trap drops them whole with its store writes.
    fn step_systems(
        &mut self,
        vm: &Vm,
        heard: &[Event],
        name_of: impl Fn(&str) -> String,
        dt: f32,
        merged: &mut Asked,
    ) {
        // Broadcast-shaped events only: a contact belongs to the actors touching.
        let heard: Vec<ScriptEvent> = heard
            .iter()
            .filter_map(|event| ScriptEvent::of(event, &name_of))
            .filter(|(to, _)| to.is_none())
            .map(|(_, event)| event)
            .collect();
        let (variables, lists, dicts) = (vm.variable_store(), vm.list_store(), vm.dict_store());
        let mut outcomes = Vec::with_capacity(self.systems.len());
        blockloom_script_host::with_script_stores(&variables, &lists, &dicts, || {
            for system in &self.systems {
                let mut asked = Asked::default();
                variables.begin_undo();
                lists.begin_undo();
                dicts.begin_undo();
                let script = &system.script;
                if !system.started {
                    script.start(&system.owner, &mut asked);
                }
                for event in &heard {
                    if script.is_stopped() {
                        break;
                    }
                    script.event(&system.owner, &mut asked, event);
                }
                if !script.is_stopped() {
                    script.tick(&system.owner, &mut asked, dt);
                }
                let trapped = script.is_stopped();
                variables.finish_undo(trapped);
                lists.finish_undo(trapped);
                dicts.finish_undo(trapped);
                outcomes.push(asked);
            }
        });
        for (system, asked) in self.systems.iter_mut().zip(outcomes) {
            system.started = true;
            settle(system, asked, merged);
        }
        self.systems.retain(|system| !system.script.is_stopped());
    }
}

/// Keeps what one system asked for this step, or only its diagnostic if it
/// trapped, and refuses anything aimed at the system itself.
fn settle(system: &mut System, mut asked: Asked, merged: &mut Asked) {
    if system.script.is_stopped() {
        let reason = asked
            .effects
            .iter()
            .rev()
            .find_map(|effect| match effect {
                Effect::Error { message, .. } => Some(message.clone()),
                _ => None,
            })
            .unwrap_or_else(|| "it stopped".to_string());
        merged.effects.push(Effect::Error {
            actor: String::new(),
            message: format!("System \"{}\" stopped: {reason}", system.id),
        });
        return;
    }
    let owner = system.owner.as_str();
    let mut refused = false;
    asked.effects.retain_mut(|effect| match effect {
        Effect::Error { actor, message } => {
            *message = format!("System \"{}\": {message}", system.id);
            actor.clear();
            true
        }
        Effect::SwitchScene { .. } => true,
        _ => {
            let mine = effect_actor(effect).as_deref() == Some(owner);
            refused |= mine;
            !mine
        }
    });
    asked.clones.retain(|(_, wanted)| {
        let mine = means_self(wanted);
        refused |= mine;
        !mine
    });
    asked.deleted.retain(|(_, wanted)| {
        let mine = means_self(wanted);
        refused |= mine;
        !mine
    });
    if refused && !system.warned {
        system.warned = true;
        merged.effects.push(Effect::Error {
            actor: String::new(),
            message: format!(
                "System \"{}\" asked to change itself, but a system has no actor: name the actor it should change",
                system.id
            ),
        });
    }
    merged.effects.append(&mut asked.effects);
    merged.messages.append(&mut asked.messages);
    merged.clones.append(&mut asked.clones);
    merged.created.append(&mut asked.created);
    merged.deleted.append(&mut asked.deleted);
}

/// Who an effect acts on, when it names one.
fn effect_actor(effect: &Effect) -> Option<String> {
    let value = serde_json::to_value(effect).ok()?;
    value.get("actor")?.as_str().map(str::to_string)
}

/// Whether a clone or delete request names the caller. A system has no self
/// to copy or remove.
fn means_self(wanted: &str) -> bool {
    let wanted = wanted.trim();
    wanted.is_empty() || wanted.eq_ignore_ascii_case("myself") || wanted.eq_ignore_ascii_case("me")
}

/// The name a script's file had in the project, for its errors.
fn name_of_file(project: &Project, id: &str) -> String {
    project
        .plugin_resources
        .iter()
        .find(|r| r.type_id == "Library")
        .and_then(|r| r.payload[id]["name"].as_str())
        .unwrap_or(id)
        .to_string()
}
