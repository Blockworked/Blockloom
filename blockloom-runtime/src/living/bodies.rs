//! Creatures with bodies. The living world says who they are and which parts
//! they have. Here those become actors with bodies and joints while a player
//! is near, are held against what physics made of them, and walk by the
//! game's own motor. A mind only says where to; getting there is measured.
//!
//! Where a family needs real bodies, a birth or a new part is built first,
//! looked at after physics has run, and only then told to the world. What
//! physics won't have is taken down again, and nobody was born.

#[cfg(test)]
pub(crate) mod tests;
#[cfg(not(any(target_os = "android", target_arch = "wasm32")))]
pub(crate) mod trial;

use super::near::Near;
use super::{Living, lock};
use crate::constraints::Constraints;
use crate::engine::{ActorId, Dimension, Engine, PendingEffects};
use crate::queries::d3::World3;
use crate::vr_player::HeldPairs;
use bevy::prelude::*;
use bevy_rapier3d::prelude as rp;
use blockloom_core::components::ActorComponent;
use blockloom_core::creature::body::{self, JOINT, Making, Wardrobe};
use blockloom_core::creature::mind::{Does, Seen};
use blockloom_core::creature::plan::Pose;
use blockloom_core::creature::recipe::{HoldKind, Recipe, Role};
use blockloom_core::creature::state::{Creature, Wanted};
use blockloom_core::creature::{Plan, body::Limb};
use blockloom_core::living::creatures::BODIES;
use blockloom_core::living::rng::Dice;
use blockloom_core::living::sense::{self, Standing};
use blockloom_core::living::spec::{CommandSpec, StepSpec};
use blockloom_core::living::state::{Outcome, Place};
use blockloom_core::living::{Answer, Id, World as LivingWorld};
use blockloom_core::physics::joints;
use blockloom_core::physics::query::{
    QueryFilter, QueryRequest, QueryService, QueryShape, TriggerPolicy,
};
use blockloom_core::physics::spec::{BodyType, ColliderShape, ColliderSpec, RigidbodySpec};
use blockloom_core::project::Actor;
use blockloom_core::scene::{Mode, Placement, Visual};
use blockloom_core::vm::Effect;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

/// Bodies put together in one step.
const AT_ONCE: usize = 3;
/// Parts on screen at once. Whoever doesn't fit goes on without a body.
const MOST_PIECES: usize = 600;
/// Steps a new body is watched before it counts as sound.
const WATCHED: u64 = 4;
/// Steps after that in which a new body may still settle.
const SETTLES: u64 = 30;
/// Steps between looks at a body that is known.
const AGAIN: u64 = 10;
/// Metres a joint may come apart, and metres a second a new part may go.
const LOOSE: f32 = 0.06;
const WILD: f32 = 25.0;
/// Steps something that fell off lies about when nobody takes it up.
const LIES: u64 = 1200;
/// Steps between looks for whom minds look out for.
const LOOKS: u64 = 10;
/// Metres that count as having got there, past its own width.
const THERE: f32 = 0.9;

/// One part on screen.
#[derive(Debug, Clone)]
struct Piece {
    actor: String,
    number: u64,
}

/// Whether physics holds what the plan says.
#[derive(Debug, Clone, PartialEq)]
enum Sound {
    /// Built at this step and not looked at long enough.
    New(u64),
    Yes,
    No(String),
}

#[derive(Debug, Clone, Default)]
struct Mind {
    mood: usize,
    seconds: f32,
    goal: Option<Vec3>,
    /// Losses there were when this mood began.
    losses: u32,
    /// Seconds it has wanted to get on and hasn't.
    stuck: f32,
    /// Moods so far, so each wander goes somewhere else.
    turns: u64,
}

/// A creature's body on screen.
struct Stand {
    family: String,
    /// The digest of its recipe.
    version: String,
    owner: u64,
    revision: u64,
    plan: Arc<Plan>,
    recipe: Arc<Recipe>,
    pieces: BTreeMap<String, Piece>,
    /// Why some of its parts wear their plain solids, by their paths.
    plain: BTreeMap<String, String>,
    sound: Sound,
    /// Looks in a row that found something wrong, and why a part it has
    /// can't be shown.
    bad: u32,
    short: Option<String>,
    below: f32,
    radius: f32,
    mind: Mind,
    /// Metres walked, for its gait, and how fast it goes.
    walked: f32,
    pace: f32,
    was: Option<Vec3>,
}

/// A body or part built to see whether physics holds it.
struct Trial {
    since: u64,
    of: Of,
    actors: Vec<String>,
}

enum Of {
    Part {
        who: u32,
        path: String,
        plain: Option<String>,
    },
    /// A part that lifts the rest, so the whole body is put together anew
    /// with it.
    Lift {
        who: u32,
        path: String,
        stand: Box<Stand>,
    },
    Birth(Box<Stand>),
}

/// Where a body was, and what it was up to.
#[derive(Clone)]
struct Stood {
    feet: Vec3,
    turn: Quat,
    mind: Mind,
    walked: f32,
}

struct Debris {
    who: u32,
    parts: Vec<(String, u64)>,
    actors: Vec<String>,
    until: u64,
}

#[derive(Default)]
pub(crate) struct Bodies {
    all: BTreeMap<u32, Stand>,
    trials: BTreeMap<u64, Trial>,
    debris: Vec<Debris>,
    /// What physics wouldn't have. It goes in the next step.
    refused: Vec<String>,
    /// Why somebody near has no body.
    pub missing: BTreeMap<u32, String>,
    steps: u64,
    /// Where somebody stood whose body is being put together again.
    stood: BTreeMap<u32, Stood>,
    /// Whom minds look out for, by the name they use.
    sought: HashMap<String, Vec<String>>,
    /// The editions and slots it was already told of that they can't be worn.
    told: BTreeSet<(String, String)>,
}

/// One creature on screen, for the editor and tests.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Shown {
    pub who: u32,
    pub mood: String,
    pub actors: Vec<(String, String)>,
    pub trouble: String,
    pub sound: bool,
    pub walked: f32,
}

fn said(why: &Answer) -> Result<(), String> {
    match why {
        Answer::Did(receipt) | Answer::Again(receipt) => match &receipt.outcome {
            Outcome::Done { .. } => Ok(()),
            Outcome::Refused { why, .. } => Err(why.clone()),
            Outcome::Waiting => Err("the world is still busy".into()),
        },
        Answer::Invalid(why) => Err(why.clone()),
        _ => Err("the world wouldn't say".into()),
    }
}

fn tell_world(world: &mut LivingWorld, region: u32, step: StepSpec) -> Result<(), String> {
    let region = world.state().tables.regions.get(region).to_string();
    said(&world.ask(CommandSpec {
        from: BODIES.into(),
        region,
        steps: vec![step],
        ..Default::default()
    }))
}

// The engine's maths and the document's are two versions of one library.
fn pose(at: &Transform) -> Pose {
    Pose {
        at: at.translation.to_array().into(),
        turn: core_turn(at.rotation),
    }
}

fn core_turn(turn: Quat) -> blockloom_core::creature::plan::Quat {
    blockloom_core::creature::plan::Quat::from_array(turn.to_array())
}

/// Half the sides of a part of a plan.
fn half_of(plan: &Plan, at: usize) -> Vec3 {
    plan.parts[at].half().to_array().into()
}

fn losses(creature: &Creature) -> u32 {
    creature.lost.values().sum()
}

