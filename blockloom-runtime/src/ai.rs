//! Behavior tree decisions, evaluated once per fixed simulation step.

use bevy::prelude::*;
use blockloom_core::ai::{BehaviorNode, BrainSpec};
use blockloom_core::audibility::{Audibility, Route, hear_in_world};
use blockloom_core::physics::query::{self, QueryFilter, QueryRequest, TriggerPolicy};
use blockloom_core::scene::Mode;
use blockloom_core::soundscape::Occlusion;
use blockloom_core::vm::Effect;
use std::cell::OnceCell;

use crate::engine::{ActorId, Dimension, Engine, PendingEffects};
use crate::world::forward_of;

struct Decision<'a> {
    actor: &'a str,
    target_id: Option<&'a str>,
    from: Vec3,
    to: Option<Vec3>,
    facing: Vec3,
    brain: &'a BrainSpec,
    mode: Mode,
    /// The project's occlusion rules, so hearing matches what players hear.
    occlusion: &'a Occlusion,
    /// Asked once per decision, however many nodes read it.
    heard: OnceCell<Option<Audibility>>,
}

impl Decision<'_> {
    fn delta(&self) -> Option<Vec3> {
        let mut delta = self.to? - self.from;
        if self.mode == Mode::TwoD {
            delta.z = 0.0;
        } else {
            delta.y = 0.0;
        }
        Some(delta)
    }

    fn visible(&self) -> bool {
        let Some(delta) = self.delta() else {
            return false;
        };
        let distance = delta.length();
        if distance > self.brain.sight.max(0.0) {
            return false;
        }
        if distance > 1e-4 && self.brain.fov < 360.0 {
            let facing = if self.mode == Mode::TwoD {
                Vec3::new(self.facing.x, self.facing.y, 0.0)
            } else {
                Vec3::new(self.facing.x, 0.0, self.facing.z)
            };
            if facing.length_squared() > 1e-6
                && facing.angle_between(delta).to_degrees() > self.brain.fov.max(0.0) * 0.5
            {
                return false;
            }
        }
        let Some(to) = self.to else {
            return false;
        };
        // What stands between: the nearest solid thing along the sight line, as
        // the asker (so its own colliders and layer rules apply).
        let request = QueryRequest::Ray {
            from: self.from.to_array(),
            to: to.to_array(),
            all: false,
        };
        let filter = QueryFilter {
            triggers: TriggerPolicy::Ignore,
            ..QueryFilter::as_actor(self.actor)
        };
        let seen = query::dispatch(&request, &filter, 1);
        seen.hits
            .first()
            .is_none_or(|hit| Some(hit.actor.as_str()) == self.target_id)
    }

    /// How this actor hears a sound at the target's spot, if there is a target.
    fn heard(&self) -> Option<Audibility> {
        *self.heard.get_or_init(|| {
            let to = self.to?;
            let (source, ear) = if self.mode == Mode::TwoD {
                (to.with_z(0.0), self.from.with_z(0.0))
            } else {
                (to, self.from)
            };
            Some(hear_in_world(
                source.to_array(),
                ear.to_array(),
                self.mode.is_3d(),
                self.occlusion,
            ))
        })
    }

    fn eval(&self, node: &BehaviorNode, effects: &mut Vec<Effect>, depth: usize) -> bool {
        if depth > 32 {
            return false;
        }
        match node {
            BehaviorNode::Selector { children } => {
                for child in children {
                    let start = effects.len();
                    if self.eval(child, effects, depth + 1) {
                        return true;
                    }
                    effects.truncate(start);
                }
                false
            }
            BehaviorNode::Sequence { children } => {
                let start = effects.len();
                for child in children {
                    if !self.eval(child, effects, depth + 1) {
                        effects.truncate(start);
                        return false;
                    }
                }
                true
            }
            BehaviorNode::CanSeeTarget => self.visible(),
            BehaviorNode::CanHearTarget { loudness } => self.heard().is_some_and(|heard| {
                heard.route != Route::Silent
                    && blockloom_core::sound::gain_to_user(heard.gain) as f32 >= loudness.max(0.0)
            }),
            BehaviorNode::TargetNear { distance } => self
                .delta()
                .is_some_and(|d| d.length() <= distance.max(0.0)),
            BehaviorNode::NavigateToTarget => {
                let Some(to) = self.to else {
                    return false;
                };
                effects.push(Effect::NavigateTo {
                    actor: self.actor.to_string(),
                    target: to.to_array(),
                    speed: self.brain.speed.max(0.0),
                });
                true
            }
            BehaviorNode::NavigateToSound => {
                let Some(heard) = self.heard() else {
                    return false;
                };
                let mut target = match heard.via {
                    Some(via) if heard.route == Route::Bent => via,
                    _ => self.to.unwrap_or(self.from).to_array(),
                };
                if self.mode == Mode::TwoD {
                    target[2] = self.from.z;
                }
                effects.push(Effect::NavigateTo {
                    actor: self.actor.to_string(),
                    target,
                    speed: self.brain.speed.max(0.0),
                });
                true
            }
            BehaviorNode::FleeTarget => {
                let Some(delta) = self.delta() else {
                    return false;
                };
                if delta.length_squared() < 1e-6 {
                    return false;
                }
                let to = self.from - delta.normalize() * self.brain.sight.max(1.0);
                effects.push(Effect::NavigateTo {
                    actor: self.actor.to_string(),
                    target: to.to_array(),
                    speed: self.brain.speed.max(0.0),
                });
                true
            }
            BehaviorNode::Idle => true,
        }
    }
}

