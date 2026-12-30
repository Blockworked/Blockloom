//! Walks every actor with a Pathfinder: over ground read off the real
//! colliders, by the ways across that Crossings mark, and aboard moving
//! decks. `blockloom_core::nav` finds the ways and keeps the lines; this
//! module supplies the world they are found in.
//!
//! An actor without a Pathfinder is no business of it. It walks the level's
//! flat map or the voxel world's own routes, as ever.
//!
//! Once a tick, after whatever asked anyone to walk: [`plan`] settles who is
//! on which deck, gives each walker one [`Step`], and spends a fixed amount
//! of work on the searches under way, oldest first. `walk_controllers` takes
//! the steps through the walkers' own motors. After physics, [`arrive`]
//! counts who really got there.

mod journey;
mod network;
mod solids;

#[cfg(test)]
mod tests;

use crate::engine::{ActorId, Dimension, Engine, PendingEffects};
use crate::simulation::SimStep;
use bevy::prelude::*;
use bevy_rapier3d::prelude as rp;
use blockloom_core::nav::agent::{DeckSense, Progress, RouteSense};
use blockloom_core::nav::deck::{Board, Ride, Rider, Turns};
use blockloom_core::nav::ground::{Body, Ground};
use blockloom_core::nav::search::{Goal, Outcome};
use blockloom_core::physics::{controller, motor};
use blockloom_core::scene::Mode;
use blockloom_core::sense;
use blockloom_core::vm::{Effect, Event};
use journey::{Agent, Around, Journey, Other, Say, within};
use network::{Able, Network};
use solids::{Colliders, Layers, Solids, Walkable};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) use journey::Step;

/// Places all searches together look at in a tick, near a microsecond each.
/// Reading in a tile of new ground counts as many.
const WORK: usize = 750;
/// The most one search gets before the next in line has a turn.
const TURN: usize = 400;
/// Tiles of ground kept for all sizes of body together.
const TILES: usize = 6000;

/// Ticks without being asked anywhere before a walker counts as at rest, and
/// the next ask as a new one.
const IDLE: u64 = 10;

/// The ground as one kind of body walks it.
struct Floor {
    layers: Layers,
    ground: Ground,
}

/// What the searches of one tick came to.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct Work {
    pub searches: usize,
    pub places: usize,
    /// Tiles read in, and tiles sorted into regions.
    pub tiles: u64,
    pub sorted: u64,
    /// In the searches, in following the colliders, and altogether.
    pub micros: u64,
    pub followed: u64,
    pub whole: u64,
}

/// Everyone's way this run.
#[derive(Resource, Default)]
pub(crate) struct Journeys {
    solids: Solids,
    network: Network,
    floors: Vec<Floor>,
    all: BTreeMap<String, Journey>,
    boards: BTreeMap<String, Board>,
    /// The place each rider was given on its deck, from the deck's middle.
    seats: BTreeMap<String, BTreeMap<String, Vec3>>,
    turns: BTreeMap<String, Turns>,
    tick: u64,
    arrivals: u64,
    pub work: Work,
}

impl Journeys {
    /// This tick's step for `actor`, if it finds its own way.
    pub fn step(&self, actor: &str) -> Option<(Step, Vec3)> {
        let journey = self.all.get(actor).filter(|j| j.asked == self.tick)?;
        Some((journey.step, journey.target))
    }

    /// How its way to `goal` stands, once that has been worked out.
    pub fn state(&self, actor: &str, goal: [f32; 3]) -> Option<Progress> {
        let journey = self.all.get(actor)?;
        (journey.asked == self.tick && journey.target == Vec3::from(goal)).then_some(journey.state)
    }

    /// Whether `actor` stands on still ground where it was going, as of this
    /// tick.
    pub fn there(&self, actor: &str) -> bool {
        self.all.get(actor).is_some_and(|j| j.there)
    }

    pub fn follows(&self, actor: &str) -> bool {
        self.all.contains_key(actor)
    }

    /// The walk `actor` is on, from here to its end or the next way across.
    pub fn path(&self, actor: &str) -> Vec<Vec3> {
        self.all.get(actor).map(Journey::path).unwrap_or_default()
    }