impl Bodies {
    pub fn shown(&self) -> Vec<Shown> {
        let stands = self.all.iter().map(|(who, s)| Shown {
            who: *who,
            mood: (s.recipe.mind.moods.get(s.mind.mood))
                .map(|m| m.id.clone())
                .unwrap_or_default(),
            actors: (s.pieces.iter())
                .map(|(path, piece)| (path.clone(), piece.actor.clone()))
                .collect(),
            trouble: match (&s.sound, &s.short) {
                (Sound::No(why), _) | (_, Some(why)) => why.clone(),
                _ => String::new(),
            },
            sound: s.sound == Sound::Yes,
            walked: s.walked,
        });
        let missing = self.missing.iter().map(|(who, why)| Shown {
            who: *who,
            trouble: why.clone(),
            ..Default::default()
        });
        stands.chain(missing).collect()
    }

    /// Adds what bodies on screen are up to.
    pub fn tell(&self, world: &LivingWorld, report: &mut blockloom_core::living::view::Report) {
        let shown: HashMap<String, Shown> = (self.shown().into_iter())
            .map(|s| {
                let id = world.state().entities[s.who as usize].id.short();
                (id.to_string(), s)
            })
            .collect();
        let up_close = (report.person.iter_mut()).filter_map(|p| p.creature.as_mut());
        let lines = (report.families.iter_mut()).flat_map(|f| f.members.iter_mut());
        for line in lines.chain(up_close.map(|c| &mut c.line)) {
            if let Some(shown) = shown.get(&line.id) {
                line.mood.clone_from(&shown.mood);
                line.trouble.clone_from(&shown.trouble);
                line.sound = shown.sound;
            }
        }
        for family in &mut report.families {
            let stands = self.all.values().filter(|s| s.family == family.id);
            let all: BTreeMap<_, _> = stands.flat_map(Stand::plainly).collect();
            family.plain = (all.into_iter())
                .map(|((_, slot), why)| format!("{slot}: {why}"))
                .collect();
        }
        for up_close in (report.person.iter_mut()).filter_map(|p| p.creature.as_mut()) {
            let stand = self.all.iter().find(|(who, _)| {
                world.state().entities[**who as usize].id.short() == up_close.line.id
            });
            let Some((_, stand)) = stand else { continue };
            for part in &mut up_close.parts {
                if let Some(why) = stand.plain.get(&part.path) {
                    part.plain.clone_from(why);
                }
            }
        }
    }

    /// The scene went and took its actors along.
    pub fn forget(&mut self) {
        *self = Self::default();
    }

    /// Everything of ours that is in the world.
    fn actors(&self) -> impl Iterator<Item = &String> {
        let stands = self
            .all
            .values()
            .flat_map(|s| s.pieces.values().map(|p| &p.actor));
        stands
            .chain(self.trials.values().flat_map(|t| &t.actors))
            .chain(self.debris.iter().flat_map(|d| &d.actors))
            .chain(&self.refused)
    }

    pub fn is_empty(&self) -> bool {
        self.actors().next().is_none()
    }
}

impl Stand {
    /// What it can't wear: the edition, the slot, and why.
    fn plainly(&self) -> impl Iterator<Item = ((&str, &str), &String)> {
        self.plain.iter().filter_map(|(path, why)| {
            let part = &self.plan.parts[self.plan.find(path)?];
            let wears = self.recipe.parts[part.part].wears.as_ref()?;
            Some(((&*self.recipe.kit.as_ref()?.digest, &*wears.slot), why))
        })
    }
}

/// Whose body is built, and by which version of its recipe.
#[derive(Clone, Copy)]
struct Whose<'a> {
    family: &'a str,
    name: &'a str,
    version: &'a str,
    recipe: &'a Arc<Recipe>,
    /// Nobody, while it isn't born yet.
    id: Option<(&'a str, u64)>,
}

/// What building one body needs from the running game.
struct Site<'a, 'w, 's> {
    engine: &'a mut Engine,
    commands: &'a mut Commands<'w, 's>,
    service: &'a dyn QueryService,
    wardrobe: &'a dyn Wardrobe,
    ours: std::collections::HashSet<String>,
    /// What fell off and lies about. It gives way.
    debris: Vec<String>,
    /// What the worlds that follow this one are told.
    news: Vec<Effect>,
}

impl Site<'_, '_, '_> {
    fn remove(&mut self, actors: Vec<String>) {
        crate::physics_install::uninstall(self.commands, actors.clone());
        for actor in actors {
            crate::world::forget_actor(self.commands, self.engine, &actor);
            self.news.push(Effect::DeleteActor { actor });
        }
    }

    /// Puts parts into the run together, here and in the worlds that follow.
    fn put(&mut self, new: Vec<Limb>, others: &[Actor]) -> Result<(), String> {
        let (mut actors, mut solids, mut news) = (Vec::new(), Vec::new(), Vec::new());
        for limb in new {
            let actor = limb.actor;
            if let Some(look) = actor.visual().cloned() {
                let (solid, place) = (limb.solid.clone(), actor.placement());
                let made = shown_to_others(&actor.id, &actor.name, look, solid, place).into();
                news.push(Effect::Arrive { made });
            }
            solids.push((actor.id.clone(), limb.solid));
            actors.push(actor);
        }
        crate::world::spawn_together(self.commands, self.engine, Mode::ThreeD, actors, others)?;
        self.engine.arrived.extend(solids);
        self.news.extend(news);
        Ok(())
    }

    fn loose(&self, id: &str) -> bool {
        self.ours.contains(id)
            || self.engine.actor(id).is_some_and(|actor| {
                actor.components.character_controller().is_some()
                    || (actor.components.rigidbody())
                        .is_some_and(|b| b.body_type == BodyType::Dynamic)
            })
    }

    /// The ground at a place, looked for from so far above it.
    fn ground(&self, at: Vec3, up: f32) -> Option<Vec3> {
        Some(self.under(at, up)?.0)
    }

    /// The same, and the actor that is the ground there.
    fn under(&self, at: Vec3, up: f32) -> Option<(Vec3, String)> {
        let hits = self.service.run(
            &QueryRequest::Ray {
                from: (at + Vec3::Y * up).to_array(),
                to: (at - Vec3::Y * 12.0).to_array(),
                all: true,
            },
            &QueryFilter {
                triggers: TriggerPolicy::Ignore,
                ..Default::default()
            },
            16,
        );
        hits.hits
            .iter()
            .filter(|hit| hit.normal[1] > 0.5)
            .find(|hit| !self.loose(hit.body.as_ref().unwrap_or(&hit.actor)))
            .map(|hit| (Vec3::from(hit.point), hit.actor.clone()))
    }

    /// Where a body's feet are, on ground that is there.
    fn stood(&self, stand: &Stand, places: &Query<&Transform, With<ActorId>>) -> Option<Stood> {
        let root = self.engine.entities.get(&stand.pieces.get("")?.actor)?;
        let root = places.get(*root).ok()?;
        Some(Stood {
            feet: root.translation - Vec3::Y * stand.below,
            turn: Quat::from_rotation_y(root.rotation.to_euler(EulerRot::YXZ).0),
            mind: stand.mind.clone(),
            walked: stand.walked,
        })
    }

    /// What is in the way of some parts, if anything. They are taken a bit
    /// slimmer than they are, so touching the ground is no collision.
    fn in_way(&self, plan: &Plan, limbs: &[Limb], own: &[String]) -> Option<String> {
        let filter = QueryFilter {
            triggers: TriggerPolicy::Ignore,
            exclude_actors: own.iter().chain(&self.debris).cloned().collect(),
            ..Default::default()
        };
        limbs.iter().find_map(|limb| {
            let half = (half_of(plan, limb.at) * 0.6).max(Vec3::splat(0.01));
            let stands = body::pose_of(&limb.actor);
            let hits = self.service.run(
                &QueryRequest::Overlap {
                    shape: QueryShape::Box {
                        half: half.to_array(),
                        rotation: stands.turn.to_array(),
                    },
                    at: stands.at.to_array(),
                },
                &filter,
                4,
            );
            hits.hits.iter().find_map(|hit| {
                let id = hit.body.as_ref().unwrap_or(&hit.actor);
                let other = self.engine.actor(id)?;
                Some(format!("{} is in the way", other.name))
            })
        })
    }
}

