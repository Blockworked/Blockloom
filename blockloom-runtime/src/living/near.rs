//! Who is near, on screen. Actors stand in for people, travellers and crowds
//! while a player is close, and go when nobody is. They are pictures: making
//! one, losing one or never making one changes nothing in the world, and
//! what one asks for only counts while it is still who it was made for.

use crate::engine::{Engine, PendingEffects};
use bevy::prelude::*;
use blockloom_core::living::rng::Dice;
use blockloom_core::living::sense::{self, Standing};
use blockloom_core::living::state::{Event as LivingEvent, Place, Trip, What};
use blockloom_core::living::{Id, World as LivingWorld};
use blockloom_core::physics::motor::MotorOwner;
use blockloom_core::vm::Effect;
use std::collections::{BTreeMap, BTreeSet, HashSet};

/// Fixed steps between looks at who is near.
const EVERY: u64 = 6;
/// Actors made in one look. A whole village coming into sight arrives over a
/// few frames.
const AT_ONCE: usize = 8;
/// Somebody stays until this much further away than they came at.
const LINGER: f32 = 1.15;

/// What an actor stands in for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Part {
    Person(u32),
    /// Region, crowd, and which of it.
    Crowd(u32, u32, u32),
}

#[derive(Debug, Clone)]
pub(crate) struct Lease {
    pub actor: String,
    owner: u64,
    /// Where it is on its way, or where it was put.
    at: Vec3,
    travelling: bool,
    /// The game took the actor away. Nobody takes its place until whoever
    /// it was has moved on or been out of sight.
    lost: bool,
}

/// A region as the scene has it.
struct Spot {
    scene: String,
    center: Vec3,
    radius: f32,
    spread: f32,
}

/// Where the scene has the world's regions and roads.
struct Places {
    spots: Vec<Option<Spot>>,
    /// By route: the points between its ends.
    paths: Vec<Vec<Vec3>>,
    /// A 2D game.
    flat: bool,
}

pub(crate) struct Near {
    places: Places,
    /// By kind: the actor that stands in, if any.
    looks: Vec<String>,
    /// Resource, actor, how many each stands for, the most of them.
    crowds: Vec<(u32, String, i64, u32)>,
    pub most: usize,
    pub leases: BTreeMap<Part, Lease>,
    regions: BTreeSet<u32>,
    /// Wanted and past the limit.
    pub left_out: usize,
    /// The world is still working out the time it was away. Nobody is shown
    /// until it has: they would only be where they used to be.
    waiting: bool,
    steps: u64,
    /// Actors that couldn't be found, said once each.
    missing: HashSet<String>,
}

impl Near {
    pub fn new(world: &LivingWorld, flat: bool) -> Self {
        let spec = world.spec();
        let tables = &world.state().tables;
        let point = |p: &[f32; 3]| Vec3::from_array(*p);
        let mut spots: Vec<Option<Spot>> = Vec::new();
        spots.resize_with(tables.regions.len(), || None);
        for region in &spec.regions {
            if let Some(at) = Id::parse(&region.id)
                .ok()
                .and_then(|id| tables.regions.find(&id))
            {
                spots[at as usize] = Some(Spot {
                    scene: region.scene.trim().to_string(),
                    center: point(&region.center),
                    radius: region.radius.max(0.0),
                    spread: region.spread.max(0.0),
                });
            }
        }
        let mut looks = vec![String::new(); tables.kinds.len()];
        for kind in &spec.kinds {
            if let Some(at) = Id::parse(&kind.id)
                .ok()
                .and_then(|id| tables.kinds.find(&id))
            {
                looks[at as usize] = kind.actor.trim().to_string();
            }
        }
        let mut paths = vec![Vec::new(); tables.routes.len()];
        for route in &spec.routes {
            if let Some(at) = Id::parse(&route.id)
                .ok()
                .and_then(|id| tables.routes.find(&id))
            {
                paths[at as usize] = route.path.iter().map(point).collect();
            }
        }
        let crowds = spec
            .crowds
            .iter()
            .filter(|crowd| !crowd.actor.trim().is_empty())
            .filter_map(|crowd| {
                let resource = tables.resources.find(&Id::parse(&crowd.resource).ok()?)?;
                Some((
                    resource,
                    crowd.actor.trim().to_string(),
                    crowd.each.max(1),
                    crowd.most,
                ))
            })
            .collect();
        Self {
            places: Places { spots, paths, flat },
            looks,
            crowds,
            most: world.limits().near,
            leases: BTreeMap::new(),
            regions: BTreeSet::new(),
            left_out: 0,
            waiting: true,
            steps: 0,
            missing: HashSet::new(),
        }
    }

