//! The ways between places that aren't walked, read off the actors that mark
//! them each tick: Crossings, moving decks and their stops.

use super::solids::{DeckBox, Solids};
use crate::engine::{ActorId, Engine};
use bevy::prelude::*;
use blockloom_core::nav::agent::{CrossingSpec, MovingDeckSpec, PathfinderSpec};
use blockloom_core::nav::ground::Body;
use blockloom_core::nav::ground::Closed;
use blockloom_core::nav::search::{End, Link, Rules, Zone};
use std::collections::BTreeMap;

/// How far under a marker its floor may be, in metres.
const BELOW: f32 = 3.0;
/// How far from a deck's side its stop may be.
pub(crate) const BESIDE: f32 = 4.0;
/// Places one deck remembers having been.
const TRACK: usize = 128;

/// Which way across a link is, by the actors that mark it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Tie {
    Cross { id: String, back: bool },
    Board { deck: String, stop: String },
    Alight { deck: String, stop: String },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CrossingNow {
    pub spec: CrossingSpec,
    pub from: Vec3,
    pub to: Vec3,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct StopNow {
    pub deck: String,
    pub closed: bool,
    pub at: Vec3,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DeckNow {
    /// What the ground calls it.
    pub number: u16,
    pub spec: MovingDeckSpec,
    pub shape: Option<DeckBox>,
    /// Every place it has been, so nobody waits in its way.
    track: Vec<Zone>,
}

#[derive(Default)]
pub(crate) struct Network {
    ids: BTreeMap<Tie, u32>,
    ties: Vec<Tie>,
    pub crossings: BTreeMap<String, CrossingNow>,
    pub decks: BTreeMap<String, DeckNow>,
    pub stops: BTreeMap<String, StopNow>,
    /// Which stops each deck was found to rest at, by the floor that was
    /// asked, and that floor's revision then.
    pub docks: BTreeMap<(String, String), (Body, u64, bool)>,
    /// Moves when a way across opens, closes or is put elsewhere.
    pub revision: u64,
}

/// A deck's own name: an actor by id or name, or a plugin's moving body.
fn deck_id(engine: &Engine, name: &str, stop: &str) -> Option<String> {
    if name.starts_with(crate::plugin_meshes::PluginBody::PREFIX) {
        return Some(name.to_string());
    }
    who(engine, name, stop)
}

/// The actor a field names, by id or by name.
fn who(engine: &Engine, name: &str, except: &str) -> Option<String> {
    if name.is_empty() {
        return None;
    }
    if engine.entities.contains_key(name) {
        return Some(name.to_string());
    }
    engine.first_named(name, except)
}

/// Close enough to be where it was.
fn same(a: Vec3, b: Vec3) -> bool {
    a.distance_squared(b) < 0.05 * 0.05
}

impl Network {
    /// The decks there are, for whoever sorts out their colliders.
    pub fn deck_ids(engine: &Engine) -> Vec<String> {
        let plugins = engine
            .attached
            .carriers("DeckStop")
            .filter_map(|id| engine.actor(id)?.components.deck_stop())
            .filter(|stop| {
                stop.deck
                    .starts_with(crate::plugin_meshes::PluginBody::PREFIX)
            })
            .map(|stop| stop.deck.clone());
        engine
            .attached
            .carriers("MovingDeck")
            .cloned()
            .chain(plugins)
            .collect()
    }

    pub fn read(
        &mut self,
        engine: &Engine,
        solids: &Solids,
        places: &Query<&Transform, With<ActorId>>,
    ) {
        let place = |id: &str| Some(places.get(*engine.entities.get(id)?).ok()?.translation);
        let mut changed = false;

        let crossings: BTreeMap<String, CrossingNow> = engine
            .attached
            .carriers("Crossing")
            .filter_map(|id| {
                let spec = engine.actor(id)?.components.crossing()?.clone();
                let far = who(engine, &spec.to, id)?;
                Some((
                    id.clone(),
                    CrossingNow {
                        from: place(id)?,
                        to: place(&far)?,
                        spec,
                    },
                ))
            })
            .collect();
        changed |= crossings.len() != self.crossings.len()
            || crossings.iter().any(|(id, now)| {
                self.crossings.get(id).is_none_or(|was| {
                    was.spec != now.spec || !same(was.from, now.from) || !same(was.to, now.to)
                })
            });

        let stops: BTreeMap<String, StopNow> = engine
            .attached
            .carriers("DeckStop")
            .filter_map(|id| {
                let spec = engine.actor(id)?.components.deck_stop()?;
                let deck = deck_id(engine, &spec.deck, id)?;
                solids.deck(&deck)?;
                Some((
                    id.clone(),
                    StopNow {
                        deck,
                        closed: spec.closed,
                        at: place(id)?,
                    },
                ))
            })
            .collect();
        changed |= stops.len() != self.stops.len()
            || stops.iter().any(|(id, now)| {
                self.stops.get(id).is_none_or(|was| {
                    was.deck != now.deck || was.closed != now.closed || !same(was.at, now.at)
                })
            });

        let mut decks: BTreeMap<String, DeckNow> = BTreeMap::new();
        for id in Self::deck_ids(engine) {
            let Some(number) = solids.deck(&id) else {
                continue;
            };
            let spec = engine
                .actor(&id)
                .and_then(|a| a.components.moving_deck())
                .cloned()
                .unwrap_or_default();
            let mut deck = DeckNow {
                number,
                spec,
                shape: solids.boxes.get(&number).copied(),
                track: Vec::new(),
            };
            match self.decks.remove(&id) {
                Some(was) => {
                    changed |= was.spec != deck.spec || was.number != number;
                    deck.track = was.track;
                }
                None => changed = true,
            }
            deck.remember(stops.values().filter(|stop| stop.deck == id));
            decks.insert(id, deck);
        }
        changed |= !self.decks.is_empty();

        (self.crossings, self.stops, self.decks) = (crossings, stops, decks);
        if changed {
            self.docks.clear();
            self.revision += 1;
        }
    }

    pub fn tie(&self, link: u32) -> Option<&Tie> {
        self.ties.get(link as usize)
    }

    /// The number a way across goes by, if any search has met it.
    pub fn known(&self, tie: &Tie) -> Option<u32> {
        self.ids.get(tie).copied()
    }

    fn id(&mut self, tie: Tie) -> u32 {
        if let Some(id) = self.ids.get(&tie) {
            return *id;
        }
        let id = self.ties.len() as u32;
        self.ties.push(tie.clone());
        self.ids.insert(tie, id);
        id
    }

    /// Whether the link can still be used at all.
    pub fn open(&self, link: u32) -> bool {
        match self.tie(link) {
            Some(Tie::Cross { id, back }) => self
                .crossings
                .get(id)
                .is_some_and(|c| !c.spec.closed && (!back || c.spec.both_ways)),
            Some(Tie::Board { deck, stop } | Tie::Alight { deck, stop }) => {
                self.decks.contains_key(deck)
                    && self
                        .stops
                        .get(stop)
                        .is_some_and(|s| !s.closed && s.deck == *deck)
            }
            None => false,
        }
    }

    /// Where a body waits for a deck at `stop`: the marked place, moved out
    /// of the way the deck itself takes.
    pub fn landing(&self, stop: &str, body: &Body) -> Option<[f32; 3]> {
        let stop = self.stops.get(stop)?;
        let deck = self.decks.get(&stop.deck)?;
        let mut at = stop.at.to_array();
        for _ in 0..4 {
            let Some(zone) = deck.track.iter().map(|zone| wide(zone, body)).find(|zone| {
                (0..3)
                    .step_by(2)
                    .all(|a| (zone.lo[a]..=zone.hi[a]).contains(&at[a]))
            }) else {
                break;
            };
            let (_, axis, to) = [0, 2]
                .into_iter()
                .flat_map(|a| [(a, zone.lo[a] - 0.02), (a, zone.hi[a] + 0.02)])
                .map(|(a, to)| ((at[a] - to).abs(), a, to))
                .min_by(|a, b| a.0.total_cmp(&b.0))?;
            at[axis] = to;
        }
        Some(at)
    }

    /// What nobody walks on their own: the decks, and wherever they go.
    pub fn closed(&self, body: &Body) -> Closed {
        Closed {
            decks: self.decks.values().map(|deck| deck.number).collect(),
            shut: self
                .decks
                .values()
                .flat_map(|deck| deck.track.iter().map(|zone| wide(zone, body)))
                .collect(),
        }
    }

    /// What holds for one walker's search now.
    pub fn rules(
        &mut self,
        spec: &PathfinderSpec,
        body: &Body,
        speed: f32,
        able: Able,
        banned: impl Fn(u32) -> bool,
    ) -> Rules {
        let mut links = Vec::new();
        let ways: Vec<(Tie, End, End, f32)> = self
            .crossings
            .iter()
            .filter(|(_, c)| !c.spec.closed && spec.can(&c.spec.needs) && able.takes(&c.spec))
            .flat_map(|(id, c)| {
                let (from, to) = (End::Floor(c.from.to_array()), End::Floor(c.to.to_array()));
                let cross = |back| Tie::Cross {
                    id: id.clone(),
                    back,
                };
                let there = (cross(false), from, to, c.spec.seconds);
                let back = (cross(true), to, from, c.spec.seconds);
                std::iter::once(there).chain(c.spec.both_ways.then_some(back))
            })
            .chain(
                self.stops
                    .iter()
                    .filter(|(_, stop)| able.rides && !stop.closed)
                    .filter_map(|(id, stop)| {
                        let deck = self.decks.get(&stop.deck)?;
                        let at = End::Floor(self.landing(id, body)?);
                        let on = End::Deck(deck.number);
                        let half = deck.spec.seconds * 0.5;
                        let (deck, stop) = (stop.deck.clone(), id.clone());
                        let board = Tie::Board {
                            deck: deck.clone(),
                            stop: stop.clone(),
                        };
                        Some([
                            (board, at, on, half),
                            (Tie::Alight { deck, stop }, on, at, half),
                        ])
                    })
                    .flatten(),
            )
            .collect();
        for (tie, from, to, cost) in ways {
            let id = self.id(tie);
            if !banned(id) {
                links.push(Link { id, from, to, cost });
            }
        }
        let Closed { decks, shut } = self.closed(body);
        Rules {
            speed,
            links,
            shut,
            decks,
            below: BELOW,
            ..Rules::default()
        }
    }
}

/// What a walker's own components let it do.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct Able {
    /// Its motor carries it along with what it stands on.
    pub rides: bool,
    pub jumps: bool,
}

impl Able {
    fn takes(self, crossing: &CrossingSpec) -> bool {
        crossing.kind != blockloom_core::nav::agent::CrossingKind::Jump || self.jumps
    }
}

/// Where a body's middle may not be, for no part of it to be in `zone`.
pub(crate) fn wide(zone: &Zone, body: &Body) -> Zone {
    let room = body.radius;
    Zone {
        lo: [
            zone.lo[0] - room,
            zone.lo[1] - body.height,
            zone.lo[2] - room,
        ],
        hi: [zone.hi[0] + room, zone.hi[1], zone.hi[2] + room],
    }
}

impl DeckNow {
    /// Notes where the deck is now, and for one that goes up and down the
    /// heights its stops say it will go to.
    fn remember<'a>(&mut self, stops: impl Iterator<Item = &'a StopNow>) {
        let Some(shape) = self.shape else {
            return;
        };
        let (mut lo, mut hi) = (shape.lo, shape.hi);
        for stop in stops {
            let off = (shape.lo - stop.at).max(stop.at - shape.hi).max(Vec3::ZERO);
            if off.x.hypot(off.z) <= BESIDE {
                lo.y = lo.y.min(stop.at.y);
                hi.y = hi.y.max(stop.at.y);
            }
        }
        let middle = (shape.lo + shape.hi) * 0.5;
        let near = (shape.hi - shape.lo).min(Vec3::splat(1e4)) * 0.2 + 0.01;
        let room = self.track.len() < TRACK;
        let was = self.track.iter_mut().find(|zone| {
            let there = (Vec3::from(zone.lo) + Vec3::from(zone.hi)) * 0.5;
            (there.x - middle.x).abs() <= near.x && (there.z - middle.z).abs() <= near.z
        });
        match was {
            Some(zone) => {
                zone.lo = Vec3::from(zone.lo).with_y(zone.lo[1].min(lo.y)).to_array();
                zone.hi = Vec3::from(zone.hi).with_y(zone.hi[1].max(hi.y)).to_array();
            }
            None if room => self.track.push(Zone {
                lo: lo.to_array(),
                hi: hi.to_array(),
            }),
            None => {}
        }
    }
}