/// A part as a world sees it that only follows: its look, and the solid it
/// is to bump into, whatever it looks like. What moves it and holds it
/// together stays with the host.
pub(crate) fn shown_to_others(
    id: &str,
    name: &str,
    look: Visual,
    solid: ColliderShape,
    place: Placement,
) -> Actor {
    let mut actor = Actor::new(name, look);
    actor.id = id.to_string();
    actor.components.set_placement(place);
    actor.components.insert(ActorComponent::Rigidbody {
        rigidbody: RigidbodySpec {
            body_type: BodyType::Kinematic,
            ..Default::default()
        },
    });
    actor.components.insert(ActorComponent::Collider {
        collider: ColliderSpec::new(solid),
    });
    actor
}

fn looks(engine: &Engine) -> impl Fn(&str) -> Option<blockloom_core::scene::Visual> + use<'_> {
    move |name: &str| {
        let actors = engine.project.actors.iter();
        let mut found = actors.filter(|a| a.id == name || a.name.eq_ignore_ascii_case(name.trim()));
        found.next()?.visual().cloned()
    }
}

/// Places in the plan somebody has a part at, each with its number.
fn has(creature: &Creature) -> Vec<(usize, u64)> {
    creature
        .parts
        .iter()
        .filter_map(|p| Some((creature.plan.find(&p.path)?, p.number)))
        .collect()
}

/// Puts a whole body together where its feet are to stand. A part's number is
/// 0 while it is on trial.
fn build(
    site: &mut Site,
    whose: Whose,
    plan: &Arc<Plan>,
    parts: &[(usize, u64)],
    feet: Vec3,
    turn: Quat,
    now: u64,
) -> Result<Stand, String> {
    let places: Vec<usize> = parts.iter().map(|(at, _)| *at).collect();
    let limbs = {
        let looks = looks(site.engine);
        Making {
            recipe: whose.recipe,
            plan,
            family: whose.family,
            name: whose.name,
            looks: &looks,
            wardrobe: site.wardrobe,
            version: whose.version,
            who: whose.id,
            numbers: parts,
        }
        .whole(&places, feet.to_array().into(), core_turn(turn))
    };
    if let Some(why) = site.in_way(plan, &limbs, &[]) {
        return Err(why);
    }
    let stance = body::stance(plan, &places);
    let (mut pieces, mut plain) = (BTreeMap::new(), BTreeMap::new());
    for (limb, (_, number)) in limbs.iter().zip(parts) {
        let path = &plan.parts[limb.at].path;
        if let Some(why) = &limb.plain {
            plain.insert(path.clone(), why.clone());
        }
        pieces.insert(
            path.clone(),
            Piece {
                actor: limb.actor.id.clone(),
                number: *number,
            },
        );
    }
    site.put(limbs, &[])?;
    Ok(Stand {
        family: whose.family.to_string(),
        version: whose.version.to_string(),
        owner: 0,
        revision: whose.id.map_or(0, |(_, revision)| revision),
        plan: plan.clone(),
        recipe: whose.recipe.clone(),
        pieces,
        plain,
        sound: Sound::New(now),
        bad: 0,
        short: None,
        below: stance.below,
        radius: stance.radius,
        mind: Mind::default(),
        walked: 0.0,
        pace: 0.0,
        was: None,
    })
}

/// Grows a part onto a body that stands and answers its actor, and why it is
/// plain if it is. Its holder has to stand first. Its number is 0 on trial.
fn attach(
    site: &mut Site,
    stand: &Stand,
    whose: Whose,
    (at, number): (usize, u64),
    places: &Query<&Transform, With<ActorId>>,
) -> Result<(String, Option<String>), String> {
    let plan = &stand.plan;
    let holder = plan.parts[at].parent.expect("a body never loses its first");
    let on = &stand
        .pieces
        .get(&plan.parts[holder].path)
        .ok_or("What it grows on has no body")?
        .actor;
    let live = site
        .engine
        .entities
        .get(on)
        .and_then(|e| places.get(*e).ok())
        .ok_or("What it grows on has no body")?;
    let limb = {
        let looks = looks(site.engine);
        Making {
            recipe: &stand.recipe,
            plan,
            family: whose.family,
            name: whose.name,
            looks: &looks,
            wardrobe: site.wardrobe,
            version: whose.version,
            who: whose.id,
            numbers: &[(at, number)],
        }
        .limb(at, on, pose(live))
    };
    let mut own: Vec<String> = stand.pieces.values().map(|p| p.actor.clone()).collect();
    // A foot in the middle of a step may be in the ground it walks on.
    if let Some(stood) = site.stood(stand, places) {
        own.extend(site.under(stood.feet, 0.5).map(|(_, ground)| ground));
    }
    if let Some(why) = site.in_way(plan, std::slice::from_ref(&limb), &own) {
        return Err(why);
    }
    let mut other = site
        .engine
        .actor(on)
        .cloned()
        .ok_or("What it grows on has no body")?;
    body::stand(&mut other, pose(live));
    let made = (limb.actor.id.clone(), limb.plain.clone());
    site.put(vec![limb], &[other])?;
    Ok(made)
}

/// Brings what is on screen up to what the world says, builds what waits to
/// be looked at, and lets minds walk.
#[allow(clippy::too_many_arguments)]
pub(super) fn stage(
    mut commands: Commands,
    time: Res<Time>,
    dimension: Res<Dimension>,
    queries: World3,
    places: Query<&Transform, With<ActorId>>,
    mut held: ResMut<HeldPairs>,
    mut living: ResMut<Living>,
    mut engine: NonSendMut<Engine>,
    mut effects: ResMut<PendingEffects>,
) {
    if !living.left.is_empty() {
        let left = std::mem::take(&mut living.left);
        crate::physics_install::uninstall(&mut commands, left.clone());
        for actor in left {
            crate::world::forget_actor(&mut commands, &mut engine, &actor);
            effects.0.push(Effect::DeleteActor { actor });
        }
    }
    let Some(open) = &mut living.open else {
        if !held.1.is_empty() {
            held.1.clear();
        }
        return;
    };
    let (bodies, near) = (&mut open.bodies, &open.near);
    if !engine.running || engine.paused || engine.rebuild {
        return;
    }
    let mut world = lock(&open.world);
    if world.creatures().is_none() && bodies.is_empty() {
        return;
    }
    if dimension.0 != Mode::ThreeD {
        // Bodies are 3D. In 2D they live on in the world alone.
        return;
    }
    bodies.steps += 1;
    let service = queries.service();
    let mut site = Site {
        ours: bodies.actors().cloned().collect(),
        debris: bodies
            .debris
            .iter()
            .flat_map(|d| &d.actors)
            .cloned()
            .collect(),
        engine: &mut engine,
        commands: &mut commands,
        service: &service,
        wardrobe: &*open.wardrobe,
        news: Vec::new(),
    };
    site.remove(std::mem::take(&mut bodies.refused));
    let before = bodies.actors().count();
    bodies.sync(&mut world, near, &mut site, &places);
    bodies.trials(&mut world, near, &mut site, &places);
    bodies.sweep(&world, &mut site);
    let seconds = time.delta_secs();
    bodies.think(&mut world, near, &site, &places, seconds, &mut effects);
    // One body never collides with itself.
    if bodies.steps % 8 == 1 || bodies.actors().count() != before || held.1.is_empty() {
        held.1 = bodies.groups();
    }
    effects.0.append(&mut site.news);
    bodies.warn();
    bodies.publish(&world);
}

