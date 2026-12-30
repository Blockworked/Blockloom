//! What the editor shows of each character while a game runs: what it knows,
//! where it is walking, what it is waiting for and why. It carries only what
//! the character itself has, so a hidden target's place is never in it. LAN
//! guests are not sent this.

use super::*;
use blockloom_core::ai::approach::Arrival;
use blockloom_core::nav::agent::Progress;
use blockloom_protocol::{NpcLine, NpcStatus};

/// Fixed ticks between looks.
const EVERY: u64 = 12;

#[derive(Resource, Default)]
pub(crate) struct NpcWatch {
    pub characters: Vec<NpcStatus>,
    /// Moves when `characters` does.
    pub revision: u64,
    ticks: u64,
}

impl NpcWatch {
    pub fn clear(&mut self) {
        self.set(Vec::new());
    }

    pub fn set(&mut self, characters: Vec<NpcStatus>) {
        if self.characters != characters {
            self.characters = characters;
            self.revision += 1;
        }
    }
}

pub(crate) fn report(
    engine: NonSend<Engine>,
    minds: Res<Minds>,
    walks: Res<approach::Approaches>,
    jobs: Res<jobs::Jobs>,
    passages: Res<passage::Passages>,
    journeys: Res<crate::routes::Journeys>,
    mut watch: ResMut<NpcWatch>,
) {
    // A built game has nobody to show it to.
    if !engine.running || engine.paused || engine.link.is_some() {
        return;
    }
    watch.ticks += 1;
    if !watch.ticks.is_multiple_of(EVERY) {
        return;
    }
    let ids: std::collections::BTreeSet<&String> = [
        "Brain",
        "JobSpot",
        "Passage",
        "Pathfinder",
        "MovingDeck",
        "Crossing",
    ]
    .iter()
    .flat_map(|component| engine.attached.carriers(component))
    .collect();
    let characters = ids
        .into_iter()
        .filter_map(|id| describe(id, &engine, &minds, &walks, &jobs, &passages, &journeys))
        .collect();
    watch.set(characters);
}

/// An actor's name, or its id once it is gone.
fn called<'a>(engine: &'a Engine, id: &'a str) -> &'a str {
    engine.actor(id).map_or(id, |actor| &actor.name)
}

