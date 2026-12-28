//! Behavior tree decisions, evaluated once per fixed simulation step, and what
//! each Brain knows between them.
//!
//! A Brain looks at most once a tick, before its tree runs, so the order of
//! its steps never changes what it noticed. A look that got through files
//! where the target was; nothing else ever does, so a hidden target can't
//! leak into the memory.

pub(crate) mod approach;
pub(crate) mod jobs;
pub(crate) mod passage;
pub(crate) mod watch;

#[cfg(test)]
mod tests;

use bevy::prelude::*;
use blockloom_core::ai::memory::{self, Memory};
use blockloom_core::ai::pick::{self, Candidate, Look, MAX_CANDIDATES, MAX_LOOKS, Pick, Unsure};
use blockloom_core::ai::{BehaviorNode, BrainSpec, SeenSense, TargetPick};
use blockloom_core::audibility::{Audibility, Route, hear_in_world};
use blockloom_core::physics::query::{self, QueryFilter, QueryRequest, TriggerPolicy};
use blockloom_core::scene::Mode;
use blockloom_core::sense;
use blockloom_core::soundscape::Occlusion;
use blockloom_core::vm::Effect;
use std::cell::{Cell, OnceCell};
use std::collections::HashMap;

use crate::engine::{ActorId, CastStamp, Dimension, Engine, PendingEffects};
use crate::simulation::{SimStep, is_authority};
use crate::world::forward_of;

/// What one Brain carries from tick to tick.
#[derive(Debug, Clone)]
pub(crate) struct Mind {
    entity: Entity,
    /// What it was set to go for. A change starts it over.
    wants: (String, TargetPick),
    /// The tick it last decided on. A gap means its Brain was off.
    ticked: u64,
    pub memory: Memory,
    pub target: Option<String>,
    pub sees: bool,
    pub unsure: Option<Unsure>,
}

/// Every Brain's knowledge this run. Forgotten when the world is rebuilt,
/// and still while the game is paused.
#[derive(Resource, Default)]
pub(crate) struct Minds {
    pub tick: u64,
    pub all: HashMap<String, Mind>,
    /// Ids by lower-cased name, for the names a Brain picks from.
    named: Option<(CastStamp, HashMap<String, Vec<String>>)>,
}

pub(crate) fn register_simulation(app: &mut App) {
    app.init_resource::<Minds>()
        .init_resource::<approach::Approaches>()
        .init_resource::<jobs::Jobs>()
        .init_resource::<passage::Passages>()
        .init_resource::<watch::NpcWatch>()
        .add_systems(Update, forget.after(crate::world::rebuild_world))
        .add_systems(
            FixedUpdate,
            (
                forget_sightings,
                jobs::settle,
                approach::drive,
                passage::admit,
            )
                .chain()
                // After the bake, so a route is never judged on an old one.
                .after(SimStep::Lifetimes)
                .before(SimStep::Common)
                .in_set(crate::world::SimulationSet)
                .run_if(is_authority),
        )
        .add_systems(
            FixedPostUpdate,
            (approach::arrive, watch::report)
                .chain()
                .after(crate::dim2::record_poses)
                .after(crate::dim3::record_poses)
                .run_if(is_authority),
        );
}

/// A new run knows nobody, is walking nowhere and has no jobs.
fn forget(
    mut rebuilt: MessageReader<crate::module::WorldRebuilt>,
    mut minds: ResMut<Minds>,
    mut walks: ResMut<approach::Approaches>,
    mut jobs: ResMut<jobs::Jobs>,
    mut passages: ResMut<passage::Passages>,
    mut watch: ResMut<watch::NpcWatch>,
) {
    if rebuilt.read().count() > 0 {
        *minds = Minds::default();
        *walks = approach::Approaches::default();
        *jobs = jobs::Jobs::default();
        *passages = passage::Passages::default();
        watch.clear();
        sense::update_npcs(|npcs| *npcs = Default::default());
    }
}

