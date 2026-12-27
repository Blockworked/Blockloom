//! Bring a guest's local scene up to the last complete host snapshot.
use super::{Effect, Engine};
use blockloom_core::physics::controller::{self, ControllerProperty};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// The bit order belongs to the LAN schema. Scripts and custom data stay local.
const PARTS: &[&str] = &[
    "Render",
    "Look",
    "Material",
    "Light",
    "Animation",
    "Sprite",
    "Emitter",
    "Trail",
    "Camera",
    "Parent",
    "Body",
    "Joint",
];

pub(crate) fn parts(engine: &Engine, actor: &str) -> u16 {
    let Some(attached) = engine.attached.get(actor) else {
        return 0;
    };
    PARTS.iter().enumerate().fold(0, |mask, (bit, name)| {
        mask | (u16::from(attached.contains(*name)) << bit)
    })
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Presentation {
    name: String,
    created: bool,
    parent: Option<String>,
    speech: Option<String>,
    controller: Option<bool>,
    parts: u16,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Actor {
    id: String,
    template: String,
    position: [f32; 3],
    live: Presentation,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Roster {
    pub scene: String,
    actors: Vec<Actor>,
}

impl Roster {
    #[cfg(all(feature = "multiplayer", not(target_arch = "wasm32")))]
    pub(crate) fn read(state: &blockloom_net::game::Snapshot) -> Result<Self, serde_json::Error> {
        let mut actors = Vec::with_capacity(state.actors.len());
        for a in state.actors.values() {
            let live = serde_json::from_slice(&a.appearance)?;
            actors.push(Actor {
                id: a.id.clone(),
                template: a.template.clone(),
                position: [a.pose[0], a.pose[1], a.pose[2]],
                live,
            });
        }
        Ok(Self {
            scene: state.scene.clone(),
            actors,
        })
    }

    pub(super) fn catch_up(&self, engine: &mut Engine, effects: &mut Vec<Effect>) {
        if self.scene != engine.project.active_scene().name {
            return;
        }
        let present: HashSet<_> = self.actors.iter().map(|a| a.id.as_str()).collect();
        let mut pending = HashSet::new();
        for effect in effects.iter() {
            match effect {
                Effect::CreateClone { clone: id, .. }
                | Effect::CreateActor { id, .. }
                | Effect::DeleteActor { actor: id }
                | Effect::SetParent { actor: id, .. }
                | Effect::AttachComponent { actor: id, .. }
                | Effect::DetachComponent { actor: id, .. } => {
                    pending.insert(id.as_str());
                }
                _ => {}
            }
        }
        let mut repairs = Vec::new();
        for actor in &self.actors {
            let id = &actor.id;
            let live = &actor.live;
            if pending.contains(id.as_str()) {
                continue;
            }
            if !engine.entities.contains_key(id) {
                if id != &actor.template && engine.actor(&actor.template).is_some() {
                    repairs.push(Effect::CreateClone {
                        actor: actor.template.clone(),
                        clone: id.clone(),
                        of: actor.template.clone(),
                    });
                } else if live.created && id == &actor.template && engine.actor(id).is_none() {
                    repairs.push(Effect::CreateActor {
                        actor: id.clone(),
                        id: id.clone(),
                        name: live.name.clone(),
                        position: actor.position,
                    });
                }
                // Parent and component changes wait until both entities exist.
                continue;
            }
            if engine.speech.get(id) != live.speech.as_ref() {
                engine.note_say(id, live.speech.as_deref().unwrap_or_default());
            }
            // Prediction must also ignore the disabled capsule of an empty seat.
            if let Some(enabled) = live.controller
                && controller::spec_of(id).is_some_and(|s| s.enabled != enabled)
            {
                let _ = controller::set_property(
                    id,
                    ControllerProperty::Enabled,
                    if enabled { 1. } else { 0. },
                    engine.project.world.mode,
                );
            }
            let changed = parts(engine, id) ^ live.parts;
            if changed != 0 {
                for (bit, &name) in PARTS.iter().enumerate() {
                    if changed & (1 << bit) != 0 {
                        repairs.push(if live.parts & (1 << bit) != 0 {
                            Effect::AttachComponent {
                                actor: id.clone(),
                                component: name.to_owned(),
                            }
                        } else {
                            Effect::DetachComponent {
                                actor: id.clone(),
                                component: name.to_owned(),
                            }
                        });
                    }
                }
            }
            if engine.parents.get(id) != live.parent.as_ref()
                && live
                    .parent
                    .as_ref()
                    .is_none_or(|p| present.contains(p.as_str()) && engine.entities.contains_key(p))
            {
                repairs.push(Effect::SetParent {
                    actor: id.clone(),
                    parent: live.parent.clone().unwrap_or_default(),
                });
            }
        }
        let mut gone: Vec<_> = engine
            .entities
            .keys()
            .filter(|id| !present.contains(id.as_str()) && !pending.contains(id.as_str()))
            .collect();
        gone.sort_unstable();
        repairs.extend(
            gone.into_iter()
                .map(|id| Effect::DeleteActor { actor: id.clone() }),
        );
        effects.extend(repairs);
    }
}