    /// The deck or crossing `actor` is busy with, by id.
    pub fn at(&self, actor: &str) -> &str {
        self.all.get(actor).map_or("", Journey::at)
    }

    pub fn latest(&self, actor: &str) -> Option<Progress> {
        self.all.get(actor).map(|j| j.state)
    }

    /// Everyone's turns on the deck `id`, while anyone waits or rides.
    pub fn board(&self, id: &str) -> Option<&Board> {
        self.boards.get(id)
    }

    /// Who is on the crossing `id`, while anyone is.
    pub fn crossing(&self, id: &str) -> Option<impl Iterator<Item = &str>> {
        self.turns.get(id).map(Turns::on)
    }

    fn publish(&self) {
        sense::update_npcs(|npcs| {
            npcs.routes.retain(|id, _| self.all.contains_key(id));
            for (id, journey) in &self.all {
                let now = RouteSense {
                    state: journey.state,
                    arrival: journey.arrival,
                    at: journey.at().to_string(),
                };
                if npcs.routes.get(id) != Some(&now) {
                    npcs.routes.insert(id.clone(), now);
                }
            }
            let decks = self.boards.iter().map(|(id, board)| {
                let stops: Vec<String> = self
                    .network
                    .stops
                    .iter()
                    .filter(|(_, now)| now.deck == *id)
                    .map(|(stop, _)| stop.clone())
                    .collect();
                let wanted = stops.iter().filter(|stop| board.wanted(stop));
                let sense = DeckSense {
                    busy: board.busy(),
                    riders: board.riding().map(str::to_owned).collect(),
                    wanted: wanted.cloned().collect(),
                    stops,
                };
                (id.clone(), sense)
            });
            npcs.decks = decks.collect();
            npcs.crossings = self
                .turns
                .iter()
                .map(|(id, turns)| (id.clone(), turns.on().map(str::to_owned).collect()))
                .collect();
        });
    }

    /// Which floor a body walks, made the first time one like it does.
    fn floor(&mut self, body: Body, layers: Layers) -> usize {
        let found = self
            .floors
            .iter()
            .position(|floor| floor.ground.body == body && floor.layers == layers);
        found.unwrap_or_else(|| {
            self.floors.push(Floor {
                layers,
                ground: Ground::new(body),
            });
            self.floors.len() - 1
        })
    }
}

pub(crate) fn register_simulation(app: &mut App) {
    app.init_resource::<Journeys>()
        .add_systems(Update, forget.after(crate::world::rebuild_world))
        .add_systems(
            FixedUpdate,
            plan.after(SimStep::Lifetimes)
                .after(crate::ai::approach::drive)
                .before(crate::ai::passage::admit)
                .before(SimStep::Common)
                .in_set(crate::world::SimulationSet)
                .run_if(crate::simulation::is_authority),
        )
        .add_systems(
            FixedPostUpdate,
            arrive
                .after(crate::dim3::record_poses)
                .before(crate::ai::approach::arrive)
                .run_if(crate::simulation::is_authority),
        );
}

/// A new run has no ground, no lines and nobody on the way.
fn forget(mut rebuilt: MessageReader<crate::module::WorldRebuilt>, mut journeys: ResMut<Journeys>) {
    if rebuilt.read().count() > 0 {
        *journeys = Journeys::default();
        journeys.publish();
    }
}

/// The body a Pathfinder walks with, or `None` when it has none that stands
/// upright.
fn body_of(
    spec: &controller::CharacterControllerSpec,
    finder: &blockloom_core::nav::agent::PathfinderSpec,
) -> Option<Body> {
    let up = spec.up_unit(Mode::ThreeD);
    if !spec.enabled || up[1] < 0.999 {
        return None;
    }
    blockloom_core::nav::search::body(
        spec.radius + spec.skin_width + finder.room,
        spec.height,
        spec.step_offset,
        spec.slope_limit,
        finder.drop,
    )
}

/// From an actor's origin down to the soles of its feet.
fn soles(spec: &controller::CharacterControllerSpec) -> Vec3 {
    Vec3::from(spec.center) - Vec3::Y * (spec.height * 0.5 + spec.skin_width)
}