/// `make ... forget its last sighting`.
fn forget_sightings(effects: Res<PendingEffects>, mut minds: ResMut<Minds>) {
    for (_, args) in crate::verbs::calls(&effects, "forget_last_seen") {
        if let Some(mind) = args
            .first()
            .and_then(|actor| minds.all.get_mut(actor.as_str()?))
        {
            mind.memory.forget();
        }
    }
}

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
    /// Looked at most once per decision too.
    sight: OnceCell<Look>,
    /// Where the target was last seen, while that is remembered.
    seen: Option<Vec3>,
    /// The approach under way: where it walks and how fast.
    approach: Option<([f32; 3], f32)>,
    /// Which effect carries the approach on, if a step chose to.
    walking: Cell<Option<usize>>,
    /// Physics has stepped, so walls are there to hide behind.
    ready: bool,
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

    /// Whether something `delta` away is in range and in the field of view.
    fn in_view(&self, delta: Vec3) -> bool {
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
        true
    }

    /// What stands between this actor and `id` at `to`: the nearest solid
    /// thing along the sight line, as the asker (so its own colliders and
    /// layer rules apply).
    fn line(&self, id: Option<&str>, to: Vec3) -> Look {
        if !self.ready {
            return Look::Failed;
        }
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
        if seen.error.is_some() {
            return Look::Failed;
        }
        match seen.hits.first() {
            Some(hit) if Some(hit.actor.as_str()) != id => Look::Blocked,
            _ => Look::Clear,
        }
    }

    fn sight(&self) -> Look {
        *self.sight.get_or_init(|| {
            let (Some(delta), Some(to)) = (self.delta(), self.to) else {
                return Look::Blocked;
            };
            if !self.in_view(delta) {
                return Look::Blocked;
            }
            self.line(self.target_id, to)
        })
    }

    /// A world that can't answer yet hides nobody, as it always has; only a
    /// clear look is remembered.
    fn visible(&self) -> bool {
        self.sight() != Look::Blocked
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

    /// Takes back what a branch asked for before it failed.
    fn undo(&self, effects: &mut Vec<Effect>, start: usize) {
        effects.truncate(start);
        if self.walking.get().is_some_and(|at| at >= start) {
            self.walking.set(None);
        }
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
                    self.undo(effects, start);
                }
                false
            }
            BehaviorNode::Sequence { children } => {
                let start = effects.len();
                for child in children {
                    if !self.eval(child, effects, depth + 1) {
                        self.undo(effects, start);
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
            BehaviorNode::GoToLastSeen => {
                let Some(at) = self.seen else {
                    return false;
                };
                effects.push(Effect::NavigateTo {
                    actor: self.actor.to_string(),
                    target: at.to_array(),
                    speed: self.brain.speed.max(0.0),
                });
                true
            }
            BehaviorNode::Approach => {
                let Some((target, speed)) = self.approach else {
                    return false;
                };
                self.walking.set(Some(effects.len()));
                effects.push(Effect::NavigateTo {
                    actor: self.actor.to_string(),
                    target,
                    speed,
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

/// Whether a tree has a step that needs to know if the target is in sight.
fn looks(tree: &BehaviorNode) -> bool {
    tree.any(&|node| {
        matches!(
            node,
            BehaviorNode::CanSeeTarget | BehaviorNode::GoToLastSeen
        )
    })
}

impl Minds {
    /// Everyone a Brain that picks its target may go for: actors called
    /// `name` in any case, and actors carrying a component of that name,
    /// which is how placed actors share one (their names are their own).
    fn cohort<'a>(&'a mut self, engine: &'a Engine, name: &'a str) -> Vec<&'a str> {
        let stamp = engine.cast_stamp();
        if self.named.as_ref().is_none_or(|(at, _)| *at != stamp) {
            let mut named: HashMap<String, Vec<String>> = HashMap::new();
            let wanted: std::collections::HashSet<String> = engine
                .attached
                .carriers("Brain")
                .filter_map(|id| engine.actor(id)?.components.brain())
                .filter(|brain| brain.pick == TargetPick::NearestVisible)
                .map(|brain| brain.target.trim().to_lowercase())
                .collect();
            for id in engine.actor_ids() {
                let Some(actor) = engine.actor(id) else {
                    continue;
                };
                let name = actor.name.to_lowercase();
                if wanted.contains(&name) {
                    named.entry(name).or_default().push(id.clone());
                }
            }
            self.named = Some((stamp, named));
        }
        let named = self
            .named
            .as_ref()
            .and_then(|(_, named)| named.get(&name.to_lowercase()));
        let mut all: Vec<&str> = named.into_iter().flatten().map(String::as_str).collect();
        all.extend(engine.attached.carriers(name).map(String::as_str));
        all.sort_unstable();
        all.dedup();
        all
    }
}

pub fn tick(
    engine: NonSend<Engine>,
    dimension: Res<Dimension>,
    transforms: Query<&Transform, With<ActorId>>,
    mut effects: ResMut<PendingEffects>,
    queries: crate::queries::QueryAccess,
    mut minds: ResMut<Minds>,
    mut walks: ResMut<approach::Approaches>,
) {
    if !engine.running || engine.paused {
        return;
    }
    if !engine.attached.any("Brain") {
        if !minds.all.is_empty() {
            minds.all.clear();
            sense::update_npcs(|npcs| npcs.minds.clear());
        }
        return;
    }
    minds.tick += 1;
    let now = minds.tick;
    let rate = engine.project.world.fixed_rate.clamp(1.0, 1000.0);
    queries.scope(engine.contact_ticks, || {
        for id in engine.attached.carriers("Brain") {
            let Some(brain) = engine.actor(id).and_then(|a| a.components.brain()) else {
                continue;
            };
            let Some(entity) = engine.entities.get(id) else {
                continue;
            };
            let Ok(transform) = transforms.get(*entity) else {
                continue;
            };
            let mut decision = Decision {
                actor: id,
                target_id: None,
                from: transform.translation,
                to: None,
                facing: forward_of(transform, dimension.0),
                brain,
                mode: dimension.0,
                occlusion: &engine.project.world.soundscape.occlusion,
                heard: OnceCell::new(),
                ready: engine.contact_ticks > 0,
                sight: OnceCell::new(),
                seen: None,
                approach: walks.under_way(id),
                walking: Cell::new(None),
            };
            let place = |id: &str| {
                let entity = engine.entities.get(id)?;
                Some(transforms.get(*entity).ok()?.translation)
            };
            let mut unsure = None;
            let target_id = match brain.pick {
                // By id or by name, whichever comes first in id order.
                TargetPick::Named => {
                    let by_id = (*id != brain.target
                        && engine.entities.contains_key(&brain.target))
                    .then(|| brain.target.clone());
                    by_id
                        .into_iter()
                        .chain(engine.first_named(&brain.target, id))
                        .min()
                }
                TargetPick::NearestVisible => {
                    let cohort = minds.cohort(&engine, brain.target.trim());
                    match nearest(&decision, &cohort, place) {
                        Pick::Found(found) => {
                            decision.sight = OnceCell::from(Look::Clear);
                            Some(found.to_string())
                        }
                        Pick::Nobody => None,
                        Pick::Unsure(why) => {
                            unsure = Some(why);
                            None
                        }
                    }
                }
            };
            decision.to = target_id.as_deref().and_then(place);
            decision.target_id = target_id.as_deref();

            let mind = minds.mind(id, *entity, brain, now);
            let sees = (looks(&brain.tree) || brain.pick == TargetPick::NearestVisible) && {
                let look = decision.sight();
                if look == Look::Clear
                    && let (Some(who), Some(to)) = (&target_id, decision.to)
                {
                    mind.memory.saw(who, to.to_array(), now);
                }
                look != Look::Blocked
            };
            let seen = mind.memory.recall(now, memory::lasts(brain.memory, rate));
            decision.seen = seen.map(|seen| Vec3::from(seen.at));
            mind.sees = sees;
            mind.unsure = unsure;
            sense::update_npcs(|npcs| {
                let told = match npcs.minds.get_mut(id) {
                    Some(told) => told,
                    None => npcs.minds.entry(id.clone()).or_default(),
                };
                let after = target_id.as_deref().unwrap_or_default();
                if told.target != after {
                    after.clone_into(&mut told.target);
                }
                told.sees = sees;
                told.seen = seen.map(|seen| SeenSense {
                    at: seen.at,
                    ago: (now - seen.tick) as f32 / rate,
                });
            });

            // An approach moves the actor for its Brain, unless the tree has
            // a step saying when it matters.
            if decision.approach.is_some() {
                let ranked = brain
                    .tree
                    .any(&|node| matches!(node, BehaviorNode::Approach));
                if ranked {
                    decision.eval(&brain.tree, &mut effects.0, 0);
                }
                walks.chosen(id, ranked, decision.walking.get().is_some());
            } else {
                decision.eval(&brain.tree, &mut effects.0, 0);
            }
            mind.target = target_id;
        }
    });
    if minds.all.values().any(|mind| mind.ticked != now) {
        minds.all.retain(|_, mind| mind.ticked == now);
        sense::update_npcs(|npcs| npcs.minds.retain(|id, _| minds.all.contains_key(id)));
    }
}

/// The nearest of `cohort` this Brain can see: range and field of view first,
/// since they cost nothing, then a sight line each until one is clear.
fn nearest<'a>(
    decision: &Decision,
    cohort: &[&'a str],
    place: impl Fn(&str) -> Option<Vec3>,
) -> Pick<'a> {
    let mut candidates: Vec<Candidate<'a>> = Vec::new();
    for id in cohort.iter().filter(|id| **id != decision.actor) {
        let Some(at) = place(id).filter(|at| at.is_finite()) else {
            continue;
        };
        let mut delta = at - decision.from;
        if decision.mode == Mode::TwoD {
            delta.z = 0.0;
        } else {
            delta.y = 0.0;
        }
        if decision.in_view(delta) {
            candidates.push(Candidate {
                id,
                distance: delta.length_squared(),
            });
            if candidates.len() > MAX_CANDIDATES {
                break;
            }
        }
    }
    pick::nearest_visible(&mut candidates, MAX_LOOKS, |candidate| {
        place(candidate.id).map_or(Look::Blocked, |at| decision.line(Some(candidate.id), at))
    })
}

impl Minds {
    /// `id`'s mind, started over when the actor, its Brain or what the Brain
    /// goes for is not what it was last tick.
    fn mind(&mut self, id: &str, entity: Entity, brain: &BrainSpec, now: u64) -> &mut Mind {
        let fresh = || Mind {
            entity,
            wants: (brain.target.clone(), brain.pick),
            ticked: now,
            memory: Memory::default(),
            target: None,
            sees: false,
            unsure: None,
        };
        if !self.all.contains_key(id) {
            self.all.insert(id.to_string(), fresh());
        }
        let mind = self.all.get_mut(id).expect("just put there");
        if mind.entity != entity
            || mind.wants.0 != brain.target
            || mind.wants.1 != brain.pick
            || mind.ticked + 1 < now
        {
            *mind = fresh();
        }
        mind.ticked = now;
        mind
    }
}
