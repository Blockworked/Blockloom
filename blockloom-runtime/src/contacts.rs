//! The runtime half of the contact lifecycle: rapier's begin and end reports go
//! into the core `ContactTracker` once per fixed tick, and what a tick made is
//! handed to the blocks and scripts on the next one.

use crate::engine::Engine;
use crate::physics_install::PlannedCollider;
use bevy::prelude::*;
use blockloom_core::blocks::InstructionKind;
use blockloom_core::physics::{
    ColliderId, ContactKind, ContactPayload, ContactPhase, ContactTracker, Endpoint, ExitReason,
    PairHandle,
};

/// One begin or end the backend reported.
pub struct Seen {
    pub interval: usize,
    pub a: Entity,
    pub b: Entity,
    pub started: bool,
    pub sensor: bool,
    pub removed: bool,
}

/// Gives an actor a hat that hears `Stay`, so tests can count them.
#[cfg(test)]
pub fn listen_for_stays(actor: &mut blockloom_core::project::Actor) {
    actor
        .graph
        .push_strand(blockloom_core::blocks::Strand::with_instructions(
            0,
            0,
            vec![blockloom_core::blocks::Instruction::new(
                InstructionKind::WhenCollision {
                    with: "Nobody".into(),
                    phase: ContactPhase::Stay,
                    scope: Default::default(),
                },
            )],
        ));
}

/// What a dimension's systems know about an entity that took part in a pair.
pub struct Who<'a> {
    /// The actor the entity belongs to.
    pub owner: Entity,
    pub actor: Option<&'a str>,
    pub planned: Option<&'a PlannedCollider>,
    /// Whether the actor has a body that is not fixed.
    pub moving: bool,
    pub disabled: bool,
}

/// The endpoint for a collider entity, if the world knows its actor.
fn endpoint(engine: &Engine, who: &Who<'_>) -> Option<Endpoint> {
    let actor = who
        .actor
        .or_else(|| engine.actor_id_of(who.owner))?
        .to_string();
    let collider = match &who.planned {
        Some(planned) => planned.id.clone(),
        None => ColliderId::from(format!("{actor}#body").as_str()),
    };
    Some(Endpoint {
        collider,
        body: who.moving.then(|| actor.clone()),
        actor,
    })
}

/// The entity pairs already matched to a touching pair.
pub type Pairs = bevy::platform::collections::HashMap<(Entity, Entity), PairHandle>;

/// Gives the pairs still touching their numbers for the tick.
pub struct Refresh<'a> {
    tracker: &'a mut ContactTracker,
    pairs: &'a mut Pairs,
    ids: &'a dyn Fn(Entity, Entity) -> Option<(ColliderId, ColliderId)>,
}

impl Refresh<'_> {
    /// `fill` writes over what the pair had. A `still` pair, both sides asleep
    /// or fixed, keeps it: nothing about the touch can have changed.
    pub fn pair(&mut self, a: Entity, b: Entity, still: bool, fill: impl Fn(&mut ContactPayload)) {
        if let Some(&pair) = self.pairs.get(&(a, b))
            && self.tracker.refresh_with(pair, still, &fill)
        {
            return;
        }
        let found = (self.ids)(a, b).and_then(|(x, y)| self.tracker.handle(&x, &y));
        match found {
            Some(pair) => {
                self.tracker.refresh_with(pair, still, &fill);
                self.pairs.insert((a, b), pair);
            }
            None => {
                self.pairs.remove(&(a, b));
            }
        }
    }
}

/// Whether anything can hear that a touch goes on. Every pair makes such an
/// event every tick, so a world where nobody listens skips making them.
fn hears_stays(engine: &mut Engine) -> bool {
    if !engine.scripts.is_empty() || !engine.systems.is_empty() {
        return true;
    }
    let actors = &engine.project.actors;
    let document = (engine.document, actors.as_ptr() as usize, actors.len());
    match engine.stays_heard {
        Some((read, heard)) if read == document => heard,
        _ => {
            let stay = |actor: &blockloom_core::project::Actor| {
                actor.graph.strands.iter().any(|strand| {
                    strand.instructions.iter().any(|block| {
                        matches!(
                            block.kind,
                            InstructionKind::WhenCollision {
                                phase: ContactPhase::Stay,
                                ..
                            }
                        )
                    })
                })
            };
            // Every scene's: an actor can outlive the one it came from.
            let heard = actors.iter().any(stay)
                || engine
                    .project
                    .scenes
                    .iter()
                    .any(|scene| scene.actors.iter().any(stay));
            engine.stays_heard = Some((document, heard));
            heard
        }
    }
}