/// The deck a support belongs to: itself, or one it hangs off.
fn deck_under(engine: &Engine, network: &Network, support: &str) -> Option<String> {
    solids::above(engine, support)
        .find(|id| network.decks.contains_key(*id))
        .map(str::to_owned)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn plan(
    mut engine: NonSendMut<Engine>,
    dimension: Res<Dimension>,
    world: Colliders,
    places: Query<&Transform, With<ActorId>>,
    bodies: Query<(&crate::plugin_meshes::PluginBody, &Transform), Without<ActorId>>,
    navmesh: Res<crate::world::NavMesh>,
    walks: Res<crate::ai::approach::Approaches>,
    mut effects: ResMut<PendingEffects>,
    mut journeys: ResMut<Journeys>,
) {
    if !engine.running || engine.paused {
        return;
    }
    if dimension.0 != Mode::ThreeD || !engine.attached.any("Pathfinder") {
        if journeys.tick != 0 {
            *journeys = Journeys::default();
            journeys.publish();
        }
        return;
    }
    let begun = web_time::Instant::now();
    let journeys = &mut *journeys;
    journeys.tick += 1;
    let tick = journeys.tick;
    let mut say: Vec<Say> = Vec::new();
    let mut put: Vec<Effect> = Vec::new();
    {
        let engine = &*engine;
        let rate = engine.project.world.fixed_rate.clamp(1.0, 1000.0);
        let finished: BTreeSet<String> = crate::verbs::calls(&effects, "finish_crossing")
            .filter_map(|(_, args)| Some(args.first()?.as_str()?.to_string()))
            .collect();

        journeys.solids.streamed = streamed_ground(engine);
        let decks = Network::deck_ids(engine);
        journeys
            .solids
            .follow(&world, engine, decks.iter().map(String::as_str));
        let followed = begun.elapsed().as_micros() as u64;
        journeys.network.read(engine, &journeys.solids, &places);
        for floor in &mut journeys.floors {
            for change in &journeys.solids.changes {
                if change.deck {
                    floor.ground.docked(change.lo, change.hi);
                } else {
                    floor.ground.changed(change.lo, change.hi);
                }
            }
            let closed = journeys.network.closed(&floor.ground.body);
            floor.ground.close(closed);
        }

        // The last step asked for is the one that is taken.
        let asks: BTreeMap<&str, ([f32; 3], f32)> = effects
            .0
            .iter()
            .filter_map(|effect| match effect {
                Effect::NavigateTo {
                    actor,
                    target,
                    speed,
                } if engine.has_component(actor, "Pathfinder") => {
                    Some((actor.as_str(), (*target, *speed)))
                }
                _ => None,
            })
            .collect();
        journeys.all.retain(|id, journey| {
            engine.entities.get(id) == Some(&journey.entity)
                && engine.has_component(id, "Pathfinder")
        });
        for journey in journeys.all.values_mut() {
            if tick - journey.asked == IDLE {
                journey.rest();
            }
        }

        let mut others: Vec<Other> = engine
            .attached
            .carriers("CharacterController")
            .filter_map(|id| {
                let actor = engine.actor(id)?;
                let spec = actor.components.character_controller()?;
                let at = places.get(*engine.entities.get(id)?).ok()?.translation;
                Some(Other {
                    id,
                    feet: at + soles(spec),
                    radius: spec.radius,
                    brain: actor.components.brain().is_some(),
                })
            })
            .collect();
        others.sort_by(|a, b| a.feet.x.total_cmp(&b.feet.x));

        let mut agents: Vec<(Agent, usize)> = Vec::new();
        for (id, (target, speed)) in &asks {
            let (Some(actor), Some(entity)) = (engine.actor(id), engine.entities.get(*id)) else {
                continue;
            };
            let Some(finder) = actor.components.pathfinder() else {
                continue;
            };
            let Ok(place) = places.get(*entity) else {
                continue;
            };
            let target = Vec3::from(*target);
            let capsule = actor
                .components
                .character_controller()
                .and_then(|spec| Some((spec, body_of(spec, finder)?)));
            let Some((capsule, body)) = capsule.filter(|_| target.is_finite()) else {
                // It asks in vain, and is told so.
                let agent = Agent {
                    id,
                    entity: *entity,
                    spec: finder,
                    feet: place.translation,
                    origin: Vec3::ZERO,
                    grounded: false,
                    deck: None,
                    speed: 0.0,
                    target,
                    goal: near(target, 0.0),
                    able: Able::default(),
                    separation: 0.0,
                    layer: 1,
                };
                let journey = journeys
                    .all
                    .entry(id.to_string())
                    .or_insert_with(|| Journey::new(&agent, usize::MAX, tick));
                (journey.asked, journey.target) = (tick, target);
                (journey.state, journey.step) = (Progress::NoBody, Step::Hold);
                continue;
            };
            let sole = soles(capsule);
            let feet = place.translation + sole;
            let steers = motor::state_of(id);
            let support = steers.as_ref().and_then(|m| m.support.clone());
            let grounded = match &steers {
                Some(motor) => motor.grounded,
                None => controller::grounded(id).unwrap_or(false),
            };
            let brain = actor.components.brain();
            let agent = Agent {
                id,
                entity: *entity,
                spec: finder,
                feet,
                origin: -sole,
                grounded,
                deck: support
                    .as_deref()
                    .and_then(|support| deck_under(engine, &journeys.network, support)),
                speed: speed.max(0.0),
                target,
                goal: walks
                    .reach(id)
                    .filter(|(goal, _)| Vec3::from(*goal) == target)
                    .map_or_else(|| near(target, body.radius * 1.5), |(_, goal)| goal),
                able: Able {
                    rides: steers.is_some(),
                    jumps: steers.is_some(),
                },
                separation: brain.map_or(0.0, |b| b.separation.max(0.0)),
                layer: brain.map_or(1, |b| b.layer),
            };
            let floor = journeys.floor(body, world.layers_of(id));
            agents.push((agent, floor));
        }

        let poses: BTreeMap<String, Transform> = journeys
            .network
            .decks
            .keys()
            .filter_map(|id| {
                let actor = engine
                    .entities
                    .get(id)
                    .and_then(|entity| places.get(*entity).ok());
                let place = actor.or_else(|| {
                    bodies
                        .iter()
                        .find(|(body, _)| body.0 == *id)
                        .map(|(_, place)| place)
                });
                Some((id.clone(), *place?))
            })
            .collect();

        let Ok(context) = world.context.single() else {
            return;
        };
        let keep = (TILES / journeys.floors.len().max(1)).max(256);
        let areas = &navmesh.settings.areas;
        context.with_query_pipeline(rp::QueryFilter::default(), |found| {
            let pipeline = &found.query_pipeline;
            let Journeys {
                solids,
                network,
                floors,
                all,
                boards,
                seats,
                turns,
                work,
                ..
            } = journeys;
            let mut around = |floor: usize, f: &mut dyn FnMut(&mut Around)| {
                let Floor { layers, ground } = &mut floors[floor];
                ground.keep = keep;
                f(&mut Around {
                    ground,
                    survey: Walkable::new(solids, pipeline, layers),
                    solids,
                    network,
                    boards,
                    seats,
                    turns,
                    others: &others,
                    areas,
                    poses: &poses,
                    tick,
                    rate,
                    finished: &finished,
                });
            };

            // A motor names the last thing it was seen to stand on, which may
            // be a deck it has since walked off onto a landing level with it.
            for (agent, floor) in &mut agents {
                if let Some(deck) = &agent.deck {
                    let mut on = false;
                    around(*floor, &mut |around| {
                        let number = around.network.decks.get(deck).map(|d| d.number);
                        on = number.is_some_and(|n| {
                            around.survey.over(n, agent.feet, &around.ground.body)
                        });
                    });
                    if !on {
                        agent.deck = None;
                    }
                }
            }
            settle_boards(engine, &agents, all, &mut around);
            for (agent, floor) in &agents {
                let journey = all
                    .entry(agent.id.to_string())
                    .or_insert_with(|| Journey::new(agent, *floor, tick));
                journey.ask(agent, *floor, tick);
                around(*floor, &mut |around| {
                    journey.think(agent, around, &mut say);
                });
            }

            let started = web_time::Instant::now();
            *work = Work {
                followed,
                ..Work::default()
            };
            let mut waiting: Vec<(u64, usize)> = agents
                .iter()
                .enumerate()
                .filter_map(|(i, (agent, _))| {
                    let journey = all.get(agent.id)?;
                    journey.search.as_ref()?;
                    Some((journey.since, i))
                })
                .collect();
            waiting.sort_unstable();
            let mut left = WORK;
            for (_, i) in waiting {
                if left == 0 {
                    break;
                }
                let (agent, floor) = &agents[i];
                let journey = all.get_mut(agent.id).expect("just listed");
                around(*floor, &mut |around| {
                    let Some(search) = &mut journey.search else {
                        return;
                    };
                    let places = search.places;
                    let (tiles, sorted) = (around.ground.built, around.ground.sorted);
                    let budget = left.min(TURN);
                    let outcome = search.advance(around.ground, &mut around.survey, budget);
                    let places = search.places.saturating_sub(places);
                    work.searches += 1;
                    work.places += places;
                    work.tiles += around.ground.built - tiles;
                    work.sorted += around.ground.sorted - sorted;
                    left = left.saturating_sub(places.max(50));
                    if outcome != Outcome::Looking {
                        let outcome = unsure(engine, agent, outcome);
                        journey.told(outcome, around.ground, around.network, agent.feet, tick);
                    }
                });
            }
            work.micros = started.elapsed().as_micros() as u64;
            for turns in turns.values_mut() {
                turns.keep(|who| all.get(who).is_some_and(|j| j.crossing().is_some()));
            }
            turns.retain(|id, turns| {
                turns.keep(|who| all.get(who).and_then(Journey::crossing) == Some(id));
                !turns.is_empty()
            });
        });
        for (agent, _) in &agents {
            let Some(journey) = journeys.all.get(agent.id) else {
                continue;
            };
            if let Step::Place(at) = journey.step {
                put.push(Effect::GoTo {
                    actor: agent.id.to_string(),
                    position: at.to_array(),
                });
            }
        }
    }
    effects.0.append(&mut put);
    for Say { actor, message } in say {
        engine.fire(Event::Heard { actor, message });
    }
    journeys.publish();
    journeys.work.whole = begun.elapsed().as_micros() as u64;
}

fn near(target: Vec3, reach: f32) -> Goal {
    Goal::Near {
        at: [target.x, target.z],
        low: target.y,
        high: target.y,
        reach,
    }
}

/// Whether a voxel world loads its ground as it goes.
fn streamed_ground(engine: &Engine) -> bool {
    engine.project.plugin_resources.iter().any(|record| {
        record.plugin == "com.blockworked.voxel"
            && record.payload["solid"] != false
            && record.payload["streamed"] == true
    })
}

/// "No way" over the ground that is there may only mean the voxel world has
/// not loaded the rest.
fn unsure(engine: &Engine, agent: &Agent, outcome: Outcome) -> Outcome {
    if outcome == Outcome::NoWay
        && crate::plugins::voxel_unloaded(engine, agent.id, agent.feet, agent.target)
    {
        return Outcome::Unknown;
    }
    outcome
}

/// Moves every deck's line on by a tick.
fn settle_boards(
    engine: &Engine,
    agents: &[(Agent, usize)],
    all: &BTreeMap<String, Journey>,
    around: &mut dyn FnMut(usize, &mut dyn FnMut(&mut Around)),
) {
    // Who has a ride to make, by deck.
    let mut rides: BTreeMap<&str, Vec<(&Agent, usize, &Journey)>> = BTreeMap::new();
    for (agent, floor) in agents {
        if let Some(journey) = all.get(agent.id)
            && let Some((deck, ..)) = journey.ride()
        {
            rides
                .entry(deck)
                .or_default()
                .push((agent, *floor, journey));
        }
    }
    let Some((_, first)) = agents.first() else {
        return;
    };
    around(*first, &mut |around| {
        around
            .boards
            .retain(|deck, _| rides.contains_key(deck.as_str()));
        around
            .seats
            .retain(|deck, _| rides.contains_key(deck.as_str()));
    });
    if rides.is_empty() {
        return;
    }
    let mut standing: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    around(*first, &mut |around| {
        let body = around.ground.body;
        for other in around.others {
            if let Some(support) = motor::support_of(other.id)
                && let Some(deck) = deck_under(engine, around.network, &support)
                && let Some(number) = around.network.decks.get(&deck).map(|d| d.number)
                && around.survey.over(number, other.feet, &body)
            {
                standing
                    .entry(deck)
                    .or_default()
                    .insert(other.id.to_string());
            }
        }
    });
    for (deck, riders) in rides {
        let floor = riders[0].1;
        around(floor, &mut |around| {
            let stops: BTreeSet<&str> = riders
                .iter()
                .filter_map(|(_, _, journey)| journey.ride())
                .flat_map(|(_, from, to)| from.into_iter().chain([to]))
                .collect();
            let here: BTreeSet<&str> = stops
                .into_iter()
                .filter(|stop| {
                    around.network.stops.get(*stop).is_some_and(|s| !s.closed)
                        && journey::docked(deck, stop, around)
                })
                .collect();
            let number = around.network.decks.get(deck).map(|d| d.number);
            let riders: Vec<Rider> = riders
                .iter()
                .filter_map(|(agent, _, journey)| {
                    let (_, from, to) = journey.ride()?;
                    let on = agent.deck.as_deref() == Some(deck);
                    Some(Rider {
                        id: agent.id,
                        from,
                        to,
                        on,
                        settled: journey.settled(agent, around.poses),
                        clear: !on
                            && agent.grounded
                            && number.is_none_or(|n| {
                                !around.survey.over(n, agent.feet, &around.ground.body)
                            }),
                    })
                })
                .collect();
            let nobody = BTreeSet::new();
            let standing: BTreeSet<&str> = standing
                .get(deck)
                .unwrap_or(&nobody)
                .iter()
                .map(String::as_str)
                .collect();
            let seats = around
                .network
                .decks
                .get(deck)
                .map_or(0, |d| d.spec.riders as usize);
            around
                .boards
                .entry(deck.to_string())
                .or_default()
                .step(&here, seats, &standing, &riders);
            let board = &around.boards[deck];
            if let Some(seats) = around.seats.get_mut(deck) {
                seats.retain(|id, _| {
                    board
                        .ride(id)
                        .is_some_and(|ride| !matches!(ride, Ride::Waiting(_) | Ride::Off))
                });
            }
        });
    }
}

/// Counts whoever physics left where they were going, standing on ground
/// that isn't carrying them anywhere. The one place a Pathfinder arrives.
pub(crate) fn arrive(
    engine: NonSend<Engine>,
    places: Query<(&Transform, Has<crate::engine::Gliding>), With<ActorId>>,
    mut journeys: ResMut<Journeys>,
) {
    if !engine.running || engine.paused || journeys.all.is_empty() {
        return;
    }
    let journeys = &mut *journeys;
    let mut changed = false;
    for (id, journey) in &mut journeys.all {
        if journey.asked != journeys.tick || !journey.there {
            continue;
        }
        let Some(capsule) = engine
            .actor(id)
            .and_then(|a| a.components.character_controller())
        else {
            continue;
        };
        let Ok((place, false)) = places.get(journey.entity) else {
            continue;
        };
        let grounded = motor::state_of(id).map_or_else(
            || controller::grounded(id).unwrap_or(false),
            |motor| motor.grounded,
        );
        let feet = place.translation + soles(capsule);
        journey.there = grounded && within(&journey.goal, feet, capsule.height);
        if journey.there {
            changed |= journey.state != Progress::Arrived;
            journey.state = Progress::Arrived;
            if !journey.counted {
                journeys.arrivals += 1;
                journey.arrival = journeys.arrivals;
                journey.counted = true;
            }
        }
    }
    if changed {
        journeys.publish();
    }
}
