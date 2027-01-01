//! Bring a guest's local scene up to the last complete host snapshot.
use super::{Effect, Engine};
use bevy::color::{ColorToPacked, Srgba};
use bevy::prelude::{Component, Entity};
use blockloom_core::physics::controller::{self, ControllerProperty};
use blockloom_core::physics::spec::ColliderShape;
use blockloom_core::scene::{Placement, Visual};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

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

/// Headless worlds have no materials. Keep just the last color on the entity.
#[derive(Component, Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[component(storage = "SparseSet")]
pub(crate) struct LiveColor([u8; 4]);

impl LiveColor {
    pub(crate) fn parse(color: &str) -> Self {
        Self(crate::world::parse_color(color).to_srgba().to_u8_array())
    }

    pub(crate) fn rgba(self) -> Srgba {
        Srgba::from_u8_array(self.0)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Presentation {
    name: String,
    created: bool,
    /// The host put it together by itself: this is the solid it is, and
    /// `visual` is all of its look.
    #[serde(default)]
    arrived: Option<ColliderShape>,
    #[serde(default)]
    visual: Option<Visual>,
    parent: Option<String>,
    speech: Option<String>,
    tint: Option<LiveColor>,
    controller: Option<bool>,
    parts: u16,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Actor {
    id: String,
    template: String,
    position: [f32; 3],
    #[serde(default)]
    placement: Placement,
    live: Presentation,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Roster {
    pub scene: String,
    actors: Vec<Actor>,
    #[serde(default)]
    newer: HashMap<String, Changes>,
}

fn structural_change(effect: &Effect) -> Option<&str> {
    match effect {
        Effect::CreateClone { clone: id, .. }
        | Effect::CreateActor { id, .. }
        | Effect::DeleteActor { actor: id }
        | Effect::SetParent { actor: id, .. }
        | Effect::AttachComponent { actor: id, .. }
        | Effect::DetachComponent { actor: id, .. } => Some(id),
        Effect::Arrive { made } => Some(&made.id),
        _ => None,
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Changes {
    structure: u64,
    speech: u64,
    #[serde(default)]
    tint: u64,
}

/// Reliable effects can overtake a snapshot waiting for acknowledgement.
#[cfg(all(feature = "multiplayer", not(target_arch = "wasm32")))]
#[derive(Default)]
pub(crate) struct RecentEffects {
    actors: HashMap<String, Changes>,
    wait_until: u64,
}

#[cfg(all(feature = "multiplayer", not(target_arch = "wasm32")))]
impl RecentEffects {
    pub(crate) fn remember(&mut self, tick: u64, effects: &[Effect]) {
        for effect in effects {
            let id = match effect {
                Effect::Say { actor, .. } | Effect::SetColor { actor, .. } => actor.as_str(),
                _ => match structural_change(effect) {
                    Some(id) => id,
                    None => continue,
                },
            };
            // Bound history even if the host keeps creating and deleting actors.
            if id.len() > 256
                || (self.actors.len() >= 2 * blockloom_net::game::MAX_ACTORS
                    && !self.actors.contains_key(id))
            {
                self.wait_until = self.wait_until.max(tick);
                continue;
            }
            let changes = self.actors.entry(id.to_owned()).or_default();
            let last = match effect {
                Effect::Say { .. } => &mut changes.speech,
                Effect::SetColor { .. } => &mut changes.tint,
                _ => &mut changes.structure,
            };
            *last = (*last).max(tick);
        }
    }

    pub(crate) fn read(
        &mut self,
        state: &blockloom_net::game::Snapshot,
    ) -> Result<Option<Roster>, serde_json::Error> {
        use bevy::prelude::{Quat, Transform, Vec3};
        self.actors.retain(|_, c| {
            if c.speech <= state.tick {
                c.speech = 0;
            }
            if c.structure <= state.tick {
                c.structure = 0;
            }
            if c.tint <= state.tick {
                c.tint = 0;
            }
            c.speech != 0 || c.structure != 0 || c.tint != 0
        });
        if state.tick < self.wait_until {
            return Ok(None);
        }
        let mut actors = Vec::with_capacity(state.actors.len());
        for a in state.actors.values() {
            let live = serde_json::from_slice(&a.appearance)?;
            let stands = Transform {
                translation: Vec3::from_slice(&a.pose[..3]),
                rotation: Quat::from_slice(&a.pose[3..7]),
                scale: Vec3::from_slice(&a.pose[7..10]),
            };
            actors.push(Actor {
                id: a.id.clone(),
                template: a.template.clone(),
                position: [a.pose[0], a.pose[1], a.pose[2]],
                placement: crate::world::placement_of(&stands, [1.0; 3]),
                live,
            });
        }
        Ok(Some(Roster {
            scene: state.scene.clone(),
            actors,
            newer: self.actors.clone(),
        }))
    }
}

impl Roster {
    pub(super) fn catch_up(
        &self,
        engine: &mut Engine,
        effects: &mut Vec<Effect>,
        color_of: impl Fn(Entity) -> Option<LiveColor>,
    ) {
        if self.scene != engine.project.active_scene().name {
            return;
        }
        let present: HashSet<_> = self.actors.iter().map(|a| a.id.as_str()).collect();
        let colors: HashMap<_, _> = effects
            .iter()
            .filter_map(|effect| match effect {
                Effect::SetColor { actor, color } => {
                    Some((actor.as_str(), LiveColor::parse(color)))
                }
                _ => None,
            })
            .collect();
        let mut pending: HashSet<_> = effects.iter().filter_map(structural_change).collect();
        pending.extend(
            self.newer
                .iter()
                .filter(|(_, c)| c.structure != 0)
                .map(|(id, _)| id.as_str()),
        );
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
                } else if let Some(solid) = &live.arrived
                    && engine.actor(id).is_none()
                {
                    let look = live.visual.clone().unwrap_or(Visual::Sphere {
                        color: "#888888".into(),
                        radius: 0.05,
                    });
                    repairs.push(Effect::Arrive {
                        made: crate::living::bodies::shown_to_others(
                            id,
                            &live.name,
                            look,
                            solid.clone(),
                            actor.placement,
                        )
                        .into(),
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
            if self.newer.get(id).is_none_or(|c| c.speech == 0)
                && engine.speech.get(id) != live.speech.as_ref()
            {
                engine.note_say(id, live.speech.as_deref().unwrap_or_default());
            }
            if let Some(tint) = live.tint
                && self.newer.get(id).is_none_or(|c| c.tint == 0)
                && colors
                    .get(id.as_str())
                    .copied()
                    .or_else(|| color_of(engine.entities[id]))
                    != Some(tint)
            {
                repairs.push(Effect::SetColor {
                    actor: id.clone(),
                    color: tint.rgba().to_hex(),
                });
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

#[cfg(all(test, feature = "multiplayer", not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use blockloom_core::physics::spec::Axis;
    use blockloom_net::game::{ActorState, Snapshot};

    /// An older or newer peer reads these bytes too. When this has to change, raise the LAN
    /// schema with it: that is all that keeps the two apart.
    #[test]
    fn what_a_guest_is_told_changes_only_with_the_lan_schema() {
        let told = Presentation {
            name: "Leg".into(),
            created: false,
            arrived: Some(ColliderShape::Sphere { radius: 0.5 }),
            visual: None,
            parent: None,
            speech: None,
            tint: None,
            controller: None,
            parts: 0,
        };
        let told = serde_json::to_string(&told).unwrap();
        assert_eq!(
            (blockloom_net::game::SCHEMA, told.as_str()),
            (
                16,
                r#"{"name":"Leg","created":false,"arrived":{"kind":"Sphere","radius":0.5},"visual":null,"parent":null,"speech":null,"tint":null,"controller":null,"parts":0}"#
            )
        );
    }

    #[test]
    fn color_repairs_wait_for_newer_writes_and_skip_unchanged_materials() {
        let (_sender, receiver) = std::sync::mpsc::channel();
        let mut engine = Engine::new(receiver, blockloom_core::scene::Mode::ThreeD);
        engine.entities.insert("floor".into(), Entity::PLACEHOLDER);
        let mut state = Snapshot {
            scene: engine.project.active_scene().name.clone(),
            tick: 6,
            ..Default::default()
        };
        state.actors.insert(
            "floor".into(),
            ActorState {
                id: "floor".into(),
                template: "floor".into(),
                pose: [0.; 16],
                visible: true,
                reset_tick: 0,
                appearance: serde_json::to_vec(&serde_json::json!({
                    "name": "Floor", "created": false, "parts": 0, "tint": [1, 200, 30, 127]
                }))
                .unwrap(),
            },
        );
        let mut recent = RecentEffects::default();
        recent.remember(
            7,
            &[Effect::SetColor {
                actor: "floor".into(),
                color: "#0011FF".into(),
            }],
        );
        let mut repairs = Vec::new();
        recent
            .read(&state)
            .unwrap()
            .unwrap()
            .catch_up(&mut engine, &mut repairs, |_| None);
        assert!(
            repairs.is_empty(),
            "a delayed snapshot cannot rewind a newer color"
        );
        state.tick = 8;
        let ready = recent.read(&state).unwrap().unwrap();
        ready.catch_up(&mut engine, &mut repairs, |_| None);
        assert!(
            matches!(repairs.as_slice(), [Effect::SetColor { actor, color }] if actor == "floor" && color == "#01C81E7F")
        );
        ready.catch_up(&mut engine, &mut repairs, |_| None);
        assert_eq!(repairs.len(), 1, "a matching write is already queued");
        repairs.clear();
        ready.catch_up(&mut engine, &mut repairs, |_| {
            Some(LiveColor::parse("#01c81e7f"))
        });
        assert!(
            repairs.is_empty(),
            "unchanged actors must keep their material"
        );
    }

    #[test]
    fn a_late_snapshot_respects_newer_speech_and_does_not_delete_new_actors() {
        let (_sender, receiver) = std::sync::mpsc::channel();
        let mut engine = Engine::new(receiver, blockloom_core::scene::Mode::TwoD);
        let mut state = Snapshot {
            scene: engine.project.active_scene().name.clone(),
            tick: 12,
            ..Default::default()
        };
        for id in ["Lobby", "Guide"] {
            engine.entities.insert(id.into(), Entity::PLACEHOLDER);
            state.actors.insert(
                id.into(),
                ActorState {
                    id: id.into(),
                    template: id.into(),
                    pose: [0.; 16],
                    visible: true,
                    reset_tick: 0,
                    appearance: serde_json::to_vec(&Presentation {
                        name: id.into(),
                        created: false,
                        arrived: None,
                        visual: None,
                        parent: None,
                        speech: Some("Ready".into()),
                        tint: None,
                        controller: None,
                        parts: 0,
                    })
                    .unwrap(),
                },
            );
        }
        let mut recent = RecentEffects::default();
        engine.note_say("Lobby", "Playing");
        engine.entities.insert("Coin".into(), Entity::PLACEHOLDER);
        recent.remember(
            14,
            &[
                Effect::Say {
                    actor: "Lobby".into(),
                    text: "Playing".into(),
                },
                Effect::CreateClone {
                    actor: "Guide".into(),
                    of: "Guide".into(),
                    clone: "Coin".into(),
                },
            ],
        );
        let mut repairs = Vec::new();
        for tick in [12, 13] {
            state.tick = tick;
            recent
                .read(&state)
                .unwrap()
                .unwrap()
                .catch_up(&mut engine, &mut repairs, |_| None);
            assert_eq!(engine.speech["Lobby"], "Playing");
            assert_eq!(engine.speech["Guide"], "Ready");
            assert!(repairs.is_empty());
        }
        state.tick = 15;
        recent
            .read(&state)
            .unwrap()
            .unwrap()
            .catch_up(&mut engine, &mut repairs, |_| None);
        assert_eq!(engine.speech["Lobby"], "Ready");
        assert!(matches!(repairs.as_slice(), [Effect::DeleteActor { actor }] if actor == "Coin"));
        assert!(recent.actors.is_empty());
    }

    #[test]
    fn a_late_guest_is_brought_what_the_host_put_together() {
        let (_sender, receiver) = std::sync::mpsc::channel();
        let mut engine = Engine::new(receiver, blockloom_core::scene::Mode::ThreeD);
        let mut state = Snapshot {
            scene: engine.project.active_scene().name.clone(),
            tick: 3,
            ..Default::default()
        };
        let mut pose = [0.; 16];
        (pose[0], pose[1], pose[6]) = (2., 1., 1.);
        pose[7..10].fill(1.);
        let worn = Visual::Model {
            path: "leg.glb".into(),
            tint: "#ffffff".into(),
            scale: [1.0; 3],
            animation: String::new(),
        };
        state.actors.insert(
            "leg".into(),
            ActorState {
                id: "leg".into(),
                template: "leg".into(),
                pose,
                visible: true,
                reset_tick: 0,
                appearance: serde_json::to_vec(&serde_json::json!({
                    "name": "Moss Leg", "created": true, "parts": 0,
                    "arrived": ColliderShape::Capsule { radius: 0.05, height: 0.3, axis: Axis::Y },
                    // It bumps by its solid also when it looks like nothing solid.
                    "visual": worn,
                }))
                .unwrap(),
            },
        );
        let mut repairs = Vec::new();
        let roster = RecentEffects::default().read(&state).unwrap().unwrap();
        roster.catch_up(&mut engine, &mut repairs, |_| None);
        let [Effect::Arrive { made }] = repairs.as_slice() else {
            panic!("{repairs:?}")
        };
        assert_eq!((made.id.as_str(), made.name.as_str()), ("leg", "Moss Leg"));
        assert_eq!(made.placement().position, [2., 1., 0.]);
        assert_eq!(made.visual(), Some(&worn));
        let shapes: Vec<_> = made
            .components
            .colliders()
            .filter_map(|c| c.shape())
            .collect();
        assert_eq!(
            shapes,
            [&ColliderShape::Capsule {
                radius: 0.05,
                height: 0.3,
                axis: Axis::Y
            }]
        );
    }
}