pub fn tick(
    engine: NonSend<Engine>,
    dimension: Res<Dimension>,
    transforms: Query<&Transform, With<ActorId>>,
    mut effects: ResMut<PendingEffects>,
    queries: crate::queries::QueryAccess,
) {
    if !engine.running || engine.paused {
        return;
    }
    if !engine.attached.any("Brain") {
        return;
    }
    let mut ids: Vec<_> = engine.entities.keys().collect();
    ids.sort();
    queries.scope(engine.contact_ticks, || {
        for id in &ids {
            if !engine.has_component(id, "Brain") {
                continue;
            }
            let Some(brain) = engine.actor(id).and_then(|a| a.components.brain()) else {
                continue;
            };
            let Some(entity) = engine.entities.get(*id) else {
                continue;
            };
            let Ok(transform) = transforms.get(*entity) else {
                continue;
            };
            let target_id = ids
                .iter()
                .find(|candidate| {
                    candidate.as_str() != id.as_str()
                        && (candidate.as_str() == brain.target
                            || engine
                                .actor(candidate)
                                .is_some_and(|a| a.name.eq_ignore_ascii_case(&brain.target)))
                })
                .map(|s| s.as_str());
            let to = target_id
                .and_then(|id| engine.entities.get(id))
                .and_then(|e| transforms.get(*e).ok())
                .map(|t| t.translation);
            let decision = Decision {
                actor: id,
                target_id,
                from: transform.translation,
                to,
                facing: forward_of(transform, dimension.0),
                brain,
                mode: dimension.0,
                occlusion: &engine.project.world.soundscape.occlusion,
                heard: OnceCell::new(),
            };
            decision.eval(&brain.tree, &mut effects.0, 0);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use blockloom_core::physics::query::{QueryHit, QueryOutcome, QueryService};

    /// A world with one thing on the sight line, at `distance`.
    struct Along(Option<(&'static str, f32)>);

    impl QueryService for Along {
        fn run(&self, request: &QueryRequest, filter: &QueryFilter, limit: usize) -> QueryOutcome {
            // The enemy asks as itself and never for triggers.
            assert_eq!(filter.as_actor.as_deref(), Some("enemy"));
            assert_eq!(filter.triggers, TriggerPolicy::Ignore);
            assert!(matches!(request, QueryRequest::Ray { all: false, .. }));
            let hits = self
                .0
                .map(|(actor, distance)| QueryHit {
                    actor: actor.to_string(),
                    body: None,
                    collider: "c".into(),
                    subshape: 0,
                    point: [distance, 0.0, 0.0],
                    normal: [-1.0, 0.0, 0.0],
                    distance,
                    fraction: distance / 5.0,
                    started_inside: false,
                    trigger: false,
                })
                .into_iter()
                .collect();
            QueryOutcome::finish(hits, limit)
        }
    }

    fn sees(world: &Along, facing: Vec3) -> bool {
        let brain = BrainSpec {
            target: "player".to_string(),
            sight: 10.0,
            fov: 90.0,
            ..Default::default()
        };
        let decision = Decision {
            actor: "enemy",
            target_id: Some("player"),
            from: Vec3::ZERO,
            to: Some(Vec3::X * 5.0),
            facing,
            brain: &brain,
            mode: Mode::TwoD,
            occlusion: &Occlusion::default(),
            heard: OnceCell::new(),
        };
        query::with_service(world, 1, || decision.visible())
    }

    #[test]
    fn sight_respects_range_cone_and_occlusion() {
        let clear = Along(Some(("player", 5.0)));
        assert!(sees(&clear, Vec3::X));
        // Behind the enemy, outside its cone.
        assert!(!sees(&clear, -Vec3::X));
        // Something solid stands in the way.
        assert!(!sees(&Along(Some(("wall", 2.0))), Vec3::X));
        // An empty line (the target has no collider) is a clear one.
        assert!(sees(&Along(None), Vec3::X));
    }

    #[test]
    fn selector_discards_failed_branch_effects() {
        let brain = BrainSpec::default();
        let decision = Decision {
            actor: "enemy",
            target_id: None,
            from: Vec3::ZERO,
            to: None,
            facing: Vec3::X,
            brain: &brain,
            mode: Mode::TwoD,
            occlusion: &Occlusion::default(),
            heard: OnceCell::new(),
        };
        let tree = BehaviorNode::Selector {
            children: vec![
                BehaviorNode::Sequence {
                    children: vec![BehaviorNode::Idle, BehaviorNode::NavigateToTarget],
                },
                BehaviorNode::Idle,
            ],
        };
        let mut effects = Vec::new();
        assert!(decision.eval(&tree, &mut effects, 0));
        assert!(effects.is_empty());
    }

    /// A wall along x = 2 in 3D with a gap above z = 1, between the enemy at
    /// the origin and the player at x = 4.
    struct Doorway {
        open: bool,
    }

    impl QueryService for Doorway {
        fn run(&self, request: &QueryRequest, _: &QueryFilter, limit: usize) -> QueryOutcome {
            let QueryRequest::Ray { from, to, .. } = request else {
                return QueryOutcome::failed("rays only");
            };
            let (a, b) = (Vec3::from_array(*from), Vec3::from_array(*to));
            let mut hits = Vec::new();
            if (a.x < 2.0) != (b.x < 2.0) {
                let t = (2.0 - a.x) / (b.x - a.x);
                let point = a.lerp(b, t);
                if !self.open || point.z < 1.0 {
                    hits.push(QueryHit {
                        actor: "wall".into(),
                        body: None,
                        collider: "w".into(),
                        subshape: 0,
                        point: point.to_array(),
                        normal: [-(b.x - a.x).signum(), 0.0, 0.0],
                        distance: a.distance(b) * t,
                        fraction: t,
                        started_inside: false,
                        trigger: false,
                    });
                }
            }
            QueryOutcome::finish(hits, limit)
        }
    }

    #[test]
    fn hearing_follows_the_opening_and_the_loudness_bar() {
        let brain = BrainSpec {
            target: "player".to_string(),
            ..Default::default()
        };
        let occlusion = Occlusion {
            enabled: true,
            ..Occlusion::default()
        };
        let decide = |open: bool, node: BehaviorNode| {
            let decision = Decision {
                actor: "enemy",
                target_id: Some("player"),
                from: Vec3::ZERO,
                to: Some(Vec3::X * 4.0),
                facing: Vec3::X,
                brain: &brain,
                mode: Mode::ThreeD,
                occlusion: &occlusion,
                heard: OnceCell::new(),
            };
            let mut effects = Vec::new();
            let ok = query::with_service(&Doorway { open }, 1, || {
                decision.eval(&node, &mut effects, 0)
            });
            (ok, effects)
        };
        let hear = |loudness| BehaviorNode::CanHearTarget { loudness };
        // Through the wall it is muffled and quiet; round the opening, louder.
        assert!(decide(false, hear(40.0)).0);
        assert!(!decide(false, hear(60.0)).0);
        assert!(decide(true, hear(60.0)).0);
        // Walking toward the sound heads through the opening, not the wall.
        let (ok, effects) = decide(true, BehaviorNode::NavigateToSound);
        assert!(ok);
        let Some(Effect::NavigateTo { target, .. }) = effects.first() else {
            panic!("expected a NavigateTo, got {effects:?}");
        };
        assert!(
            (target[0] - 2.0).abs() < 0.5 && target[2] >= 1.0,
            "{target:?}"
        );
    }
}
