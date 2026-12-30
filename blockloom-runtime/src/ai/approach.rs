//! Drives the `approach` blocks (`blockloom_core::ai::approach`): each walk
//! picks a place it can stand within reach of its target, asks for one step
//! there a tick, and arrives only when physics has left the walker there on a
//! step this walk asked for. A step something else moved the actor on proves
//! nothing, so it is never counted.

use super::*;
use blockloom_core::ai::approach::{Arrival, Stance, within};
use blockloom_core::ai::memory::lasts;
use blockloom_core::nav;
use blockloom_core::sense::ColliderShape;
use std::collections::BTreeMap;

/// One actor's latest approach.
#[derive(Debug, Clone)]
struct Walk {
    target: String,
    me: Entity,
    there: Entity,
    speed: f32,
    within: f32,
    /// Ticks before it gives up.
    left: u64,
    state: Arrival,
    /// Where it is walking to, and the bake and target place that was worked
    /// out from.
    goal: Option<[f32; 3]>,
    /// For a Pathfinder, everywhere near enough to its target.
    reach: Option<nav::search::Goal>,
    judged: Option<(u64, Vec3)>,
    /// The walker's Brain says when to walk, and whether it did this tick.
    ranked: bool,
    chosen: bool,
    /// The step just asked for was this walk's and nobody else's.
    ours: bool,
    /// Asked for this tick, when its Brain may already have moved.
    fresh: bool,
    /// It has ended but the walker may still be rolling.
    settle: bool,
}

/// Every actor's latest approach this run, in walker order.
#[derive(Resource, Default)]
pub(crate) struct Approaches {
    walks: BTreeMap<String, Walk>,
}

impl Approaches {
    /// Where `actor`'s approach walks and how fast, while it is under way.
    pub fn under_way(&self, actor: &str) -> Option<([f32; 3], f32)> {
        let walk = self.walks.get(actor)?;
        (walk.state == Arrival::Walking)
            .then_some(walk.goal)
            .flatten()
            .map(|goal| (goal, walk.speed))
    }

    /// Where `actor`'s approach walks, and what counts as being there.
    pub fn reach(&self, actor: &str) -> Option<([f32; 3], nav::search::Goal)> {
        let walk = self.walks.get(actor)?;
        Some((walk.goal?, walk.reach?))
    }

    /// Whether `actor`'s Brain ranks the approach among its steps, and picked
    /// it this tick.
    pub fn chosen(&mut self, actor: &str, ranked: bool, chosen: bool) {
        if let Some(walk) = self.walks.get_mut(actor) {
            walk.ranked = ranked;
            walk.chosen = chosen;
        }
    }

    pub fn latest(&self, actor: &str) -> Option<(&str, Arrival)> {
        let walk = self.walks.get(actor)?;
        Some((&walk.target, walk.state))
    }

    fn publish(&self) {
        sense::update_npcs(|npcs| {
            npcs.approaches.retain(|id, _| self.walks.contains_key(id));
            for (id, walk) in &self.walks {
                let told = npcs.approaches.entry(id.clone()).or_default();
                if told.target != walk.target {
                    told.target.clone_from(&walk.target);
                }
                told.state = walk.state;
            }
        });
    }
}

/// Whether `effect` moves `actor` some other way than walking to `goal`.
fn moves(effect: &Effect, actor: &str, goal: Option<[f32; 3]>) -> bool {
    match effect {
        Effect::Move { actor: who, .. }
        | Effect::GoTo { actor: who, .. }
        | Effect::ChangePosition { actor: who, .. }
        | Effect::Glide { actor: who, .. }
        | Effect::SetVelocity { actor: who, .. } => who == actor,
        Effect::NavigateTo {
            actor: who, target, ..
        } => who == actor && Some(*target) != goal,
        Effect::Controller { actor: who, op, .. } => {
            who == actor
                && ["move", "simple", "motor intent", "motor push"]
                    .iter()
                    .any(|start| op.starts_with(start))
        }
        _ => false,
    }
}