/// A Pathfinder's way in a sentence. `at` is the deck or crossing it is busy
/// with, or empty.
fn way(state: Progress, at: &str) -> String {
    match state {
        Progress::Resting => "Not going anywhere".to_string(),
        Progress::Planning => "Looking for a way".to_string(),
        Progress::Walking => "Walking".to_string(),
        Progress::Waiting if at.is_empty() => "Waiting for something to stop moving".to_string(),
        Progress::Waiting => format!("Waiting for {at}"),
        Progress::Boarding => format!("Getting on {at}"),
        Progress::Riding => format!("Riding {at}"),
        Progress::Leaving => format!("Getting off {at}"),
        Progress::Crossing => format!("Crossing by {at}"),
        Progress::Arrived => "Arrived".to_string(),
        Progress::NoWay => "No way: every way out was seen and none leads there".to_string(),
        Progress::Unknown => {
            "Not sure: ground that isn't loaded, or is moving, may hold a way".to_string()
        }
        Progress::TooFar => "Gave up looking: it is too far".to_string(),
        Progress::OffGround => "Off its feet".to_string(),
        Progress::NoBody => {
            "Can't walk: a Pathfinder needs a CharacterController standing upright".to_string()
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn describe(
    id: &str,
    engine: &Engine,
    minds: &Minds,
    walks: &approach::Approaches,
    jobs: &jobs::Jobs,
    passages: &passage::Passages,
    journeys: &crate::routes::Journeys,
) -> Option<NpcStatus> {
    let mut lines = Vec::new();
    let mut line = |label: &str, text: String| {
        lines.push(NpcLine {
            label: label.to_string(),
            text,
        });
    };
    let mut last_seen = None;
    if let (Some(mind), Some(brain)) = (
        minds.all.get(id),
        engine.actor(id).and_then(|a| a.components.brain()),
    ) {
        let target = match (&mind.target, mind.unsure) {
            (_, Some(why)) => format!("Unsure: {}", why.why()),
            (Some(target), _) if mind.sees => format!("{}, in sight", called(engine, target)),
            // Where a hidden target is stays out of this.
            (Some(target), _) => format!("{}, not in sight", called(engine, target)),
            (None, _) => "Nobody".to_string(),
        };
        line("Target", target);
        let rate = engine.project.world.fixed_rate.clamp(1.0, 1000.0);
        let mut memory = mind.memory.clone();
        if let Some(seen) = memory.recall(minds.tick, memory::lasts(brain.memory, rate)) {
            let ago = (minds.tick - seen.tick) as f32 / rate;
            let [x, y, z] = seen.at;
            line(
                "Last seen",
                format!(
                    "{} at {x:.1}, {y:.1}, {z:.1}, {ago:.1} s ago, forgets in {:.1} s",
                    called(engine, &seen.who),
                    (brain.memory - ago).max(0.0)
                ),
            );
            last_seen = Some(seen.at);
        }
    }
    if let Some((target, state)) = walks.latest(id) {
        let target = called(engine, target);
        line(
            "Approach",
            match state {
                Arrival::Walking => format!("Walking to {target}"),
                Arrival::Arrived => format!("Arrived at {target}"),
                Arrival::NoRoute => {
                    format!("No route: nowhere it can walk to is near enough to {target}")
                }
                Arrival::TimedOut => format!("Timed out before reaching {target}"),
                Arrival::TargetGone => "Its target left the world".to_string(),
                Arrival::Stopped => format!("Stopped on the way to {target}"),
            },
        );
    }
    if let Some(state) = journeys.latest(id) {
        line("Way", way(state, called(engine, journeys.at(id))));
    }
    if let Some(board) = journeys.board(id) {
        let list = |who: Vec<&str>| {
            let names: Vec<_> = who.into_iter().map(|who| called(engine, who)).collect();
            if names.is_empty() {
                "Nobody".to_string()
            } else {
                names.join(", ")
            }
        };
        line("Aboard", list(board.riding().collect()));
        line("In line", list(board.line().collect()));
    }
    if let Some(who) = journeys.crossing(id) {
        let names: Vec<_> = who.map(|who| called(engine, who)).collect();
        line("Crossing", names.join(", "));
    }
    if let Some(spot) = jobs.board.held(id) {
        line("Job", format!("Has {}", called(engine, spot)));
    } else if let Some(waiting) = jobs.board.waiting(id) {
        let why = if waiting.holders.is_empty() {
            "no Job spot has that job".to_string()
        } else {
            waiting
                .holders
                .iter()
                .map(|(spot, holder, closed)| {
                    let spot = called(engine, spot);
                    match holder {
                        Some(holder) => format!("{} has {spot}", called(engine, holder)),
                        None if *closed => format!("{spot} is closed"),
                        None => format!("{spot} is free"),
                    }
                })
                .collect::<Vec<_>>()
                .join(", ")
        };
        line("Job", format!("Waiting for {}: {why}", waiting.job));
    }
    if let Some((door, _)) = passages
        .gates
        .iter()
        .find(|(_, gate)| gate.queue().any(|who| who == id))
    {
        line(
            "Waiting",
            format!("Its turn through {}", called(engine, door)),
        );
    }
    if let Some(gate) = passages.gates.get(id) {
        let waiting: Vec<_> = gate.queue().map(|who| called(engine, who)).collect();
        line(
            "Through",
            gate.going()
                .map_or("Nobody", |who| called(engine, who))
                .to_string(),
        );
        line(
            "Waiting",
            if waiting.is_empty() {
                "Nobody".to_string()
            } else {
                waiting.join(", ")
            },
        );
    }
    if engine.has_component(id, "JobSpot") {
        let holder = jobs.board.holder(id);
        line(
            "Worker",
            holder.map_or("Nobody".to_string(), |who| called(engine, who).to_string()),
        );
    }
    (!lines.is_empty()).then(|| NpcStatus {
        actor: id.to_string(),
        lines,
        last_seen,
    })
}