impl Bodies {
    /// Tells of every look that can't be worn, once for its edition and slot.
    fn warn(&mut self) {
        for stand in self.all.values() {
            for ((edition, slot), why) in stand.plainly() {
                if self.told.insert((edition.to_string(), slot.to_string())) {
                    let why = format!("{} wears plain solids for {slot}: {why}", stand.family);
                    // A page simulates in a worker, which has no log of its own.
                    #[cfg(target_arch = "wasm32")]
                    crate::web::console_error(&why);
                    #[cfg(not(target_arch = "wasm32"))]
                    tracing::warn!("{why}");
                }
            }
        }
    }

    fn groups(&self) -> HashMap<String, Arc<Vec<String>>> {
        let mut out = HashMap::new();
        let mut group = |actors: Vec<String>| {
            let all = Arc::new(actors);
            for actor in all.iter() {
                out.insert(actor.clone(), all.clone());
            }
        };
        for (who, stand) in &self.all {
            let mut actors: Vec<String> = stand.pieces.values().map(|p| p.actor.clone()).collect();
            for trial in self.trials.values() {
                if matches!(&trial.of, Of::Part { who: of, .. } if of == who) {
                    actors.extend(trial.actors.iter().cloned());
                }
            }
            // What fell off is let past the body it was part of.
            for debris in &self.debris {
                if debris.who == *who {
                    actors.extend(debris.actors.iter().cloned());
                }
            }
            group(actors);
        }
        for trial in self.trials.values() {
            if let Of::Birth(stand) | Of::Lift { stand, .. } = &trial.of {
                group(stand.pieces.values().map(|p| p.actor.clone()).collect());
            }
        }
        out
    }

    /// Lets blocks ask who a body on screen is, and which part of them.
    fn publish(&self, world: &LivingWorld) {
        sense::update(|sense| {
            for (who, stand) in &self.all {
                let id = &world.state().entities[*who as usize].id;
                for (path, piece) in &stand.pieces {
                    let part = (!path.is_empty()).then(|| format!("{path}#{}", piece.number));
                    let now = sense.standing.get(&piece.actor);
                    if now.is_some_and(|s| s.owner == stand.owner && s.part == part) {
                        continue;
                    }
                    sense.standing.insert(
                        piece.actor.clone(),
                        Standing {
                            who: id.clone(),
                            owner: stand.owner,
                            part,
                            body: true,
                        },
                    );
                }
            }
        });
    }

    fn drop_stand(&mut self, who: u32, site: &mut Site) {
        if let Some(stand) = self.all.remove(&who) {
            site.remove(stand.pieces.into_values().map(|p| p.actor).collect());
        }
    }

    /// Every actor of ours, when the world they are of goes.
    pub fn leave(&mut self) -> Vec<String> {
        let actors = self.actors().cloned().collect();
        self.forget();
        actors
    }

    fn sync(
        &mut self,
        world: &mut LivingWorld,
        near: &Near,
        site: &mut Site,
        places: &Query<&Transform, With<ActorId>>,
    ) {
        let Some(all) = world.creatures() else {
            let gone: Vec<u32> = self.all.keys().copied().collect();
            for who in gone {
                self.drop_stand(who, site);
            }
            return;
        };
        let s = world.state();
        // Who is near, the nearest region first, as many as there is room for.
        let mut wanted: Vec<(u32, u32)> = Vec::new();
        for who in all.all.keys() {
            // It is being tried with one part more.
            if (self.trials.values()).any(|t| matches!(&t.of, Of::Lift { who: w, .. } if w == who))
            {
                continue;
            }
            let at = match s.entities[*who as usize].place {
                Place::In(at) if near.is_near(at) => at,
                _ => continue,
            };
            wanted.push((*who, at));
        }
        wanted.sort_by_key(|(who, _)| (!self.all.contains_key(who), *who));
        wanted.truncate(near.most);
        let mut pieces = 0;
        wanted.retain(|(who, _)| {
            pieces += all.all[who].parts.len();
            pieces <= MOST_PIECES
        });
        let gone: Vec<u32> = self
            .all
            .keys()
            .copied()
            .filter(|who| !wanted.iter().any(|(w, _)| w == who))
            .collect();
        for who in gone {
            let dead = matches!(s.entities[who as usize].place, Place::Gone(_));
            if dead && let Some(mut stand) = self.all.remove(&who) {
                // The first part goes. The rest falls where it stood.
                let first = stand.pieces.remove("");
                self.fall(who, &stand, stand.pieces.clone(), site);
                site.remove(first.into_iter().map(|p| p.actor).collect());
            } else {
                self.drop_stand(who, site);
            }
        }
        self.missing
            .retain(|who, _| wanted.iter().any(|(w, _)| w == who));
        self.stood
            .retain(|who, _| wanted.iter().any(|(w, _)| w == who));
        let mut left = AT_ONCE;
        for (who, region) in wanted {
            let creature = all.all[&who].clone();
            let entity = &s.entities[who as usize];
            let version = all.version(&creature);
            let lost_actor = self.all.get(&who).is_some_and(|stand| {
                stand
                    .pieces
                    .values()
                    .any(|p| !site.engine.entities.contains_key(&p.actor))
            });
            if lost_actor {
                // The game took some of it away. It is built again whole.
                if let Some(stood) = site.stood(&self.all[&who], places) {
                    self.stood.insert(who, stood);
                }
                self.drop_stand(who, site);
            }
            let whose = Whose {
                family: &all.lines[creature.family as usize].id,
                name: &entity.name,
                version: &version.digest,
                recipe: &version.recipe,
                id: Some((entity.id.short(), creature.revision)),
            };
            if let Some(stand) = self.all.get(&who) {
                let changed = stand.revision != creature.revision
                    || !Arc::ptr_eq(&stand.recipe, &version.recipe)
                    || (stand.short.is_some() && self.steps.is_multiple_of(30));
                if !changed {
                    let stand = self.all.get_mut(&who).expect("just read");
                    stand.owner = entity.owner;
                    continue;
                }
                self.change(who, whose, &creature, site, places);
                if self.all.contains_key(&who) {
                    self.all.get_mut(&who).expect("just read").owner = entity.owner;
                    continue;
                }
            }
            // It waits a moment after it couldn't stand anywhere.
            let again = self.missing.contains_key(&who) && !self.steps.is_multiple_of(30);
            if left == 0 || again {
                continue;
            }
            left -= 1;
            let stood = self.stood.get(&who).cloned();
            let (at, turn) = match &stood {
                Some(stood) => (stood.feet, stood.turn),
                None => near.stands(region, &entity.id),
            };
            let up = if stood.is_some() { 0.5 } else { 4.0 };
            let mut why = "There is no ground where it lives".to_string();
            let mut made = None;
            // A few places round about, before it is given up on.
            for nth in 0..5u8 {
                let off =
                    Quat::from_rotation_y(f32::from(nth) * 2.4) * Vec3::X * 0.8 * f32::from(nth);
                let Some(ground) = site.ground(at + off, up) else {
                    continue;
                };
                match build(
                    site,
                    whose,
                    &creature.plan,
                    &has(&creature),
                    ground,
                    turn,
                    self.steps,
                ) {
                    Ok(stand) => {
                        made = Some(stand);
                        break;
                    }
                    Err(trouble) => why = trouble,
                }
            }
            match made {
                Some(mut stand) => {
                    stand.owner = entity.owner;
                    stand.mind.losses = losses(&creature);
                    if let Some(stood) = stood {
                        (stand.mind, stand.walked) = (stood.mind, stood.walked);
                    }
                    self.stood.remove(&who);
                    self.missing.remove(&who);
                    self.all.insert(who, stand);
                }
                None => {
                    // Not there any more, so next time where it lives.
                    self.stood.remove(&who);
                    self.missing.insert(who, why);
                }
            }
        }
    }