/// Starts, stops and steps every approach.
pub(crate) fn drive(
    engine: NonSend<Engine>,
    dimension: Res<Dimension>,
    navmesh: Res<crate::world::NavMesh>,
    journeys: Res<crate::routes::Journeys>,
    transforms: Query<&Transform, With<ActorId>>,
    mut effects: ResMut<PendingEffects>,
    mut walks: ResMut<Approaches>,
) {
    if !engine.running || engine.paused {
        return;
    }
    let mode = dimension.0;
    let rate = engine.project.world.fixed_rate.clamp(1.0, 1000.0);
    let place = |entity: Entity| Some(transforms.get(entity).ok()?.translation);
    let number = |args: &[serde_json::Value], i: usize| {
        args.get(i).and_then(|v| v.as_f64()).unwrap_or(0.0) as f32
    };
    let mut changed = false;
    for effect in &effects.0 {
        let Effect::Verb { actor, verb, args } = effect else {
            continue;
        };
        match verb.as_str() {
            "approach" => {
                let target = args.first().and_then(|v| v.as_str()).unwrap_or_default();
                let (Some(&me), Some(&there)) =
                    (engine.entities.get(actor), engine.entities.get(target))
                else {
                    continue;
                };
                changed = true;
                walks.walks.insert(
                    actor.clone(),
                    Walk {
                        target: target.to_string(),
                        me,
                        there,
                        speed: number(args, 1).max(0.0),
                        within: number(args, 2).max(0.0),
                        left: lasts(number(args, 3), rate),
                        state: Arrival::Walking,
                        goal: None,
                        reach: None,
                        judged: None,
                        ranked: false,
                        chosen: false,
                        ours: false,
                        fresh: true,
                        settle: false,
                    },
                );
            }
            "stop_approach" => {
                if let Some(walk) = walks.walks.get_mut(actor)
                    && walk.state == Arrival::Walking
                {
                    walk.end(Arrival::Stopped);
                    changed = true;
                }
            }
            _ => {}
        }
    }
    if walks.walks.is_empty() {
        return;
    }
    let before = walks.walks.len();
    walks
        .walks
        .retain(|id, walk| engine.entities.get(id) == Some(&walk.me));
    changed |= walks.walks.len() != before;
    for (id, walk) in &mut walks.walks {
        let chosen = std::mem::take(&mut walk.chosen);
        walk.ours = false;
        let Some(from) = place(walk.me) else {
            continue;
        };
        // A Pathfinder looks for its own way there, and only it can say that
        // there is none.
        let finds = mode.is_3d() && engine.has_component(id, "Pathfinder");
        if walk.state != Arrival::Walking {
            // A dynamic body keeps the speed the last step gave it.
            if std::mem::take(&mut walk.settle)
                && !finds
                && !effects.0.iter().any(|e| moves(e, id, None))
            {
                effects.0.push(Effect::NavigateTo {
                    actor: id.clone(),
                    target: from.to_array(),
                    speed: walk.speed,
                });
            }
            continue;
        }
        let target = (engine.entities.get(&walk.target) == Some(&walk.there))
            .then(|| place(walk.there))
            .flatten();
        let Some(to) = target else {
            walk.end(Arrival::TargetGone);
            changed = true;
            continue;
        };
        if finds
            && let Some(goal) = walk.goal
            && journeys.state(id, goal) == Some(nav::agent::Progress::NoWay)
        {
            walk.end(Arrival::NoRoute);
            changed = true;
            continue;
        }
        let first = walk.judged.is_none();
        let stale = walk.judged.is_none_or(|(bakes, at)| {
            bakes != navmesh.bakes || at.distance(to) > (walk.within * 0.25).max(0.01)
        });
        if stale {
            walk.judged = Some((navmesh.bakes, to));
            let layer = engine
                .actor(id)
                .and_then(|a| a.components.brain())
                .map_or(1, |brain| brain.layer);
            let near = within(
                mode,
                &stance(id, from, &engine),
                &stance(&walk.target, to, &engine),
                walk.within,
            );
            walk.reach = finds.then(|| {
                let there = stance(&walk.target, to, &engine);
                nav::search::Goal::Near {
                    at: [to.x, to.z],
                    low: to.y - there.below,
                    high: to.y + there.above,
                    reach: walk.within,
                }
            });
            walk.goal = if finds {
                Some(to.to_array())
            } else if near && first {
                Some(from.to_array())
            } else {
                standing_spot(&engine, &navmesh, id, from, to, walk.within, layer)
            };
        }
        let Some(goal) = walk.goal else {
            walk.end(Arrival::NoRoute);
            changed = true;
            continue;
        };
        if std::mem::take(&mut walk.fresh) && engine.has_component(id, "Brain") {
            continue;
        }
        if walk.left == 0 {
            walk.end(Arrival::TimedOut);
            changed = true;
            continue;
        }
        walk.left -= 1;
        // Its Brain already asked for the step, or chose something else.
        if walk.ranked && !chosen {
            continue;
        }
        walk.ours = !effects.0.iter().any(|e| moves(e, id, Some(goal)));
        if !walk.ranked {
            effects.0.push(Effect::NavigateTo {
                actor: id.clone(),
                target: goal,
                speed: walk.speed,
            });
        }
    }
    if changed {
        walks.publish();
    }
}