    pub fn is_near(&self, region: u32) -> bool {
        self.regions.contains(&region)
    }

    /// Where somebody of this region stands to begin with, and which way
    /// they face.
    pub fn stands(&self, region: u32, who: &Id) -> (Vec3, Quat) {
        let hash = who.stable_hash();
        let turn = Dice::new(hash, &[1]).below(3600) as f32 / 3600.0 * std::f32::consts::TAU;
        let at = self.places.spots[region as usize]
            .as_ref()
            .map_or(Vec3::ZERO, |spot| {
                spot.center + self.places.own(spot, hash, 0)
            });
        (at, Quat::from_rotation_y(turn))
    }

    pub fn middle(&self, region: u32) -> Option<Vec3> {
        let spot = self.places.spots.get(region as usize)?.as_ref()?;
        Some(spot.center)
    }

    /// The scene went and took its actors along.
    pub fn forget(&mut self) {
        self.leases.clear();
        self.regions.clear();
        self.steps = 0;
        self.publish(None);
    }

    /// Takes every stand-in off the screen.
    pub fn leave(&mut self, engine: &mut Engine, effects: &mut PendingEffects) {
        let mut asked = crate::script::Asked::default();
        for lease in std::mem::take(&mut self.leases).into_values() {
            if engine.entities.contains_key(&lease.actor) {
                asked.deleted.push((String::new(), lease.actor));
            }
        }
        crate::world::script_lifetimes(engine, &mut asked);
        effects.0.append(&mut asked.effects);
        self.regions.clear();
        self.publish(None);
    }

    pub fn step(
        &mut self,
        world: &LivingWorld,
        part: f64,
        engine: &mut Engine,
        effects: &mut PendingEffects,
        transforms: &Query<&Transform>,
    ) {
        if self.looks.iter().all(String::is_empty)
            && self.crowds.is_empty()
            && world.creatures().is_none()
        {
            return;
        }
        self.waiting &= world.behind() > world.limits().behind;
        if self.waiting {
            return;
        }
        self.steps += 1;
        if self.steps % EVERY == 1 {
            self.look(world, engine, effects, transforms);
        }
        self.walk(world, part, effects);
    }

    /// Moves everybody on the road along it.
    fn walk(&mut self, world: &LivingWorld, part: f64, effects: &mut PendingEffects) {
        let s = world.state();
        for (who, lease) in &mut self.leases {
            let Part::Person(who) = *who else { continue };
            if !lease.travelling || lease.lost {
                continue;
            }
            let Place::Road(id) = s.entities[who as usize].place else {
                continue;
            };
            if let Some((_, trip)) = s.events.trip(id)
                && let Some(at) = self.places.on_road(world, trip, who, part)
                && at != lease.at
            {
                lease.at = at;
                effects.0.push(Effect::GoTo {
                    actor: lease.actor.clone(),
                    position: at.to_array(),
                });
            }
        }
    }