    /// Lets go of parts: their joints to what stays break, and they fall.
    fn fall(&mut self, who: u32, stand: &Stand, gone: BTreeMap<String, Piece>, site: &mut Site) {
        if gone.is_empty() {
            return;
        }
        for (path, piece) in &gone {
            let holder = stand
                .plan
                .find(path)
                .and_then(|at| stand.plan.parts[at].parent)
                .map(|p| stand.plan.parts[p].path.clone());
            if holder.is_none_or(|h| !gone.contains_key(&h)) {
                let _ = joints::run_op(&piece.actor, &format!("break|{JOINT}"), 0.0);
            }
        }
        // Nobody finds them as part of somebody any more.
        sense::update(|sense| {
            for piece in gone.values() {
                sense.standing.remove(&piece.actor);
            }
        });
        let _ = &site;
        self.debris.push(Debris {
            who,
            parts: gone
                .iter()
                .map(|(p, piece)| (p.clone(), piece.number))
                .collect(),
            actors: gone.into_values().map(|p| p.actor).collect(),
            until: self.steps + LIES,
        });
    }

    /// Somebody's body changed: what fell off falls, what grew is added, and
    /// what stayed is left alone.
    fn change(
        &mut self,
        who: u32,
        whose: Whose,
        creature: &Creature,
        site: &mut Site,
        places: &Query<&Transform, With<ActorId>>,
    ) {
        let Some(mut stand) = self.all.remove(&who) else {
            return;
        };
        let gone: Vec<String> = stand
            .pieces
            .iter()
            .filter(|(path, piece)| creature.part(path).is_none_or(|p| p.number != piece.number))
            .map(|(path, _)| path.clone())
            .collect();
        let gone: BTreeMap<String, Piece> = gone
            .into_iter()
            .filter_map(|path| {
                stand.plain.remove(&path);
                stand.pieces.remove_entry(&path)
            })
            .collect();
        self.fall(who, &stand, gone, site);
        let now = has(creature);
        let at: Vec<usize> = now.iter().map(|(at, _)| *at).collect();
        let stance = body::stance(&creature.plan, &at);
        let same = Arc::ptr_eq(&stand.recipe, whose.recipe) && *stand.plan == *creature.plan;
        let root = stand
            .pieces
            .get("")
            .and_then(|p| site.engine.entities.get(&p.actor));
        let Some(root) = root.and_then(|e| places.get(*e).ok()).copied() else {
            site.remove(stand.pieces.into_values().map(|p| p.actor).collect());
            return;
        };
        stand.short = None;
        if same && (stance.below - stand.below).abs() < 0.01 {
            for (at, number) in now {
                let path = &creature.plan.parts[at].path;
                if stand.pieces.contains_key(path) {
                    continue;
                }
                match attach(site, &stand, whose, (at, number), places) {
                    Ok((actor, plain)) => {
                        (stand.pieces).insert(path.clone(), Piece { actor, number });
                        stand.plain.extend(plain.map(|why| (path.clone(), why)));
                        stand.sound = Sound::New(self.steps);
                    }
                    // It has the part all the same. There is no room to show
                    // it here yet.
                    Err(why) => stand.short = Some(why),
                }
            }
            stand.revision = creature.revision;
            self.all.insert(who, stand);
            return;
        }
        // It stands higher or lower now, so it is put together anew on the
        // same feet, facing the same way.
        let feet = root.translation - Vec3::Y * stand.below;
        let turn = Quat::from_rotation_y(root.rotation.to_euler(EulerRot::YXZ).0);
        let old: Vec<String> = stand.pieces.values().map(|p| p.actor.clone()).collect();
        let ground = site.ground(feet, 0.5).unwrap_or(feet);
        let was = (stand.mind.clone(), stand.walked, stand.owner);
        site.remove(old);
        match build(site, whose, &creature.plan, &now, ground, turn, self.steps) {
            Ok(mut next) => {
                (next.mind, next.walked, next.owner) = was;
                self.all.insert(who, next);
            }
            Err(why) => {
                self.missing.insert(who, why);
            }
        }
    }

    /// Builds what waits for a real body, and takes down what nobody waits
    /// for any more.
    fn trials(
        &mut self,
        world: &mut LivingWorld,
        near: &Near,
        site: &mut Site,
        places: &Query<&Transform, With<ActorId>>,
    ) {
        let Some(all) = world.creatures() else { return };
        let over: Vec<u64> = self
            .trials
            .keys()
            .copied()
            .filter(|want| !all.wants.contains_key(want))
            .collect();
        for want in over {
            let trial = self.trials.remove(&want).expect("just listed");
            site.remove(trial.actors);
        }
        let waiting: Vec<(u64, u32, Wanted)> = all
            .wants
            .iter()
            .filter(|(at, want)| !self.trials.contains_key(at) && near.is_near(want.region))
            .map(|(at, want)| (*at, want.region, want.what.clone()))
            .take(AT_ONCE)
            .collect();
        for (at, region, want) in waiting {
            let made = match &want {
                Wanted::Part {
                    who,
                    revision,
                    path,
                } => {
                    let entity = &world.state().entities[*who as usize];
                    let (name, id) = (entity.name.clone(), entity.id.short().to_string());
                    let ready = self
                        .all
                        .get(who)
                        .filter(|s| s.revision == *revision && s.sound == Sound::Yes);
                    // Its own body comes first.
                    let Some(stand) = ready else { continue };
                    let Some(place) = stand.plan.find(path) else {
                        continue;
                    };
                    let whose = Whose {
                        family: &stand.family,
                        name: &name,
                        version: &stand.version,
                        recipe: &stand.recipe,
                        id: Some((&id, *revision)),
                    };
                    let creature = &world.creatures().expect("still there").all[who];
                    let mut with = has(creature);
                    with.push((place, 0));
                    with.sort_unstable();
                    let lone: Vec<usize> = with.iter().map(|(at, _)| *at).collect();
                    let lifts = body::stance(&stand.plan, &lone).below - stand.below;
                    if lifts.abs() >= 0.01 {
                        let Some(stood) = site.stood(stand, places) else {
                            continue;
                        };
                        let plan = stand.plan.clone();
                        let (family, version) = (stand.family.clone(), stand.version.clone());
                        let (recipe, owner) = (stand.recipe.clone(), stand.owner);
                        let whose = Whose {
                            family: &family,
                            version: &version,
                            recipe: &recipe,
                            name: &name,
                            id: Some((&id, *revision)),
                        };
                        // Its old body makes room. If the new one fails, it
                        // is put back as it was where it stood.
                        self.drop_stand(*who, site);
                        self.stood.insert(*who, stood.clone());
                        let feet = site.ground(stood.feet, 0.5).unwrap_or(stood.feet);
                        build(site, whose, &plan, &with, feet, stood.turn, self.steps).map(
                            |mut next| {
                                (next.mind, next.walked, next.owner) =
                                    (stood.mind, stood.walked, owner);
                                Trial {
                                    since: self.steps,
                                    actors: next.pieces.values().map(|p| p.actor.clone()).collect(),
                                    of: Of::Lift {
                                        who: *who,
                                        path: path.clone(),
                                        stand: next.into(),
                                    },
                                }
                            },
                        )
                    } else {
                        attach(site, stand, whose, (place, 0), places).map(|(actor, plain)| Trial {
                            since: self.steps,
                            of: Of::Part {
                                who: *who,
                                path: path.clone(),
                                plain,
                            },
                            actors: vec![actor],
                        })
                    }
                }
                Wanted::Birth(born) => {
                    let all = world.creatures().expect("still there");
                    let version = all.at(born.family, born.version);
                    let family = all.lines[born.family as usize].id.clone();
                    let whose = Whose {
                        family: &family,
                        name: &family,
                        version: &version.digest,
                        recipe: &version.recipe,
                        id: None,
                    };
                    let by = born.parents.first().and_then(|p| self.all.get(&p.who));
                    let by = by.and_then(|stand| {
                        let root = &stand.pieces.get("")?.actor;
                        let at = places.get(*site.engine.entities.get(root)?).ok()?;
                        Some(at.translation - Vec3::Y * stand.below)
                    });
                    self.cradle(site, near, region, by, whose, &born.genes)
                }
            };
            match made {
                Ok(trial) => {
                    self.trials.insert(at, trial);
                }
                Err(why) => {
                    let _ = tell_world(world, region, StepSpec::Balk { want: at, why });
                }
            }
        }
    }