/// Feeds one tick's reports to the tracker and closes the tick.
pub fn track<'a>(
    engine: &mut Engine,
    seen: &[Seen],
    who: impl Fn(&Engine, Entity) -> Option<Who<'a>>,
    payload: impl Fn(&Seen) -> Option<ContactPayload>,
    refresh: impl FnOnce(&mut Refresh<'_>),
    awake: impl Fn(&Engine, &Endpoint) -> bool,
) {
    let mut tracker = std::mem::take(&mut engine.contacts);
    let touched = std::mem::take(&mut engine.filter_touched);
    let mut interval = 0;
    for report in seen {
        if report.interval != interval {
            tracker.next_interval();
            interval = report.interval;
        }
        let (Some(first), Some(second)) = (who(engine, report.a), who(engine, report.b)) else {
            tracker.nobody();
            continue;
        };
        let (Some(a), Some(b)) = (endpoint(engine, &first), endpoint(engine, &second)) else {
            tracker.nobody();
            continue;
        };
        if report.started {
            let kind = if report.sensor {
                ContactKind::Trigger
            } else {
                ContactKind::Collision
            };
            let body = match kind {
                ContactKind::Collision => payload(report),
                ContactKind::Trigger => None,
            };
            tracker.started(a, b, kind, body);
        } else {
            let reason = if report.removed {
                if first.disabled || second.disabled {
                    ExitReason::ColliderDisabled
                } else {
                    ExitReason::ColliderRemoved
                }
            } else if touched.contains(&a.actor) || touched.contains(&b.actor) {
                ExitReason::FilterChanged
            } else {
                ExitReason::Separated
            };
            tracker.stopped_for(&a.collider, &b.collider, reason);
        }
    }
    let heard = hears_stays(engine);
    let mut pairs = std::mem::take(&mut engine.contact_pairs);
    // Pairs that ended leave their entry behind.
    if pairs.len() > tracker.len() * 2 + 64 {
        pairs.clear();
    }
    refresh(&mut Refresh {
        tracker: &mut tracker,
        pairs: &mut pairs,
        ids: &|a, b| {
            let (first, second) = (who(engine, a)?, who(engine, b)?);
            Some((
                endpoint(engine, &first)?.collider,
                endpoint(engine, &second)?.collider,
            ))
        },
    });
    engine.contact_pairs = pairs;
    engine.contact_ticks += 1;
    let tick = engine.contact_ticks;
    tracker.end_tick(tick, |endpoint| heard && awake(engine, endpoint));
    engine.contacts = tracker;
    crate::world::sync_touching(engine);
}

pub type MappedPairs = bevy::platform::collections::HashMap<(Entity, Entity), ContactPayload>;

pub type TriggerPairs = bevy::platform::collections::HashSet<(Entity, Entity)>;

/// A proxy stopping as its source starts is still the same contact.
pub fn merge_handovers(
    seen: &mut Vec<Seen>,
    source: impl Fn(Entity) -> Entity,
    pairs: Option<(&MappedPairs, &MappedPairs)>,
    triggers: Option<(&TriggerPairs, &TriggerPairs)>,
    disabled: impl Fn(Entity) -> bool,
) {
    // Keep raw entities for the manifold, but cancel a copy/source handover in either order.
    let mut net = std::collections::HashMap::new();
    // Close mapped pairs before local events, then open new pairs. A sensor can
    // switch kind on the same tick its body changes rooms.
    let local = seen.len();
    for started in [false, true] {
        let mut change = |a: Entity, b: Entity, sensor| {
            net.insert((a.min(b), a.max(b), sensor), 0i32);
            seen.push(Seen {
                interval: 0,
                a,
                b,
                started,
                sensor,
                removed: disabled(a) || disabled(b),
            });
        };
        if let Some((current, previous)) = pairs {
            let (active, other) = if started {
                (current, previous)
            } else {
                (previous, current)
            };
            for &(a, b) in active.keys() {
                if !other.contains_key(&(a, b)) && !other.contains_key(&(b, a)) {
                    change(a, b, false);
                }
            }
        }
        if let Some((current, previous)) = triggers {
            let (active, other) = if started {
                (current, previous)
            } else {
                (previous, current)
            };
            for &(a, b) in active.difference(other) {
                change(a, b, true);
            }
        }
        if !started && local > 0 && seen.len() > local {
            seen.rotate_left(local);
        }
    }

    let key = |r: &Seen| {
        let (a, b) = (source(r.a), source(r.b));
        (a.min(b), a.max(b), r.sensor)
    };
    for r in &*seen {
        if source(r.a) != r.a || source(r.b) != r.b {
            net.insert(key(r), 0i32);
        }
    }
    if !net.is_empty() {
        for r in &*seen {
            if let Some(count) = net.get_mut(&key(r)) {
                *count += if r.started { 1 } else { -1 };
            }
        }
        seen.retain(|r| {
            let Some(count) = net.get_mut(&key(r)) else {
                return true;
            };
            let keep = *count != 0 && (*count > 0) == r.started;
            if keep {
                *count = 0;
            }
            keep
        });
    }
}
