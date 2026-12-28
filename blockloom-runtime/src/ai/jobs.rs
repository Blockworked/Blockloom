//! Feeds the job board (`blockloom_core::ai::jobs`) once a fixed tick: which
//! Job spots there are, who is still around, and what the blocks asked for.

use super::*;
use blockloom_core::ai::jobs::{Board, Order, SpotNow};
use blockloom_core::vm::Event;

#[derive(Resource, Default)]
pub(crate) struct Jobs {
    pub board: Board,
}

pub(crate) fn settle(
    mut engine: NonSendMut<Engine>,
    transforms: Query<&Transform, With<ActorId>>,
    effects: Res<PendingEffects>,
    mut jobs: ResMut<Jobs>,
) {
    if !engine.running || engine.paused {
        return;
    }
    let rate = engine.project.world.fixed_rate.clamp(1.0, 1000.0);
    let orders: Vec<Order> = effects
        .0
        .iter()
        .filter_map(|effect| {
            let Effect::Verb { actor, verb, args } = effect else {
                return None;
            };
            let text = |i: usize| args.get(i).and_then(|v| v.as_str()).unwrap_or_default();
            let number = |i: usize| args.get(i).and_then(|v| v.as_f64()).unwrap_or(0.0);
            Some(match verb.as_str() {
                "claim_job" => Order::Claim {
                    worker: actor.clone(),
                    job: text(0).to_string(),
                    priority: number(1),
                    wait: memory::lasts(number(2) as f32, rate),
                },
                "release_job" => Order::Release {
                    worker: text(0).to_string(),
                    by: actor.clone(),
                },
                "finish_job" => Order::Finish {
                    worker: actor.clone(),
                    claim: text(0).to_string(),
                },
                _ => return None,
            })
        })
        .collect();
    if orders.is_empty() && jobs.board.is_empty() && !engine.attached.any("JobSpot") {
        return;
    }
    let done = {
        let engine = &*engine;
        let place = |id: &str| {
            let entity = engine.entities.get(id)?;
            let at = transforms.get(*entity).ok()?.translation;
            Some((entity.to_bits(), at.to_array()))
        };
        let spots: Vec<SpotNow> = engine
            .attached
            .carriers("JobSpot")
            .filter_map(|id| {
                let actor = engine.actor(id)?;
                let spec = actor.components.job_spot()?;
                let (life, at) = place(id)?;
                Some(SpotNow {
                    id,
                    life,
                    job: spec.key(&actor.name),
                    closed: spec.closed,
                    at,
                })
            })
            .collect();
        jobs.board.step(&spots, place, &orders)
    };
    sense::update_npcs(|npcs| jobs.board.publish(&mut npcs.jobs));
    for finished in done {
        let message = engine
            .actor(&finished.spot)
            .and_then(|a| a.components.job_spot())
            .map(|spec| spec.finished.trim().to_string())
            .filter(|message| !message.is_empty());
        if let Some(message) = message {
            engine.fire(Event::Heard {
                actor: finished.spot,
                message,
            });
        }
    }
}