    /// Works out who should be on screen and makes it so.
    fn look(
        &mut self,
        world: &LivingWorld,
        engine: &mut Engine,
        effects: &mut PendingEffects,
        transforms: &Query<&Transform>,
    ) {
        let eyes = eyes(engine, transforms);
        let active = engine.project.active_scene();
        let scene = (active.id.clone(), active.name.clone());
        let here = |spot: &Spot| {
            spot.scene.is_empty()
                || spot.scene == scene.0
                || spot.scene.eq_ignore_ascii_case(&scene.1)
        };
        let sees = |spot: &Spot, at: Vec3, linger: bool| {
            let reach = spot.radius * if linger { LINGER } else { 1.0 };
            spot.radius == 0.0 || eyes.iter().any(|eye| eye.distance(at) <= reach)
        };
        let regions: BTreeSet<u32> = self
            .places
            .spots
            .iter()
            .enumerate()
            .filter_map(|(at, spot)| Some((at as u32, spot.as_ref()?)))
            .filter(|(at, spot)| here(spot) && sees(spot, spot.center, self.regions.contains(at)))
            .map(|(at, _)| at)
            .collect();
        self.regions = regions;

        let s = world.state();
        // Who should be here, where, and whether they are walking.
        let mut wanted: BTreeMap<Part, (Vec3, bool)> = BTreeMap::new();
        for &at in &self.regions {
            let region = &s.regions[at as usize];
            let spot = self.places.spots[at as usize].as_ref().expect("it is near");
            for &who in &region.here {
                let e = &s.entities[who as usize];
                // A creature has a body of its own.
                let grown = world.recipe_of(who).is_some();
                if !self.looks[e.kind as usize].is_empty() && !grown {
                    let place = spot.center + self.places.own(spot, e.id.stable_hash(), 0);
                    wanted.insert(Part::Person(who), (place, false));
                }
            }
            for (i, (resource, _, each, most)) in self.crowds.iter().enumerate() {
                let count =
                    world.stock(blockloom_core::living::state::Holder::Region(at), *resource);
                let count = (count as u64).div_ceil(*each as u64).min(u64::from(*most)) as u32;
                for n in 0..count {
                    let herd = 0x6865_7264 + i as u64;
                    let place = spot.center + self.places.own(spot, herd, u64::from(n) + 1);
                    wanted.insert(Part::Crowd(at, i as u32, n), (place, false));
                }
            }
        }
        for (trip, who) in s.events.iter().filter_map(traveller) {
            if self.looks[s.entities[who as usize].kind as usize].is_empty() {
                continue;
            }
            let Some(at) = self.places.on_road(world, trip, who, 0.0) else {
                continue;
            };
            let standing = self.leases.contains_key(&Part::Person(who));
            let seen = [trip.from, trip.to].iter().any(|end| {
                self.places.spots[*end as usize]
                    .as_ref()
                    .is_some_and(|spot| here(spot) && sees(spot, at, standing))
            });
            if seen {
                wanted.insert(Part::Person(who), (at, true));
            }
        }
        // The nearest go first. Somebody on screen counts as a little nearer,
        // so two at the edge don't take turns.
        let mut order: Vec<(f32, Part)> = wanted
            .iter()
            .map(|(part, (at, _))| {
                let far = eyes
                    .iter()
                    .map(|eye| eye.distance(*at))
                    .fold(f32::INFINITY, f32::min);
                let shown = self.leases.contains_key(part);
                (if shown { far / LINGER } else { far }, *part)
            })
            .collect();
        order.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        self.left_out = order.len().saturating_sub(self.most);
        for (_, part) in order.split_off(order.len() - self.left_out) {
            wanted.remove(&part);
        }

        let mut asked = crate::script::Asked::default();
        let entities = &engine.entities;
        self.leases.retain(|part, lease| {
            // One made this very step has no entity yet, but this only runs
            // every few.
            let standing = entities.contains_key(&lease.actor);
            lease.lost |= !standing;
            if wanted.contains_key(part) {
                return true;
            }
            if standing {
                asked.deleted.push((String::new(), lease.actor.clone()));
            }
            false
        });
        let mut left = AT_ONCE;
        for (_, part) in order {
            let (at, travelling) = wanted[&part];
            let owner = match part {
                Part::Person(who) => s.entities[who as usize].owner,
                Part::Crowd(..) => 0,
            };
            if let Some(lease) = self.leases.get_mut(&part) {
                if lease.lost && lease.owner == owner {
                    continue;
                }
                if !lease.lost {
                    // The same actor goes on with them to where they are now.
                    lease.owner = owner;
                    lease.travelling = travelling;
                    continue;
                }
            }
            if left == 0 {
                continue;
            }
            let actor = match part {
                Part::Person(who) => &self.looks[s.entities[who as usize].kind as usize],
                Part::Crowd(_, crowd, _) => &self.crowds[crowd as usize].1,
            };
            let mut made = crate::script::Asked::default();
            // The scene's own one, not another stand-in made from it.
            let of = engine
                .project
                .actors
                .iter()
                .find(|a| a.id == *actor || a.name.eq_ignore_ascii_case(actor))
                .map(|a| a.id.clone())
                .filter(|id| engine.entities.contains_key(id));
            if let Some(of) = of {
                made.clones.push((String::new(), of));
            } else {
                if self.missing.insert(actor.clone()) {
                    super::report(
                        "",
                        &format!(
                            "Nobody in this scene is called \"{actor}\" to stand in for the living world's people: add that actor, or change the kind's actor"
                        ),
                    );
                }
                continue;
            }
            left -= 1;
            crate::world::script_lifetimes(engine, &mut made);
            for effect in made.effects {
                let Effect::CreateClone { clone, .. } = &effect else {
                    effects.0.push(effect);
                    continue;
                };
                let clone = clone.clone();
                effects.0.push(effect);
                // The one they are made from is usually hidden.
                effects.0.push(Effect::SetVisible {
                    actor: clone.clone(),
                    visible: true,
                });
                effects.0.push(Effect::GoTo {
                    actor: clone.clone(),
                    position: at.to_array(),
                });
                self.leases.insert(
                    part,
                    Lease {
                        actor: clone,
                        owner,
                        at,
                        travelling,
                        lost: false,
                    },
                );
            }
        }
        crate::world::script_lifetimes(engine, &mut asked);
        effects.0.append(&mut asked.effects);
        self.publish(Some(world));
    }

