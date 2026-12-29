//! Decorative output belongs only to the drawing world. No VM, script or physics sink.

use crate::engine::Engine;
use bevy::prelude::*;
use blockloom_core::simulation::{Fallback, Frame, Graph, Plan, Shape, State};
use std::sync::{Arc, Mutex};

#[cfg(all(
    feature = "plugins",
    not(any(target_arch = "wasm32", target_os = "android"))
))]
mod device;
mod outlet;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Ticket {
    epoch: u64,
    revision: String,
    step: u64,
}

#[cfg_attr(
    any(
        not(feature = "plugins"),
        target_arch = "wasm32",
        target_os = "android"
    ),
    allow(dead_code)
)]
struct Request {
    ticket: Ticket,
    plan: Plan,
    state: State,
}

struct Reply {
    ticket: Ticket,
    result: Result<Vec<Vec<u32>>, String>,
}

#[derive(Default)]
struct Mailbox {
    enabled: bool,
    active: Option<Ticket>,
    request: Option<Request>,
    reply: Option<Reply>,
}

impl Mailbox {
    fn start(&mut self, ticket: Ticket, plan: &Plan, state: &State) {
        self.enabled = true;
        self.reply = None;
        self.active = Some(ticket.clone());
        self.request = Some(Request {
            ticket,
            plan: plan.clone(),
            state: state.clone(),
        });
    }

    #[cfg(any(
        test,
        all(
            feature = "plugins",
            not(any(target_arch = "wasm32", target_os = "android"))
        )
    ))]
    fn device_changed(&mut self) {
        // A queued request has no device yet. Invalidate even a mapped, unread result.
        if self.request.is_none()
            && let Some(ticket) = self.active.clone()
        {
            self.reply = Some(Reply {
                ticket,
                result: Err("The GPU changed: restart to use the new device".into()),
            });
        }
    }

    #[cfg(any(
        test,
        all(
            feature = "plugins",
            not(any(target_arch = "wasm32", target_os = "android"))
        )
    ))]
    fn finish(&mut self, reply: Reply) {
        if self.active.as_ref() == Some(&reply.ticket) && self.reply.is_none() {
            self.reply = Some(reply);
        }
    }

    fn take(&mut self, current: &Ticket) -> Option<Reply> {
        if self.active.as_ref() != Some(current) {
            return None;
        }
        let reply = self.reply.take()?;
        self.active = None;
        Some(reply)
    }
}

#[derive(Resource, Default, Clone)]
struct Link(Arc<Mutex<Mailbox>>);

#[derive(Clone, Copy, Default)]
struct Policy {
    gpu: bool,
    cpu: bool,
}

pub(crate) fn register(app: &mut App) {
    let link = Link::default();
    let mode = std::env::var("BLOCKLOOM_SIMULATION").unwrap_or_default();
    let policy = Policy {
        gpu: matches!(mode.as_str(), "" | "gpu" | "auto") && enable_device(app, &link),
        cpu: mode != "off",
    };
    app.insert_resource(link)
        .insert_resource(Settings(policy))
        .add_systems(
            PostUpdate,
            present.before(bevy::transform::TransformSystems::Propagate),
        );
}

fn enable_device(app: &mut App, link: &Link) -> bool {
    #[cfg(all(
        feature = "plugins",
        not(any(target_arch = "wasm32", target_os = "android"))
    ))]
    if let Some(render) = app.get_sub_app_mut(bevy::render::RenderApp) {
        device::register(render, link.clone());
        return true;
    }
    let _ = (app, link);
    false
}

#[derive(Resource)]
struct Settings(Policy);

#[derive(Default)]
struct Visual {
    owner: Option<(u64, u64)>,
    recipe: Option<Graph>,
    epoch: u64,
    chain: Option<Chain>,
    outlet: Option<outlet::Outlet>,
}

struct Chain {
    plan: Plan,
    state: State,
    gpu: bool,
    cpu: bool,
    waiting: u32,
    elapsed: f32,
}

fn log(text: String) {
    crate::bridge::send(&blockloom_protocol::RuntimeMessage::Say {
        actor: String::new(),
        text: format!("Simulation {text}"),
    });
}

impl Chain {
    fn new(graph: &Graph, policy: Policy) -> Result<Option<Self>, String> {
        let gpu = graph.gpu && policy.gpu;
        let cpu = graph.fallback == Fallback::Cpu && policy.cpu;
        if !gpu && !cpu {
            log("hidden by target or project settings".into());
            return Ok(None);
        }
        let plan = graph.compile()?;
        Ok(Some(Self {
            state: plan.initial(),
            plan,
            gpu,
            cpu,
            waiting: 0,
            elapsed: 0.0,
        }))
    }

