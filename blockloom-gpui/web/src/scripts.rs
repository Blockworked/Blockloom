//! Actor `Script` components in the browser player. The export carries each
//! script's core wasm build as a Library file and names it in the component;
//! here every scripted actor gets its own instance in the shared script
//! host's sandbox, which is the same one desktop Play falls back to, so a
//! script reads the frame snapshot blocks read and asks for the same effects.
//!
//! A step runs `start` once, then the events the VM queued since the last
//! step, then `tick` and `frame` while unpaused, and `ui` always, so a
//! script's menu still answers while the game is paused.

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

#[derive(Default)]
pub(crate) struct Scripts {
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
        for actor in &project.actors {
            for path in actor.components.scripts() {
                if scripts.running.len() == MAX_RUNNING {
                    scripts
                        .log
                        .push(format!("Only {MAX_RUNNING} scripts run at once in Loom."));
                    return scripts;
                }
                let name = name_of_file(project, path);
                let Some(bytes) = files.get(&format!("assets/{path}")) else {
                    scripts.log.push(format!(
                        "{}'s script {name} isn't in this game.",
                        actor.name
                    ));
                    continue;
                };
                match WasmScript::load_bytes(bytes, &name) {
                    Ok(script) => scripts.running.push(Running {
                        actor: actor.id.clone(),
                        script,
                        started: false,
                    }),
                    Err(error) => scripts.log.push(error),
                }
            }
        }
        scripts
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.running.is_empty()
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
        if self.running.is_empty() {
            return;
        }
        let paused = vm.is_paused();
        let name_of = |id: &str| names.get(id).cloned().unwrap_or_default();
        let heard: Vec<(Option<String>, ScriptEvent)> = heard
            .iter()
            .flat_map(|event| {
                let touch = ScriptEvent::contact_of(event, name_of).map(|(to, e)| (Some(to), e));
                ScriptEvent::of(event, name_of).into_iter().chain(touch)
            })
            .collect();
        let mut asked = Asked::default();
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
        if !asked.clones.is_empty() || !asked.created.is_empty() || !asked.deleted.is_empty() {
            self.log
                .push("Loom can't make or delete actors from a script yet.".to_string());
        }
        for effect in asked.effects {
            match effect {
                Effect::Error { message, .. } => self.log.push(message),
                effect => out.push(effect),
            }
        }
    }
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