    /// A first part by its parent, or where its region is.
    fn cradle(
        &mut self,
        site: &mut Site,
        near: &Near,
        region: u32,
        by: Option<Vec3>,
        whose: Whose,
        genes: &[i64],
    ) -> Result<Trial, String> {
        let plan = Arc::new(Plan::grown(whose.recipe, genes)?);
        let (middle, turn) = near.stands(region, &Id::parse(whose.family)?);
        let mut why = "There is no ground to be born on".to_string();
        for nth in 0..8u8 {
            let round = Quat::from_rotation_y(f32::from(nth) * 2.4) * Vec3::X;
            let at = by.unwrap_or(middle) + round * (1.2 + 0.25 * f32::from(nth));
            // Beside its parent, and not up on a wall there.
            let Some(ground) = site.ground(at, if by.is_some() { 1.0 } else { 4.0 }) else {
                continue;
            };
            match build(site, whose, &plan, &[(0, 0)], ground, turn, self.steps) {
                Ok(stand) => {
                    return Ok(Trial {
                        since: self.steps,
                        actors: stand.pieces.values().map(|p| p.actor.clone()).collect(),
                        of: Of::Birth(stand.into()),
                    });
                }
                Err(trouble) => why = trouble,
            }
        }
        Err(why)
    }

    /// Clears away what fell off, once it was taken up or lay long enough.
    fn sweep(&mut self, world: &LivingWorld, site: &mut Site) {
        let now = self.steps;
        let mut gone = Vec::new();
        self.debris.retain(|debris| {
            let lies = world.creatures().is_some_and(|all| {
                all.remains.values().any(|r| {
                    r.who == debris.who && r.parts.iter().any(|p| debris.parts.contains(p))
                })
            });
            // Something that never held anything just fades with time.
            let kept = now < debris.until && (lies || now + LIES < debris.until + 120);
            if !kept {
                gone.extend(debris.actors.iter().cloned());
            }
            kept
        });
        if !gone.is_empty() {
            site.remove(gone);
        }
    }
}

// ─── Minds ──────────────────────────────────────────────────────────────────

struct Senses<'a> {
    mind: &'a Mind,
    walks: bool,
    here: Vec3,
    reach: f32,
    near: &'a dyn Fn(&str) -> Option<f32>,
    holds: &'a dyn Fn(&str) -> Option<i64>,
    losses: u32,
    roles: &'a dyn Fn(Role) -> bool,
}

impl Seen for Senses<'_> {
    fn seconds(&self) -> f32 {
        self.mind.seconds
    }

    fn arrived(&self) -> Option<bool> {
        let goal = self.mind.goal?;
        let off = goal - self.here;
        Some(Vec2::new(off.x, off.z).length() <= self.reach && off.y.abs() < 2.5)
    }

    fn stuck(&self) -> Option<f32> {
        Some(if self.walks { self.mind.stuck } else { 0.0 })
    }

    fn nearest(&self, who: &str) -> Option<f32> {
        (self.near)(who)
    }

    fn holds(&self, resource: &str) -> Option<i64> {
        (self.holds)(resource)
    }

    fn hurt(&self) -> Option<bool> {
        Some(self.losses > self.mind.losses)
    }

    fn has(&self, role: Role) -> Option<bool> {
        Some((self.roles)(role))
    }
}