    fn ticket(&self, epoch: u64) -> Ticket {
        Ticket {
            epoch,
            revision: self.plan.revision.clone(),
            step: self.state.tick(),
        }
    }

    fn advance(&mut self, link: &Link, epoch: u64, dt: f32) -> Result<Option<Frame>, String> {
        if !self.plan.has_delay() && self.state.tick() != 0 {
            return Ok(None);
        }
        self.elapsed += dt;
        if self.waiting == 0 && self.state.tick() != 0 && self.elapsed < 1.0 / 30.0 {
            return Ok(None);
        }
        if self.waiting == 0 {
            self.elapsed = 0.0;
        }
        if self.gpu {
            let ticket = self.ticket(epoch);
            if self.waiting == 0 {
                link.0
                    .lock()
                    .unwrap()
                    .start(ticket, &self.plan, &self.state);
                self.waiting = 1;
                return Ok(None);
            }
            let reply = link.0.lock().unwrap().take(&ticket);
            let result = match reply {
                Some(reply) => reply
                    .result
                    .and_then(|words| self.plan.accept(&self.state, &words)),
                None if self.waiting < 120 => {
                    self.waiting += 1;
                    return Ok(None);
                }
                None => Err("Readback timed out: check the renderer".into()),
            };
            self.waiting = 0;
            match result {
                Ok(frame) => return Ok(Some(frame)),
                Err(reason) => {
                    *link.0.lock().unwrap() = Mailbox::default();
                    self.gpu = false;
                    if !self.cpu {
                        return Err(reason);
                    }
                    log(format!(
                        "{} switched to CPU. {reason}",
                        &self.plan.revision[..12]
                    ));
                }
            }
        }
        self.plan.reference(&self.state).map(Some)
    }
}

