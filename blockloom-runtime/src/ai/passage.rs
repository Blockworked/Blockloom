//! Holds back everyone who would walk into a Narrow passage out of turn
//! (`blockloom_core::ai::passage`): their step for the tick goes to a place
//! beside it instead. It reads and rewrites `NavigateTo` alone, so a Brain,
//! an approach and a `navigate to` block all queue the same way.

use super::*;
use blockloom_core::ai::passage::{Gate, PassageSpec, Walker};
use blockloom_core::nav;
use std::collections::BTreeMap;

#[derive(Resource, Default)]
pub(crate) struct Passages {
    pub gates: BTreeMap<String, Gate>,
}

/// A passage's place in the world, and the way between its own frame and the
/// plane routes run on.
struct Frame {
    middle: Vec2,
    across: Vec2,
    through: Vec2,
}

impl Frame {
    fn new(transform: &Transform, mode: Mode) -> Self {
        let plane = |v: Vec3| Vec2::from(nav::plane_coords(mode, v.to_array()));
        let across = plane(transform.rotation * Vec3::X)
            .try_normalize()
            .unwrap_or(Vec2::X);
        Self {
            middle: plane(transform.translation),
            across,
            through: across.perp(),
        }
    }

    fn to_own(&self, at: [f32; 2]) -> [f32; 2] {
        let from = Vec2::from(at) - self.middle;
        [from.dot(self.across), from.dot(self.through)]
    }

    fn to_plane(&self, [across, through]: [f32; 2]) -> [f32; 2] {
        (self.middle + self.across * across + self.through * through).to_array()
    }
}

pub(crate) fn admit(
    engine: NonSend<Engine>,
    dimension: Res<Dimension>,
    navmesh: Res<crate::world::NavMesh>,
    journeys: Res<crate::routes::Journeys>,
    transforms: Query<&Transform, With<ActorId>>,
    mut effects: ResMut<PendingEffects>,
    mut passages: ResMut<Passages>,
) {
    if !engine.running || engine.paused {
        return;
    }
    if !engine.attached.any("Passage") {
        if !passages.gates.is_empty() {
            passages.gates.clear();
        }
        return;
    }
    let mode = dimension.0;
    let place = |id: &str| Some(*transforms.get(*engine.entities.get(id)?).ok()?);
    // The last one asked for is the step that is taken.
    let walks: BTreeMap<&str, (usize, Vec3, [f32; 3])> = effects
        .0
        .iter()
        .enumerate()
        .filter_map(|(i, effect)| {
            let Effect::NavigateTo { actor, target, .. } = effect else {
                return None;
            };
            Some((actor.as_str(), (i, place(actor)?.translation, *target)))
        })
        .collect();
    // Who may stand in the way without walking anywhere.
    let everyone: std::collections::BTreeSet<&str> = engine
        .attached
        .carriers("Brain")
        .map(String::as_str)
        .chain(walks.keys().copied())
        .collect();
    let gap = navmesh.settings.agent_radius.max(0.01) * 2.5;
    let mut held: Vec<(usize, [f32; 3])> = Vec::new();
    passages
        .gates
        .retain(|id, _| engine.has_component(id, "Passage"));
    for id in engine.attached.carriers("Passage") {
        let Some((transform, spec)) = place(id).zip(
            engine
                .actor(id)
                .and_then(|a| a.components.passage())
                .cloned(),
        ) else {
            continue;
        };
        let frame = Frame::new(&transform, mode);
        let gate = passages.gates.entry(id.clone()).or_default();
        let walkers: Vec<Walker> = everyone
            .iter()
            .filter_map(|who| {
                let walk = walks.get(who);
                let here = match walk {
                    Some((_, here, _)) => *here,
                    None => place(who)?.translation,
                };
                let level = mode == Mode::TwoD
                    || (here.y - transform.translation.y).abs() < spec.through.max(spec.across);
                let from = nav::plane_coords(mode, here.to_array());
                let at = frame.to_own(from);
                let known = gate.going() == Some(*who) || gate.queue().any(|id| id == *who);
                if !level || !known && !spec.near(at, gap) {
                    return None;
                }
                let wants = walk.is_some_and(|(_, _, target)| {
                    if journeys.follows(who) {
                        let own: Vec<_> = journeys
                            .path(who)
                            .into_iter()
                            .map(|at| frame.to_own(nav::plane_coords(mode, at.to_array())))
                            .collect();
                        return spec.crossed(at, &own);
                    }
                    crosses(&engine, &navmesh, &spec, &frame, who, from, *target)
                });
                Some(Walker { id: who, at, wants })
            })
            .collect();
        for (who, own) in gate.step(&spec, &walkers, gap) {
            let Some((index, here, _)) = walks.get(who.as_str()) else {
                continue;
            };
            let spot = frame.to_plane(own);
            let open = navmesh
                .mesh
                .as_deref()
                .is_none_or(|mesh| nav::on_floor(mesh, spot, &navmesh.settings));
            held.push((
                *index,
                match (open, mode) {
                    (false, _) => here.to_array(),
                    (true, Mode::TwoD) => [spot[0], spot[1], here.z],
                    (true, Mode::ThreeD) => [spot[0], here.y, spot[1]],
                },
            ));
        }
    }
    for (index, spot) in held {
        if let Effect::NavigateTo { target, .. } = &mut effects.0[index] {
            *target = spot;
        }
    }
}

/// Whether `who`'s way to `target` goes through the opening.
fn crosses(
    engine: &Engine,
    navmesh: &crate::world::NavMesh,
    spec: &PassageSpec,
    frame: &Frame,
    who: &str,
    from: [f32; 2],
    target: [f32; 3],
) -> bool {
    let to = nav::plane_coords(navmesh.mode, target);
    let layer = engine
        .actor(who)
        .and_then(|a| a.components.brain())
        .map_or(1, |brain| brain.layer);
    let route = navmesh
        .mesh
        .as_deref()
        .and_then(|mesh| nav::find_route(mesh, from, to, &navmesh.settings, layer))
        .unwrap_or_else(|| vec![to]);
    let own: Vec<[f32; 2]> = route.into_iter().map(|at| frame.to_own(at)).collect();
    spec.crossed(frame.to_own(from), &own)
}