impl Bodies {
    /// Whom a name or tag means, as actors.
    fn seek(&mut self, engine: &Engine) {
        self.sought.clear();
        let mut names: Vec<String> = Vec::new();
        for stand in self.all.values() {
            for mood in &stand.recipe.mind.moods {
                use blockloom_core::creature::mind::Cue;
                names.extend(match &mood.does {
                    Does::Go { to } => Some(to.clone()),
                    Does::Flee { from } => Some(from.clone()),
                    Does::Gather => Some(stand.family.clone()),
                    _ => None,
                });
                names.extend(mood.until.iter().filter_map(|u| match &u.cue {
                    Cue::Near { who, .. } | Cue::Clear { who, .. } => Some(who.clone()),
                    _ => None,
                }));
            }
        }
        names.sort_unstable();
        names.dedup();
        if names.is_empty() {
            return;
        }
        let limbs: std::collections::HashSet<&String> = self
            .all
            .values()
            .flat_map(|s| s.pieces.iter().filter(|(p, _)| !p.is_empty()))
            .map(|(_, piece)| &piece.actor)
            .collect();
        for id in engine.entities.keys() {
            let Some(actor) = engine.actor(id) else {
                continue;
            };
            if limbs.contains(id) {
                continue;
            }
            let tags = blockloom_core::machine::spec::tags(actor);
            for name in &names {
                if tags.iter().any(|tag| tag.eq_ignore_ascii_case(name.trim())) {
                    self.sought
                        .entry(name.clone())
                        .or_default()
                        .push(id.clone());
                }
            }
        }
        for name in names {
            self.sought.entry(name).or_default();
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn think(
        &mut self,
        world: &mut LivingWorld,
        near: &Near,
        site: &Site,
        places: &Query<&Transform, With<ActorId>>,
        seconds: f32,
        effects: &mut PendingEffects,
    ) {
        if self.steps % LOOKS == 1 {
            self.seek(site.engine);
        }
        let engine = &*site.engine;
        let stands_at = |id: &str| -> Option<Vec3> {
            Some(places.get(*engine.entities.get(id)?).ok()?.translation)
        };
        let mut told: Vec<(u32, String)> = Vec::new();
        for (who, stand) in &mut self.all {
            let Some(root) = stand.pieces.get("").map(|p| p.actor.clone()) else {
                continue;
            };
            let Some(at) = stands_at(&root) else { continue };
            let here = at - Vec3::Y * stand.below;
            let Some((creature, _)) = world.recipe_of(*who) else {
                continue;
            };
            let now: Vec<usize> = creature.has().collect();
            let lost = losses(creature);
            let speed = body::speed(&stand.plan, &stand.recipe, &now);
            let plan = &stand.plan;
            let recipe = stand.recipe.clone();
            let roles = |role| plan.count(&recipe, role, now.iter().copied()) > 0;
            let holds = |resource: &str| {
                let s = world.state();
                let id = Id::parse(resource).ok()?;
                let resource = s.tables.resources.find(&id)?;
                Some(world.stock(
                    blockloom_core::living::state::Holder::Entity(*who),
                    resource,
                ))
            };
            let sought = &self.sought;
            let nearest = |name: &str| -> Option<(f32, Vec3)> {
                sought
                    .get(name)?
                    .iter()
                    .filter(|id| **id != root)
                    .filter_map(|id| {
                        let at = stands_at(id)?;
                        Some((Vec2::new(at.x - here.x, at.z - here.z).length(), at))
                    })
                    .min_by(|a, b| a.0.total_cmp(&b.0))
            };
            let far = |name: &str| -> Option<f32> {
                sought.get(name)?;
                Some(nearest(name).map_or(f32::INFINITY, |(far, _)| far))
            };
            let Some(mood) = recipe.mind.moods.get(stand.mind.mood) else {
                continue;
            };
            stand.mind.seconds += seconds;
            let walks = mood.does.walks();
            let senses = Senses {
                mind: &stand.mind,
                walks,
                here,
                reach: stand.radius + THERE,
                near: &far,
                holds: &holds,
                losses: lost,
                roles: &roles,
            };
            if let Some((line, next)) = recipe.mind.turn(stand.mind.mood, &senses) {
                let tell = &mood.until[line].tell;
                if !tell.is_empty() {
                    told.push((*who, tell.clone()));
                }
                stand.mind = Mind {
                    mood: next,
                    losses: lost,
                    turns: stand.mind.turns + 1,
                    ..Default::default()
                };
            }
            let mood = &recipe.mind.moods[stand.mind.mood];
            let region = match world.state().entities[*who as usize].place {
                Place::In(region) => region,
                _ => continue,
            };
            let home = near.middle(region).unwrap_or(here);
            let goal = match &mood.does {
                Does::Rest => None,
                Does::Home => Some(home),
                Does::Wander { reach } => stand.mind.goal.or_else(|| {
                    let id = world.state().entities[*who as usize].id.stable_hash();
                    let mut dice = Dice::new(id, &[stand.mind.turns, self.steps]);
                    let turn = dice.below(3600) as f32 / 3600.0 * std::f32::consts::TAU;
                    let far = (0.3 + 0.7 * dice.below(1000) as f32 / 1000.0) * *reach as f32;
                    let (y, x) = turn.sin_cos();
                    site.ground(home + Vec3::new(x, 0.0, y) * far, 4.0)
                }),
                Does::Go { to } => nearest(to).map(|(_, at)| at),
                Does::Gather => nearest(&stand.family).map(|(_, at)| at),
                Does::Flee { from } => nearest(from).map(|(_, at)| {
                    let away = (here - at).with_y(0.0).normalize_or(Vec3::X);
                    here + away * 5.0
                }),
            };
            stand.mind.goal = goal;
            let pace = speed * mood.speed as f32 / 100.0;
            let there = goal.is_some_and(|goal| {
                Vec2::new(goal.x - here.x, goal.z - here.z).length() <= stand.radius + THERE * 0.7
            });
            stand.pace = if goal.is_some() && !there { pace } else { 0.0 };
            if let Some(goal) = goal
                && stand.pace > 0.01
                && stand.sound != Sound::New(self.steps)
            {
                // Somebody it goes to stands there already, and may be solid,
                // so it walks up to the near side.
                let to = match mood.does {
                    Does::Go { .. } | Does::Gather => {
                        let off = (here - goal).with_y(0.0);
                        goal + off.clamp_length_max(stand.radius + THERE * 0.5)
                    }
                    _ => goal,
                };
                effects.0.push(Effect::NavigateTo {
                    actor: root,
                    target: to.to_array(),
                    speed: stand.pace,
                });
            }
            // Its muscles follow the ground it really covers.
            if self.steps % 3 == u64::from(who % 3) {
                let stride = (stand.below * 1.6).max(0.3);
                for (path, piece) in &stand.pieces {
                    let Some(at) = plan.find(path) else { continue };
                    let spec = &recipe.parts[plan.parts[at].part];
                    if spec.hold.joint != HoldKind::Hinge {
                        continue;
                    }
                    let much = if stand.pace > 0.01 {
                        body::gait(plan, at, stand.walked, stride) * spec.hold.swing as f32 * 0.7
                    } else {
                        0.0
                    };
                    let _ = joints::run_op(&piece.actor, &format!("target|{JOINT}"), much);
                }
            }
        }
        for (who, signal) in told {
            let s = world.state();
            let Place::In(region) = s.entities[who as usize].place else {
                continue;
            };
            let id = s.entities[who as usize].id.to_string();
            let region = s.tables.regions.get(region).to_string();
            let answer = world.ask(CommandSpec {
                from: BODIES.into(),
                region,
                who: id,
                steps: vec![StepSpec::Signal {
                    signal,
                    after: "0".into(),
                    to: String::new(),
                    about: "them".into(),
                    amount: "0".into(),
                }],
                ..Default::default()
            });
            if let Err(why) = said(&answer) {
                super::report("", &why);
            }
        }
    }
}

// ─── After physics ──────────────────────────────────────────────────────────

type Placed<'w, 's> = Query<
    'w,
    's,
    (
        &'static Transform,
        Has<rp::RapierRigidBodyHandle>,
        &'static rp::RigidBody,
        Option<&'static rp::Velocity>,
        Option<&'static Children>,
    ),
    With<ActorId>,
>;

type Jointed<'w, 's> =
    Query<'w, 's, (&'static rp::ImpulseJoint, Has<rp::RapierImpulseJointHandle>)>;

/// Holds a body against what physics really made of it.
struct Look<'a, 'w, 's> {
    engine: &'a Engine,
    placed: &'a Placed<'w, 's>,
    colliders: &'a Query<'w, 's, (), With<rp::RapierColliderHandle>>,
    joints: &'a Jointed<'w, 's>,
    constraints: Option<&'a Constraints>,
}

impl Look<'_, '_, '_> {
    /// One part, and the joint that holds it to the actor it should hang on.
    fn part(&self, actor: &str, holder: Option<&str>, hinge: bool) -> Result<(), String> {
        let entity = |id: &str| self.engine.entities.get(id).copied();
        let me = entity(actor).ok_or("it isn't there")?;
        let (at, body, kind, velocity, children) =
            self.placed.get(me).map_err(|_| "it has no body")?;
        if !body {
            return Err("physics has no body for it".into());
        }
        let solid = children.is_some_and(|c| c.iter().any(|c| self.colliders.contains(c)))
            || self.colliders.contains(me);
        if !solid {
            return Err("physics has no solid for it".into());
        }
        if !at.translation.is_finite() || !at.rotation.is_finite() {
            return Err("it is nowhere".into());
        }
        let Some(holder) = holder else {
            return if *kind == rp::RigidBody::KinematicPositionBased {
                Ok(())
            } else {
                Err("its first part isn't moved by its motor".into())
            };
        };
        if *kind != rp::RigidBody::Dynamic {
            return Err("it isn't a loose body".into());
        }
        if velocity.is_some_and(|v| v.linear.length() > WILD) {
            return Err("it was thrown off".into());
        }
        let on = entity(holder).ok_or("what it hangs on isn't there")?;
        let held = self
            .constraints
            .and_then(|c| c.held(actor, JOINT))
            .ok_or("it has no joint")?;
        let (joint, known) = self
            .joints
            .get(held.entity)
            .map_err(|_| "its joint isn't there")?;
        // Rapier's first body is the target and the second the holder of the
        // constraint. Both ends have to be the ones that were meant.
        if !known || held.broken || joint.parent != on || held.target != Some(holder) {
            return Err("its joint holds it to something else".into());
        }
        let raw = &joint.data.as_ref().raw;
        let (a, b) = (
            Vec3::from(held.plan.frames.position_b),
            Vec3::from(held.plan.frames.position_a),
        );
        let (one, two) = (raw.local_frame1.translation, raw.local_frame2.translation);
        if (one - a).length() > 1e-3 || (two - b).length() > 1e-3 {
            return Err("its joint sits in another place".into());
        }
        if hinge && !(held.spec.motor.max_force > 0.0 && held.spec.motor.max_force.is_finite()) {
            return Err("its muscle has no limit".into());
        }
        let Ok((under, ..)) = self.placed.get(on) else {
            return Err("what it hangs on has no body".into());
        };
        let gap = (at.translation + at.rotation * b) - (under.translation + under.rotation * a);
        if gap.length() > LOOSE {
            return Err(format!("its joint came {:.2} m apart", gap.length()));
        }
        Ok(())
    }

    fn body(&self, stand: &Stand) -> Result<(), String> {
        for (path, piece) in &stand.pieces {
            let at = stand.plan.find(path).ok_or("it has a part too many")?;
            let part = &stand.plan.parts[at];
            let spec = &stand.recipe.parts[part.part];
            let holder = match part.parent {
                None => None,
                Some(parent) => Some(
                    stand
                        .pieces
                        .get(&stand.plan.parts[parent].path)
                        .ok_or("a part hangs on nothing")?
                        .actor
                        .as_str(),
                ),
            };
            self.part(&piece.actor, holder, spec.hold.joint == HoldKind::Hinge)
                .map_err(|why| format!("{}: {why}", spec.title()))?;
        }
        Ok(())
    }
}

/// Looks at every body after physics has run. New ones are let into the
/// world, or taken down.
#[allow(clippy::too_many_arguments)]
pub(super) fn measure(
    time: Res<Time<Fixed>>,
    mut living: ResMut<Living>,
    engine: NonSend<Engine>,
    constraints: Option<Res<Constraints>>,
    placed: Placed,
    colliders: Query<(), With<rp::RapierColliderHandle>>,
    joints: Jointed,
) {
    let Some(open) = &mut living.open else { return };
    let bodies = &mut open.bodies;
    if bodies.is_empty() || !engine.running || engine.paused || engine.rebuild {
        return;
    }
    let seconds = time.timestep().as_secs_f32();
    let mut remove: Vec<String> = Vec::new();
    {
        let look = Look {
            engine: &engine,
            placed: &placed,
            colliders: &colliders,
            joints: &joints,
            constraints: constraints.as_deref(),
        };
        for stand in bodies.all.values_mut() {
            let root = stand
                .pieces
                .get("")
                .and_then(|p| engine.entities.get(&p.actor));
            if let Some((at, ..)) = root.and_then(|e| placed.get(*e).ok()) {
                let went = stand
                    .was
                    .map_or(0.0, |was| (at.translation - was).with_y(0.0).length());
                stand.was = Some(at.translation);
                // A body put somewhere else didn't walk there.
                if went < 1.0 {
                    stand.walked += went;
                }
                if stand.pace > 0.01 && went < stand.pace * seconds * 0.15 {
                    stand.mind.stuck += seconds;
                } else if went > 0.0 {
                    stand.mind.stuck = 0.0;
                }
            }
            let since = match stand.sound {
                Sound::New(since) if bodies.steps < since + WATCHED => continue,
                Sound::New(since) => Some(since),
                _ if bodies.steps.is_multiple_of(AGAIN) => None,
                _ => continue,
            };
            match look.body(stand) {
                Ok(()) => (stand.sound, stand.bad) = (Sound::Yes, 0),
                Err(why) => {
                    stand.bad += 1;
                    // One jolt isn't a body that comes apart.
                    if since.map_or(stand.bad >= 3, |s| bodies.steps >= s + SETTLES) {
                        stand.sound = Sound::No(why);
                    }
                }
            }
        }
        let due: Vec<u64> = bodies
            .trials
            .iter()
            .filter(|(_, trial)| bodies.steps >= trial.since + WATCHED)
            .map(|(at, _)| *at)
            .collect();
        let mut world = lock(&open.world);
        for at in due {
            let trial = &bodies.trials[&at];
            let region = world
                .creatures()
                .and_then(|all| all.wants.get(&at))
                .map(|w| w.region);
            let Some(region) = region else {
                remove.extend(bodies.trials.remove(&at).expect("just listed").actors);
                continue;
            };
            let held = match &trial.of {
                Of::Birth(stand) | Of::Lift { stand, .. } => look.body(stand),
                Of::Part { who, path, .. } => match bodies.all.get(who) {
                    None => Err("Its body is gone".to_string()),
                    Some(stand) => {
                        let place = stand.plan.find(path).expect("it was built from this");
                        let part = &stand.plan.parts[place];
                        let holder = part.parent.map(|p| &stand.plan.parts[p].path);
                        let holder = holder.and_then(|p| stand.pieces.get(p));
                        let hinge = stand.recipe.parts[part.part].hold.joint == HoldKind::Hinge;
                        match holder {
                            Some(on) => look.part(&trial.actors[0], Some(&on.actor), hinge),
                            None => Err("What it grew on is gone".into()),
                        }
                    }
                },
            };
            if held.is_err() && bodies.steps < trial.since + SETTLES {
                continue;
            }
            let trial = bodies.trials.remove(&at).expect("just listed");
            if let Err(why) = held {
                let _ = tell_world(&mut world, region, StepSpec::Balk { want: at, why });
                remove.extend(trial.actors);
                continue;
            }
            let next = world.state().entities.len() as u32;
            if tell_world(&mut world, region, StepSpec::Admit { want: at }).is_err() {
                // Something changed while it was looked at. Nothing was paid.
                remove.extend(trial.actors);
                let _ = tell_world(
                    &mut world,
                    region,
                    StepSpec::Balk {
                        want: at,
                        why: "It wasn't the same any more".into(),
                    },
                );
                continue;
            }
            match trial.of {
                Of::Part { who, path, plain } => {
                    let Some((creature, _)) = world.recipe_of(who) else {
                        continue;
                    };
                    let (Some(stand), Some(part)) =
                        (bodies.all.get_mut(&who), creature.part(&path))
                    else {
                        remove.extend(trial.actors);
                        continue;
                    };
                    stand.revision = creature.revision;
                    let piece = Piece {
                        actor: trial.actors[0].clone(),
                        number: part.number,
                    };
                    stand.plain.extend(plain.map(|why| (path.clone(), why)));
                    stand.pieces.insert(path, piece);
                }
                Of::Lift {
                    who,
                    path,
                    mut stand,
                } => {
                    let Some((creature, _)) = world.recipe_of(who) else {
                        remove.extend(trial.actors);
                        continue;
                    };
                    stand.revision = creature.revision;
                    if let (Some(piece), Some(part)) =
                        (stand.pieces.get_mut(&path), creature.part(&path))
                    {
                        piece.number = part.number;
                    }
                    stand.sound = Sound::Yes;
                    bodies.stood.remove(&who);
                    bodies.all.insert(who, *stand);
                }
                Of::Birth(mut stand) => {
                    let Some((creature, _)) = world.recipe_of(next) else {
                        remove.extend(trial.actors);
                        continue;
                    };
                    stand.revision = creature.revision;
                    stand.plan = creature.plan.clone();
                    if let (Some(piece), Some(part)) = (stand.pieces.get_mut(""), creature.part(""))
                    {
                        piece.number = part.number;
                    }
                    stand.owner = world.state().entities[next as usize].owner;
                    stand.sound = Sound::Yes;
                    bodies.all.insert(next, *stand);
                }
            }
        }
    }
    bodies.refused.append(&mut remove);
}