fn present(
    engine: NonSend<Engine>,
    settings: Res<Settings>,
    link: Res<Link>,
    time: Res<Time>,
    mut visual: Local<Visual>,
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let graph = engine
        .project
        .simulation
        .as_ref()
        .filter(|_| engine.running && !engine.rebuild);
    let owner = graph.map(|_| (engine.document, engine.scene_serial));
    let visual = &mut *visual;
    if visual.owner != owner || visual.recipe.as_ref() != graph {
        *link.0.lock().unwrap() = Mailbox::default();
        if let Some(old) = visual.outlet.take() {
            commands.entity(old.entity).try_despawn();
        }
        visual.owner = owner;
        visual.recipe = graph.cloned();
        visual.epoch = visual
            .epoch
            .checked_add(1)
            .expect("simulation generation exhausted");
        visual.chain = graph.and_then(|g| match Chain::new(g, settings.0) {
            Ok(chain) => chain,
            Err(error) => {
                log(format!("hidden. {error}"));
                None
            }
        });
    }
    let Some(chain) = &mut visual.chain else {
        return;
    };
    if engine.paused {
        return;
    }
    let age = chain.waiting;
    let frame = match chain.advance(&link, visual.epoch, time.delta_secs()) {
        Ok(Some(frame)) => frame,
        Ok(None) => return,
        Err(error) => {
            log(format!("hidden. {error}"));
            *link.0.lock().unwrap() = Mailbox::default();
            if let Some(old) = visual.outlet.take() {
                commands.entity(old.entity).try_despawn();
            }
            visual.chain = None;
            return;
        }
    };
    // Only this system advances the committed history and the image, together.
    outlet::publish(
        &mut visual.outlet,
        &mut commands,
        &mut images,
        &mut meshes,
        &mut materials,
        engine.project.world.mode.is_3d(),
        &chain.plan,
        &frame.output,
    );
    if chain.state.tick() == 0 {
        log(format!(
            "{} on {}, {} words, {} bytes of scratch",
            &chain.plan.revision[..12],
            if chain.gpu {
                format!(
                    "GPU checked against CPU after {age} frames, {} bytes read back",
                    chain.plan.budget.readback_bytes
                )
            } else if chain.plan.gpu {
                "CPU fallback".into()
            } else {
                "CPU".into()
            },
            frame.output.len(),
            chain.plan.budget.storage_bytes
        ));
    }
    chain.state = frame.next;
    if !chain.plan.has_delay() {
        *link.0.lock().unwrap() = Mailbox::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blockloom_core::simulation::Preset;

    fn policy() -> Policy {
        Policy {
            gpu: true,
            cpu: true,
        }
    }

    #[test]
    fn simulation_rejects_old_owner_predecessor_and_duplicate_publication() {
        let graph = Graph::preset(Preset::Fireflies);
        let mut chain = Chain::new(&graph, policy()).unwrap().unwrap();
        let mut mailbox = Mailbox::default();
        let key = chain.ticket(10);
        mailbox.start(key.clone(), &chain.plan, &chain.state);
        let stale = chain.ticket(9);
        mailbox.finish(Reply {
            ticket: stale,
            result: Err("old".into()),
        });
        assert!(mailbox.take(&key).is_none());
        mailbox.finish(Reply {
            ticket: key.clone(),
            result: Ok(vec![]),
        });
        mailbox.finish(Reply {
            ticket: key.clone(),
            result: Err("duplicate".into()),
        });
        chain.state = chain.plan.reference(&chain.state).unwrap().next;
        assert!(mailbox.take(&chain.ticket(10)).is_none());
        assert!(mailbox.take(&key).unwrap().result.is_ok());
        assert!(mailbox.take(&key).is_none());
    }

    #[test]
    fn simulation_device_change_cancels_unread_and_pending_results() {
        let graph = Graph::preset(Preset::Ink);
        for ready in [false, true] {
            let link = Link::default();
            let mut chain = Chain::new(&graph, policy()).unwrap().unwrap();
            let expected = chain.plan.reference(&chain.state).unwrap();
            assert!(chain.advance(&link, 1, 1.).unwrap().is_none());
            let mut mailbox = link.0.lock().unwrap();
            mailbox.device_changed();
            assert!(mailbox.reply.is_none());
            let request = mailbox.request.take().unwrap();
            let reply = || Reply {
                ticket: request.ticket.clone(),
                result: Ok(vec![expected.output.clone()]),
            };
            if ready {
                mailbox.finish(reply());
            }
            mailbox.device_changed();
            mailbox.finish(reply());
            drop(mailbox);
            assert_eq!(chain.advance(&link, 1, 1.).unwrap().unwrap(), expected);
            assert!(!chain.gpu);
            assert_eq!(chain.state.tick(), 0);
        }
    }

    #[test]
    fn simulation_falls_back_from_exact_predecessor_or_hides() {
        let mut graph = Graph::preset(Preset::Ink);
        for fallback in [Fallback::Cpu, Fallback::Hide] {
            graph.fallback = fallback;
            let link = Link::default();
            let mut chain = Chain::new(&graph, policy()).unwrap().unwrap();
            chain.state = chain.plan.reference(&chain.state).unwrap().next;
            let expected = chain.plan.reference(&chain.state).unwrap();
            assert!(chain.advance(&link, 1, 1.).unwrap().is_none());
            let mut wrong = expected.output.clone();
            wrong.rotate_left(1);
            link.0.lock().unwrap().finish(Reply {
                ticket: chain.ticket(1),
                result: Ok(vec![wrong]),
            });
            let result = chain.advance(&link, 1, 1.);
            if fallback == Fallback::Cpu {
                assert_eq!(result.unwrap().unwrap(), expected);
            } else {
                assert!(result.is_err());
            }
            assert_eq!(chain.state.tick(), 1);
            assert!(!chain.gpu);
            assert!(link.0.lock().unwrap().active.is_none());
        }
    }

    #[test]
    fn simulation_timeout_cancels_the_slot_and_ignores_late_answers() {
        let link = Link::default();
        let graph = Graph::preset(Preset::Fireflies);
        let mut chain = Chain::new(&graph, policy()).unwrap().unwrap();
        for _ in 0..120 {
            assert!(chain.advance(&link, 4, 0.1).unwrap().is_none());
        }
        let expected = chain.plan.reference(&chain.state).unwrap();
        assert_eq!(chain.advance(&link, 4, 0.1).unwrap().unwrap(), expected);
        let mut mailbox = link.0.lock().unwrap();
        mailbox.finish(Reply {
            ticket: chain.ticket(4),
            result: Ok(vec![expected.output]),
        });
        assert!(!mailbox.enabled && mailbox.request.is_none() && mailbox.reply.is_none());
    }

    #[test]
    fn simulation_cpu_permission_and_unavailable_device_are_independent() {
        let mut graph = Graph::preset(Preset::Islands);
        assert!(Chain::new(&graph, Policy::default()).unwrap().is_none());
        let cpu = Policy {
            gpu: false,
            cpu: true,
        };
        let mut chain = Chain::new(&graph, cpu).unwrap().unwrap();
        let link = Link::default();
        let frame = chain.advance(&link, 1, 0.).unwrap().unwrap();
        assert_eq!(chain.plan.reference(&chain.state).unwrap(), frame);
        chain.state = frame.next;
        assert!(chain.advance(&link, 1, 1.).unwrap().is_none());
        assert!(link.0.lock().unwrap().request.is_none());
        graph.fallback = Fallback::Hide;
        assert!(Chain::new(&graph, cpu).unwrap().is_none());
        graph.gpu = false;
        assert!(Chain::new(&graph, policy()).unwrap().is_none());
    }
}