/// Where to walk to be within `reach` of `to`, or `None` when nowhere that
/// near can be walked to. Voxel ground plans its own routes, and a walker
/// that isn't on the baked floor has nothing to judge by: both walk at the
/// target, as `navigate to` does.
fn standing_spot(
    engine: &Engine,
    navmesh: &crate::world::NavMesh,
    actor: &str,
    from: Vec3,
    to: Vec3,
    reach: f32,
    layer: u32,
) -> Option<[f32; 3]> {
    let mode = navmesh.mode;
    let Some(mesh) = navmesh.mesh.as_deref() else {
        return Some(to.to_array());
    };
    if mode.is_3d() && crate::plugins::voxel_walk_step(engine, actor, from, to.to_array()).is_some()
    {
        return Some(to.to_array());
    }
    let here = nav::plane_coords(mode, from.to_array());
    if !nav::on_floor(mesh, here, &navmesh.settings) {
        return Some(to.to_array());
    }
    let [x, y] = nav::stand_near(
        mesh,
        here,
        nav::plane_coords(mode, to.to_array()),
        reach,
        &navmesh.settings,
        layer,
    )?;
    Some(if mode.is_3d() {
        [x, to.y, y]
    } else {
        [x, y, to.z]
    })
}

impl Walk {
    fn end(&mut self, how: Arrival) {
        self.state = how;
        self.ours = false;
        self.settle = true;
    }
}

/// How far an actor's body reaches below and above where it stands.
fn stance(id: &str, at: Vec3, engine: &Engine) -> Stance {
    let at = at.to_array();
    if let Some(capsule) = engine
        .actor(id)
        .and_then(|a| a.components.character_controller())
    {
        let (middle, half) = (capsule.center[1], capsule.height * 0.5);
        return Stance {
            at,
            below: half - middle,
            above: half + middle,
        };
    }
    let half = sense::read(|sensors| match sensors.actors.get(id).map(|a| &a.shape) {
        Some(ColliderShape::Box { half }) => half[1],
        Some(ColliderShape::Ball { radius }) => *radius,
        _ => 0.0,
    });
    Stance {
        at,
        below: half,
        above: half,
    }
}

/// Reads where physics left every walker. The one place a walk arrives.
pub(crate) fn arrive(
    engine: NonSend<Engine>,
    dimension: Res<Dimension>,
    transforms: Query<(&Transform, Has<crate::engine::Gliding>), With<ActorId>>,
    journeys: Res<crate::routes::Journeys>,
    mut walks: ResMut<Approaches>,
) {
    if !engine.running || engine.paused {
        return;
    }
    let mut changed = false;
    for (id, walk) in &mut walks.walks {
        if walk.state != Arrival::Walking || !walk.ours {
            continue;
        }
        // One that finds its own way must be standing there, not riding past.
        if journeys.follows(id) && !journeys.there(id) {
            continue;
        }
        let (Ok((me, gliding)), Ok((there, _))) =
            (transforms.get(walk.me), transforms.get(walk.there))
        else {
            continue;
        };
        if !gliding
            && within(
                dimension.0,
                &stance(id, me.translation, &engine),
                &stance(&walk.target, there.translation, &engine),
                walk.within,
            )
        {
            walk.end(Arrival::Arrived);
            changed = true;
        }
    }
    if changed {
        walks.publish();
    }
}