    /// Lets blocks ask who an actor stands in for.
    fn publish(&self, world: Option<&LivingWorld>) {
        sense::update(|sense| {
            sense.standing.clear();
            let Some(world) = world else { return };
            for (part, lease) in &self.leases {
                if let Part::Person(who) = part
                    && !lease.lost
                {
                    sense.standing.insert(
                        lease.actor.clone(),
                        Standing {
                            who: world.state().entities[*who as usize].id.clone(),
                            owner: lease.owner,
                            part: None,
                            body: false,
                        },
                    );
                }
            }
        });
    }
}

impl Places {
    /// How far from a region's center somebody stands, the same every time.
    fn own(&self, spot: &Spot, who: u64, nth: u64) -> Vec3 {
        let mut dice = Dice::new(who, &[nth]);
        let turn = dice.below(3600) as f32 / 3600.0 * std::f32::consts::TAU;
        let far = (dice.below(1000) as f32 / 1000.0).sqrt() * spot.spread;
        let (y, x) = turn.sin_cos();
        let flat = Vec2::new(x, y) * far;
        if self.flat {
            flat.extend(0.0)
        } else {
            Vec3::new(flat.x, 0.0, flat.y)
        }
    }

    /// Where somebody is along their road. They leave from where they stood
    /// and end up where they will stand.
    fn on_road(&self, world: &LivingWorld, trip: &Trip, who: u32, part: f64) -> Option<Vec3> {
        let from = self.spots[trip.from as usize].as_ref()?;
        let to = self.spots[trip.to as usize].as_ref()?;
        let route = &world.state().routes[trip.route as usize];
        let path = &self.paths[trip.route as usize];
        let mut points = vec![from.center];
        if route.from == trip.from {
            points.extend(path);
        } else {
            points.extend(path.iter().rev());
        }
        points.push(to.center);
        let left = world.way_left(trip, part) as f32;
        let who = world.state().entities[who as usize].id.stable_hash();
        Some(
            along(&points, left)
                + self.own(from, who, 0) * left
                + self.own(to, who, 0) * (1.0 - left),
        )
    }
}

/// The point with `left` of a line still to go, 1 to 0.
fn along(points: &[Vec3], left: f32) -> Vec3 {
    let whole: f32 = points.windows(2).map(|p| p[0].distance(p[1])).sum();
    let mut left = left * whole;
    for pair in points.windows(2).rev() {
        let length = pair[0].distance(pair[1]);
        if left <= length && length > 0.0 {
            return pair[1].lerp(pair[0], left / length);
        }
        left -= length;
    }
    points[0]
}

fn traveller(event: &LivingEvent) -> Option<(&Trip, u32)> {
    match &event.what {
        What::Trip(trip) => Some((trip, trip.who?)),
        _ => None,
    }
}

/// Where the players are: anybody with a camera or driven by a player.
fn eyes(engine: &Engine, transforms: &Query<&Transform>) -> Vec<Vec3> {
    let mut ids: BTreeSet<&String> = ["Camera", "PlayerCamera", "CharacterController"]
        .iter()
        .flat_map(|component| engine.attached.carriers(component))
        .collect();
    ids.extend(engine.attached.carriers("CharacterMotor").filter(|id| {
        engine
            .actor(id)
            .and_then(|actor| actor.components.character_motor().cloned())
            .is_some_and(|motor| motor.owner == MotorOwner::Player)
    }));
    ids.into_iter()
        // A creature walks by a controller too, and doesn't look at itself.
        .filter(|id| !blockloom_core::living::sense::is_part(id))
        .filter_map(|id| transforms.get(*engine.entities.get(id)?).ok())
        .map(|transform| transform.translation)
        .collect()
}
