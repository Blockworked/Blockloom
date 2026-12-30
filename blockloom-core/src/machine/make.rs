//! Fits whole machines between places of a scene.
//!
//! It measures what is between two places (a wall with an opening, a gap, a
//! climb), picks something that gets across, puts a lock on it, and builds
//! that out of [`super::kits`] in a copy of the scene. Then it checks the
//! copy the same way anything drawn by hand is checked: the document, the
//! ground round it, every state it can get into, and the way through played
//! by the reducer. Only what passes all of that is offered, and nothing is
//! ever put in a scene until somebody takes it.

use super::check::{bind, compile, digest_of};
use super::kits::{self, Kit, Made, Spot};
use super::solve::{Budget, Tags, Verdict, confirm, solve};
use super::spec::*;
use super::survey::{Block, Ground, look};
use crate::physics::PhysicsSettings;
use crate::project::{Actor, Scene};
use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

/// What holds a crossing shut.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Lock {
    /// A lever.
    Lever,
    /// A button that opens it for a while.
    Timer,
    /// Three buttons, in the right order.
    Order,
    /// A crate on a plate.
    Crate,
    /// A lever, and charge that has to be pumped up first.
    Charge,
    /// Only while the door before it is shut.
    Airlock,
}

impl Lock {
    pub const ALL: [Lock; 6] = [
        Lock::Lever,
        Lock::Timer,
        Lock::Order,
        Lock::Crate,
        Lock::Charge,
        Lock::Airlock,
    ];
}

/// What somebody asks for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Brief {
    pub name: String,
    /// Actors that mark where a player starts, where they get to, and any
    /// places on the way, in order.
    pub places: Vec<String>,
    /// Locks it may use. Empty is all of them.
    pub locks: Vec<Lock>,
    /// The fewest steps it should take to get through.
    pub steps: u32,
    pub seed: u64,
    /// How many to offer.
    pub offers: u32,
}

impl Default for Brief {
    fn default() -> Self {
        Self {
            name: "Machine".into(),
            places: Vec::new(),
            locks: Vec::new(),
            steps: 0,
            seed: 1,
            offers: 3,
        }
    }
}

/// A whole machine that works, and hasn't been put anywhere.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Offer {
    /// Names what is offered. The same brief and seed give the same one.
    pub id: String,
    /// What it is made of, in a sentence.
    pub about: String,
    /// The machine's own actor first, then its parts.
    pub actors: Vec<Actor>,
    pub verdict: Verdict,
    /// Game seconds the way through took when it was played.
    pub seconds: f32,
    /// The scene it was made for, see [`scene_mark`].
    pub made_for: u64,
}

impl Offer {
    pub fn machine(&self) -> Option<&MachineSpec> {
        self.actors.first()?.components.machine()
    }
}

/// Names a scene as it is, so an offer made for another state of it can be
/// turned down.
pub fn scene_mark(actors: &[Actor]) -> u64 {
    let text = serde_json::to_string(actors).unwrap_or_default();
    digest_of(text.as_bytes())
}

/// Puts an offer in the scene it was made for and answers the machine's id.
pub fn take(scene: &mut Scene, offer: &Offer) -> Result<String, String> {
    if scene_mark(&scene.actors) != offer.made_for {
        return Err("The scene changed since this was worked out: ask for it again".into());
    }
    let root = offer
        .actors
        .first()
        .ok_or("There is nothing in this offer")?;
    scene.actors.extend(offer.actors.iter().cloned());
    Ok(root.id.clone())
}

/// Puts a repair in the scene, with whatever it adds near its place. The
/// machine has to be the one it was made for still.
pub fn mend(
    scene: &mut Scene,
    settings: &PhysicsSettings,
    root: &str,
    fix: &super::repair::Fix,
) -> Result<(), String> {
    let actor = scene
        .actor(root)
        .ok_or("That machine isn't in this scene any more")?;
    let now = actor
        .components
        .machine()
        .ok_or("That actor is no machine any more")?;
    if (super::check::digest(now), now.revision) != fix.made_for {
        return Err("The machine changed since this was worked out: look for repairs again".into());
    }
    let (bound, _) = bind(now, actor, &scene.actors);
    let name = actor.name.clone();
    let revision = now.revision + 1;
    let ground = Ground::of(&scene.actors, settings);
    let mut site = Site {
        scene: scene.clone(),
        settings,
        ground: &ground,
        root: root.to_string(),
        name,
        machine: fix.machine.clone(),
        dice: Dice(revision),
        taken: Vec::new(),
        items: Vec::new(),
        about: Vec::new(),
    };
    for actor in &bound.places {
        if let Some((at, _)) = actor.as_deref().and_then(|a| ground.stands(a)) {
            site.taken.push(Block::new(
                at + Vec3::Y,
                Quat::IDENTITY,
                Vec3::new(0.6, 1.0, 0.6),
            ));
        }
    }
    for (n, add) in fix.adds.iter().enumerate() {
        let at = now.places.iter().position(|p| p.id == add.place);
        let at = at
            .and_then(|i| bound.places[i].as_deref())
            .and_then(|a| ground.stands(a))
            .ok_or_else(|| {
                format!(
                    "{} has no actor to put anything near: give it one",
                    now.title(&add.place)
                )
            })?;
        let feet = ground
            .floor(at.0, 1.5)
            .map_or(at.0, |y| Vec3::new(at.0.x, y, at.0.z));
        let spot = site.room(feet, Vec3::new(0.35, 0.5, 0.35))?;
        let name = format!("{} {}", site.name, add.label.to_lowercase());
        let made = kits::add(
            &mut site.scene,
            &settings.materials,
            root,
            add.kit,
            &name,
            spot,
        )?;
        let new = format!("{}{n}", super::repair::NEW);
        for part in &mut site.machine.parts {
            if part.actor == new {
                part.actor = made.actor.clone();
            }
        }
        let named = site
            .scene
            .actor(&made.actor)
            .map_or(String::new(), |a| a.name.clone());
        for cargo in &mut site.machine.cargo {
            if cargo.actor == new {
                cargo.actor = made.actor.clone();
                // It counts by its name, which may have had to be another.
                let old = std::mem::replace(&mut cargo.counts_as, named.clone());
                for part in &mut site.machine.parts {
                    if let Does::Plate(plate) = &mut part.does {
                        plate.takes = plate.takes.replace(&old, &named);
                    }
                }
            }
        }
    }
    site.machine.revision = revision;
    let mut next = site.scene;
    if let Some(slot) = next
        .actor_mut(root)
        .and_then(|a| a.components.machine_mut())
    {
        *slot = site.machine;
    }
    *scene = next;
    Ok(())
}

// ─── What is between two places ─────────────────────────────────────────────

/// What stands between two places.
#[derive(Debug, Clone, PartialEq)]
pub enum Between {
    /// Nothing. One can walk.
    Open,
    /// An opening in a wall: its middle on the floor, how wide and high it
    /// is, and how thick the wall is.
    Opening {
        spot: Spot,
        wide: f32,
        high: f32,
        thick: f32,
    },
    /// No floor for `far` metres, from its near edge on.
    Gap { spot: Spot, far: f32 },
    /// Up by `rise`, from in front of the ledge. `up` when the second place
    /// is the higher one.
    Climb { spot: Spot, rise: f32, up: bool },
}

const DECK: f32 = 2.4;

fn turn_to(along: Vec3) -> f32 {
    along.x.atan2(along.z).to_degrees()
}

/// Finds out what is between `a` and `b`, both on the floor.
pub fn between(ground: &Ground, a: Vec3, b: Vec3) -> Result<Between, String> {
    let flat = Vec3::new(b.x - a.x, 0.0, b.z - a.z);
    let long = flat.length();
    if long < 1.0 {
        return Err("they are on top of each other: move them apart".into());
    }
    let along = flat / long;
    let high = b.y - a.y;
    if high.abs() > 0.5 {
        return climb(ground, a, b, high);
    }
    if high.abs() > 0.3 {
        return Err(
            "one is a high step above the other: level them, or make it half a metre or more"
                .into(),
        );
    }
    const STEP: f32 = 0.05;
    let count = (long / STEP) as usize;
    let at = |s: f32| a + along * s + Vec3::Y * high * (s / long);
    let floor = |s: f32| ground.floor(at(s), 0.4).is_some();
    let mut gap: Option<(f32, f32)> = None;
    for n in 0..=count {
        let s = n as f32 * STEP;
        if floor(s) {
            continue;
        }
        match &mut gap {
            None => gap = Some((s, s)),
            Some((_, end)) if s - *end < STEP * 1.5 => *end = s,
            Some(_) => {
                return Err("there are several gaps between them: put a place in between".into());
            }
        }
    }
    let walled = |s: f32| ground.in_way(&Block::person(at(s)));
    let gap = gap.filter(|(from, to)| to - from > 0.35);
    let mut wall = None;
    for n in 0..=count {
        let s = n as f32 * STEP;
        if gap.is_some_and(|(from, to)| s > from - 0.4 && s < to + 0.4) {
            continue;
        }
        if let Some(solid) = walled(s) {
            wall = Some((s, solid));
            break;
        }
    }
    let wall = match (gap, wall) {
        (None, None) => narrow(ground, count, STEP, at, along),
        (_, wall) => wall,
    };
    match (gap, wall) {
        (Some(_), Some(_)) => {
            Err("there is a gap and a wall between them: put a place in between".into())
        }
        (None, None) => Ok(Between::Open),
        (Some((from, to)), None) => {
            // The very edges, not where the last look was.
            let edge = |mut there: f32, mut not: f32| {
                for _ in 0..12 {
                    let half = (there + not) / 2.0;
                    if floor(half) {
                        there = half
                    } else {
                        not = half
                    }
                }
                there
            };
            let (from, to) = (edge(from - STEP, from), edge(to + STEP, to));
            Ok(Between::Gap {
                spot: Spot::new(at(from), turn_to(along)),
                far: to - from,
            })
        }
        (None, Some((_, solid))) => opening(ground, a, along, &solid.block.clone())
            .map_err(|why| format!("{} is between them, and {why}", solid.name)),
    }
}

/// Where the way is hemmed in on both sides, and by less than before and
/// after: a doorway one walks straight through.
fn narrow(
    ground: &Ground,
    count: usize,
    step: f32,
    at: impl Fn(f32) -> Vec3,
    along: Vec3,
) -> Option<(f32, &super::survey::Solid)> {
    const FAR: f32 = 7.0;
    let across = Vec3::Y.cross(along);
    let sides: Vec<_> = (0..=count)
        .map(|n| {
            let from = at(n as f32 * step) + Vec3::Y;
            (
                ground.ray(from, across, FAR),
                ground.ray(from, -across, FAR),
            )
        })
        .collect();
    let wide = |n: usize| {
        let far = |hit: &Option<(f32, _)>| hit.as_ref().map_or(FAR, |(far, _)| *far);
        far(&sides[n].0) + far(&sides[n].1)
    };
    let n = (0..=count).min_by(|a, b| wide(*a).total_cmp(&wide(*b)))?;
    let (Some((_, solid)), Some(_)) = &sides[n] else {
        return None;
    };
    let wider = |n: usize, than: f32| wide(n) > than + 0.4;
    let hemmed = wide(n) < FAR && wider(0, wide(n)) && wider(count, wide(n));
    hemmed.then_some((n as f32 * step, *solid))
}

/// The opening nearest to the straight line from `a` to `b` in the wall that
/// `wall` is part of.
fn opening(ground: &Ground, a: Vec3, along: Vec3, wall: &Block) -> Result<Between, String> {
    let sides = [
        (wall.turn * Vec3::X, wall.half.x),
        (wall.turn * Vec3::Z, wall.half.z),
    ];
    let (mut through, thick) = if sides[0].0.dot(along).abs() * sides[1].1.max(0.01)
        > sides[1].0.dot(along).abs() * sides[0].1.max(0.01)
        && sides[0].1 < 3.0
        || sides[1].1 >= 3.0
    {
        sides[0]
    } else {
        sides[1]
    };
    if through.y.abs() > 0.05 || thick >= 3.0 {
        return Err("nothing can be fitted in it: use an upright wall with an opening".into());
    }
    if through.dot(along) < 0.0 {
        through = -through;
    }
    through = Vec3::new(through.x, 0.0, through.z).normalize();
    let across = Vec3::Y.cross(through).normalize();
    // Where the straight line goes through the middle of the wall.
    let s = (wall.at - a).dot(through) / along.dot(through).max(0.05);
    let middle = a + along * s;
    let floor = ground.floor(middle + Vec3::Y * 0.2, 1.0).unwrap_or(a.y);
    let turn = Quat::from_rotation_y(turn_to(through).to_radians());
    let clear = |off: f32, wide: f32, high: f32| {
        let half = Vec3::new(wide / 2.0, (high - 0.06) / 2.0, thick + 0.2);
        let at = middle + across * off;
        let at = Vec3::new(at.x, floor + 0.06 + half.y, at.z);
        ground.clear(&Block::new(at, turn, half))
    };
    let looks = (0..=40).flat_map(|n| [n as f32 * 0.2, n as f32 * -0.2]);
    let Some(off) = looks.into_iter().find(|off| clear(*off, 0.8, 2.0)) else {
        return Err(
            "it has no opening anyone fits through: cut one at least 0.8 m wide and 2 m high"
                .into(),
        );
    };
    let grow = |fits: &dyn Fn(f32) -> bool, most: f32| {
        let mut size = 0.0;
        while size < most && fits(size + 0.1) {
            size += 0.1;
        }
        let mut more = 0.1;
        for _ in 0..6 {
            more /= 2.0;
            if fits(size + more) {
                size += more;
            }
        }
        size
    };
    const MOST: f32 = 6.0;
    let left = grow(&|by| clear(off - by, 0.8, 2.0), MOST);
    let right = grow(&|by| clear(off + by, 0.8, 2.0), MOST);
    let wide = 0.8 + left + right;
    if left >= MOST || right >= MOST {
        // It just ends there, and one walks round.
        return Ok(Between::Open);
    }
    if wide > 7.0 {
        return Err("its opening is wider than 7 m: make it narrower, or put a place in it".into());
    }
    let off = off + (right - left) / 2.0;
    let high = 2.0 + grow(&|by| clear(off, wide - 0.05, 2.0 + by), 2.5);
    let at = middle + across * off;
    let at = Vec3::new(at.x, floor, at.z);
    Ok(Between::Opening {
        spot: Spot::new(at, turn_to(through)),
        wide,
        high,
        thick: thick * 2.0,
    })
}

fn climb(ground: &Ground, a: Vec3, b: Vec3, high: f32) -> Result<Between, String> {
    let (low, top) = if high > 0.0 { (a, b) } else { (b, a) };
    let flat = Vec3::new(top.x - low.x, 0.0, top.z - low.z);
    let (long, along) = (flat.length(), flat.normalize());
    // Back from the top until its floor ends.
    let floor = |s: f32| {
        let at = low + along * s;
        ground.floor(Vec3::new(at.x, top.y, at.z), 0.25).is_some()
    };
    let mut s = long;
    while s > 0.0 && floor(s) {
        s -= 0.02;
    }
    let edge = s - 0.05;
    if edge - DECK < 0.3 {
        return Err(format!(
            "there is no room for a lift before the ledge: keep {:.1} m free in front of it",
            DECK + 0.5
        ));
    }
    let at = low + along * (edge - DECK / 2.0);
    if ground
        .floor(at, 0.3)
        .is_none_or(|y| (y - low.y).abs() > 0.05)
    {
        return Err("the floor in front of the ledge isn't level: a lift needs that".into());
    }
    let rise = top.y - low.y;
    let turn = turn_to(along);
    let shaft = Block::new(
        at + Vec3::Y * (rise + 2.3) / 2.0,
        Quat::from_rotation_y(turn.to_radians()),
        Vec3::new(DECK / 2.0, (rise + 1.7) / 2.0, DECK / 2.0),
    );
    if let Some(solid) = ground.in_way(&shaft) {
        return Err(format!("{} is in the way of a lift: move it", solid.name));
    }
    Ok(Between::Climb {
        spot: Spot::new(at, turn),
        rise: rise - 0.2,
        up: high > 0.0,
    })
}

// ─── Building one ───────────────────────────────────────────────────────────

/// Splitmix, so a seed gives the same machine everywhere.
struct Dice(u64);

impl Dice {
    fn roll(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.roll() % n.max(1) as u64) as usize
    }

    fn pick<T: Copy>(&mut self, from: &[T]) -> T {
        from[self.below(from.len())]
    }
}

/// A machine under construction in a copy of the scene.
struct Site<'a> {
    scene: Scene,
    settings: &'a PhysicsSettings,
    ground: &'a Ground,
    root: String,
    name: String,
    machine: MachineSpec,
    dice: Dice,
    /// Room that is spoken for: things already put down, and ways to walk.
    taken: Vec<Block>,
    /// Only the things, for whoever has to get past them to another.
    items: Vec<Block>,
    about: Vec<String>,
}

impl Site<'_> {
    fn kit(&mut self, kit: Kit, label: &str, spot: Spot) -> Result<(String, Made), String> {
        let name = format!("{} {}", self.name, label.to_lowercase());
        let library = &self.settings.materials;
        let made = kits::add(&mut self.scene, library, &self.root, kit, &name, spot)?;
        let id = kits::join(&mut self.machine, label, &made).unwrap_or_default();
        Ok((id, made))
    }

    /// A free spot for something `half` across, near `feet` and out of the way.
    fn room(&mut self, feet: Vec3, half: Vec3) -> Result<Spot, String> {
        let first = self.dice.below(16);
        for far in [1.5f32, 2.0, 2.5, 3.1, 3.8] {
            for n in 0..16 {
                let turn = (first + n * 5) as f32 * std::f32::consts::TAU / 16.0;
                let at = feet + Vec3::new(turn.sin(), 0.0, turn.cos()) * far;
                let level = self.ground.floor(at, 0.4);
                if level.is_none_or(|y| (y - feet.y).abs() > 0.03) {
                    continue;
                }
                let corners = [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)];
                let whole = corners.iter().all(|(x, z)| {
                    let corner = at + Vec3::new(x * half.x, 0.0, z * half.z);
                    self.ground.floor(corner, 0.4).is_some()
                });
                let block = Block::new(
                    at + Vec3::Y * (half.y + 0.05),
                    Quat::IDENTITY,
                    half + Vec3::new(0.12, 0.0, 0.12),
                );
                // Someone walks up to it from the place, past what is there.
                let short = at + (feet - at).normalize_or_zero() * (half.x + 0.05);
                let path = lane(feet, short, 0.76);
                if whole
                    && self.ground.clear(&block)
                    && self.ground.clear(&path)
                    && !self.taken.iter().any(|t| t.meets(&block))
                    && !self.items.iter().any(|t| t.meets(&path))
                {
                    self.taken.extend([block, path]);
                    self.items.push(block);
                    return Ok(Spot::new(at, 0.0));
                }
            }
        }
        Err("there is no room left round a place: clear some floor there".into())
    }

    /// A control near a place.
    fn control(
        &mut self,
        kit: Kit,
        label: &str,
        place: &str,
        feet: Vec3,
    ) -> Result<String, String> {
        let spot = self.room(feet, Vec3::new(0.25, 0.6, 0.25))?;
        let (id, _) = self.kit(kit, label, spot)?;
        self.at(&id, place);
        Ok(id)
    }

    fn at(&mut self, id: &str, place: &str) {
        match self.machine.part_mut(id).map(|p| &mut p.does) {
            Some(Does::Control(control)) => control.place = place.into(),
            Some(Does::Plate(plate)) => plate.place = place.into(),
            _ => {}
        }
    }

    fn logic(&mut self, label: &str, op: LogicOp, inputs: &[(&str, &str, &str)]) -> String {
        let id = self.machine.fresh_id(label);
        let does = Does::Logic(Logic {
            op,
            ..Logic::default()
        });
        self.machine.parts.push(Part::new(&id, label, "", does));
        for (part, port, to) in inputs {
            self.machine.wire((part, port), (&id, to));
        }
        id
    }

    /// Makes what holds a crossing shut and answers what says it may open.
    fn lock(
        &mut self,
        lock: Lock,
        n: usize,
        (place, feet): (&str, Vec3),
        before: Option<&str>,
        trip: f32,
    ) -> Result<(String, &'static str), String> {
        match lock {
            Lock::Lever | Lock::Charge | Lock::Airlock => {
                let id = self.control(Kit::Lever, &format!("Lever {n}"), place, feet)?;
                if lock != Lock::Airlock {
                    return Ok((id, "on"));
                }
                // The door before needs a way to be shut from this side.
                let before = before.ok_or("an airlock needs a door before it")?;
                let shut =
                    self.control(Kit::Button, &format!("Shut door {}", n - 1), place, feet)?;
                let wire = (self.machine.wires.iter())
                    .position(|w| w.to == End::new(before, "drive"))
                    .ok_or("an airlock needs a door before it")?;
                let from = self.machine.wires.remove(wire).from;
                if !matches!(self.machine.part(&from.part).map(|p| &p.does),
                    Some(Does::Control(c)) if c.press == Press::Toggle)
                {
                    return Err("an airlock needs a lever on the door before it".into());
                }
                // Once pulled it stays open until someone shuts it from here.
                if let Some(Does::Control(control)) =
                    self.machine.part_mut(&from.part).map(|p| &mut p.does)
                {
                    (control.press, control.seconds) = (Press::Pulse, 1.0);
                }
                let latch = self.logic(
                    &format!("Door {} stays", n - 1),
                    LogicOp::Latch,
                    &[(&from.part, &from.port, "set"), (&shut, "on", "reset")],
                );
                self.machine.wire((&latch, "out"), (before, "drive"));
                Ok((id, "on"))
            }
            Lock::Timer => {
                let id = self.control(Kit::Button, &format!("Button {n}"), place, feet)?;
                if let Some(Does::Control(control)) =
                    self.machine.part_mut(&id).map(|p| &mut p.does)
                {
                    control.seconds = trip.ceil();
                }
                Ok((id, "on"))
            }
            Lock::Order => {
                let names = ["Blue", "Red", "Green"];
                let mut order = [0, 1, 2];
                order.rotate_left(self.dice.below(3));
                if self.dice.below(2) == 0 {
                    order.swap(0, 1);
                }
                let mut ids = Vec::new();
                for name in names {
                    let id =
                        self.control(Kit::Button, &format!("{name} button {n}"), place, feet)?;
                    if let Some(Does::Control(control)) =
                        self.machine.part_mut(&id).map(|p| &mut p.does)
                    {
                        control.seconds = 0.5;
                    }
                    ids.push(id);
                }
                let inputs: Vec<(&str, &str, &str)> = order
                    .iter()
                    .map(|i| (ids[*i].as_str(), "on", "in"))
                    .collect();
                let words: Vec<&str> = order.iter().map(|i| names[*i]).collect();
                self.about
                    .push(format!("the order is {}", words.join(", ").to_lowercase()));
                Ok((
                    self.logic(&format!("Order {n}"), LogicOp::Order, &inputs),
                    "out",
                ))
            }
            Lock::Crate => {
                let spot = self.room(feet, Vec3::new(0.6, 0.6, 0.6))?;
                let (plate, _) = self.kit(Kit::Plate { wide: 1.2 }, &format!("Plate {n}"), spot)?;
                self.at(&plate, place);
                let spot = self.room(feet, Vec3::new(0.4, 0.4, 0.4))?;
                let (_, made) = self.kit(Kit::Crate, &format!("Crate {n}"), spot)?;
                let name =
                    (self.scene.actor(&made.actor)).map_or(String::new(), |a| a.name.clone());
                let id = self.machine.fresh_id(&format!("Crate {n}"));
                self.machine.cargo.push(Cargo {
                    id,
                    label: format!("Crate {n}"),
                    actor: made.actor,
                    place: place.into(),
                    counts_as: name.clone(),
                });
                if let Some(Does::Plate(spec)) = self.machine.part_mut(&plate).map(|p| &mut p.does)
                {
                    spec.takes = name;
                }
                Ok((plate, "on"))
            }
        }
    }

    /// Charge that has to be pumped up before `mover` goes to `stop`.
    fn charge(
        &mut self,
        n: usize,
        mover: &str,
        stop: &str,
        place: &str,
        feet: Vec3,
    ) -> Result<(), String> {
        let spot = self.room(feet, Vec3::new(0.45, 0.6, 0.45))?;
        let (tank, _) = self.kit(Kit::Tank, &format!("Tank {n}"), spot)?;
        let pump = self.control(Kit::Button, &format!("Pump {n}"), place, feet)?;
        if let Some(Does::Control(control)) = self.machine.part_mut(&pump).map(|p| &mut p.does) {
            control.seconds = 2.5;
        }
        let spring = self.machine.fresh_id("spring");
        self.machine.parts.push(Part::new(
            &spring,
            "Spring",
            "",
            Does::Store(Store {
                endless: true,
                ..Store::default()
            }),
        ));
        let pipe = self.machine.fresh_id("pipe");
        let flow = Does::Flow(Flow {
            amount: 1,
            seconds: 1.0,
        });
        self.machine.parts.push(Part::new(&pipe, "Pipe", "", flow));
        self.machine.wire((&pump, "on"), (&pipe, "run"));
        self.machine.wire((&spring, "take"), (&pipe, "from"));
        self.machine.wire((&pipe, "to"), (&tank, "fill"));
        self.machine.wire((&tank, "take"), (mover, "power"));
        if let Some(Does::Mover(mover)) = self.machine.part_mut(mover).map(|p| &mut p.does) {
            mover.cost = Cost {
                amount: 2,
                to: vec![stop.into()],
            };
        }
        Ok(())
    }

    /// Buttons that send a deck to either end, from both ends and on it.
    fn calls(
        &mut self,
        n: usize,
        (deck, actor): (&str, &str),
        ends: [(&str, Vec3); 2],
        top: Vec3,
        turn: f32,
    ) -> Result<String, String> {
        let on = self.machine.fresh_id(&format!("on deck {n}"));
        self.machine.places.push(Place {
            id: on.clone(),
            label: format!("Deck {n}"),
            actor: actor.into(),
            on: deck.into(),
        });
        let mut calls = Vec::new();
        for (word, (place, feet)) in ["back", "over"].into_iter().zip(ends) {
            let label = format!("Call {word} {n}");
            calls.push(self.control(Kit::Button, &label, place, feet)?);
        }
        let side = DECK / 2.0 - 0.3;
        for (word, through) in [("Back", -0.5), ("Over", 0.5)] {
            let spot = Spot::new(top, turn);
            let spot = Spot::new(spot.point(side, 0.0, through), turn);
            let (id, made) = self.kit(Kit::Button, &format!("{word} button {n}"), spot)?;
            self.at(&id, &on);
            for part in [&made.actor].into_iter().chain(&made.others) {
                if let Some(button) = self.scene.actor_mut(part) {
                    button.components.set_parent(actor);
                }
            }
            calls.push(id);
        }
        for id in &calls {
            if let Some(Does::Control(control)) = self.machine.part_mut(id).map(|p| &mut p.does) {
                control.seconds = 0.5;
            }
        }
        let back = self.logic(
            &format!("Send back {n}"),
            LogicOp::Any,
            &[(&calls[0], "on", "in"), (&calls[2], "on", "in")],
        );
        let over = self.logic(
            &format!("Send over {n}"),
            LogicOp::Any,
            &[(&calls[1], "on", "in"), (&calls[3], "on", "in")],
        );
        let latch = self.logic(
            &format!("Where deck {n} goes"),
            LogicOp::Latch,
            &[(&over, "out", "set"), (&back, "out", "reset")],
        );
        self.machine.wire((&latch, "out"), (deck, "drive"));
        Ok(on)
    }

    fn way(&mut self, from: &str, to: &str, when: Option<(&str, &str)>) {
        let id = self.machine.fresh_id(&format!("{from} to {to}"));
        self.machine.ways.push(Way {
            id,
            from: from.into(),
            to: to.into(),
            both: true,
            when: when.into_iter().map(|(p, is)| Term::new(p, is)).collect(),
            no_cargo: false,
        });
    }

    /// Keeps the ground from `a` to `b` free of anything put down later.
    fn keep_free(&mut self, a: Vec3, b: Vec3, wide: f32) {
        self.taken.push(lane(a, b, wide));
    }
}

/// The room someone takes up walking from `a` to `b`.
fn lane(a: Vec3, b: Vec3, wide: f32) -> Block {
    let flat = b - a;
    Block::new(
        (a + b) / 2.0 + Vec3::Y,
        Quat::from_rotation_y(turn_to(flat).to_radians()),
        Vec3::new(
            wide / 2.0,
            0.9 + flat.y.abs() / 2.0,
            flat.length().max(0.01) / 2.0,
        ),
    )
}

/// Machines that do what `brief` asks, best first, or why there are none.
pub fn offers(
    scene: &Scene,
    settings: &PhysicsSettings,
    brief: &Brief,
) -> Result<Vec<Offer>, String> {
    if brief.places.len() < 2 {
        return Err("Pick where a player starts and where they get to: two actors or more".into());
    }
    if brief.places.len() > 8 {
        return Err("That is a long way: pick 8 places or fewer".into());
    }
    let ground = Ground::of(&scene.actors, settings);
    // What moves by itself is no part of the ground.
    let loose: HashSet<&str> = scene
        .actors
        .iter()
        .filter(|a| {
            a.components
                .rigidbody()
                .is_some_and(|r| r.body_type != crate::physics::spec::BodyType::Static)
        })
        .map(|a| a.id.as_str())
        .collect();
    let ground = ground.without(|s| loose.contains(s.body.as_str()));
    let mut feet = Vec::new();
    for name in &brief.places {
        let mut found = scene
            .actors
            .iter()
            .filter(|a| a.id == *name || a.name == *name);
        let actor = match (found.next(), found.next()) {
            (Some(actor), None) => actor,
            (Some(_), Some(_)) => {
                return Err(format!(
                    "Several actors are called \"{name}\": give them different names"
                ));
            }
            _ => {
                return Err(format!(
                    "There is no actor \"{name}\" in this scene: pick another"
                ));
            }
        };
        if feet
            .iter()
            .any(|(id, ..): &(String, String, Vec3)| *id == actor.id)
        {
            return Err(format!(
                "{} is in there twice: pick each place once",
                actor.name
            ));
        }
        // The mark itself may be solid, such as a desk or the player.
        let open = ground.without(|s| s.body == actor.id);
        let (at, _) = ground.stands(&actor.id).ok_or("a place went missing")?;
        let stood = open.standing(at).map_err(|why| {
            let more = if ground.unread.is_empty() {
                String::new()
            } else {
                format!(" ({} can't be read here)", ground.unread.join(", "))
            };
            format!("Nobody can stand at {}: {why}{more}", actor.name)
        })?;
        feet.push((actor.id.clone(), actor.name.clone(), stood));
    }
    let mut gaps = Vec::new();
    for pair in feet.windows(2) {
        let marks = [&pair[0].0, &pair[1].0];
        let open = ground.without(|s| marks.contains(&&s.body));
        let found = between(&open, pair[0].2, pair[1].2)
            .map_err(|why| format!("Between {} and {}, {why}", pair[0].1, pair[1].1))?;
        gaps.push(found);
    }
    if gaps.iter().all(|g| *g == Between::Open) {
        return Err(
            "One can simply walk there: pick places with a wall, a gap or a climb between them"
                .into(),
        );
    }
    let locks = if brief.locks.is_empty() {
        Lock::ALL.to_vec()
    } else {
        brief.locks.clone()
    };
    let made_for = scene_mark(&scene.actors);
    let mut whys: BTreeMap<String, usize> = BTreeMap::new();
    let mut found: Vec<(f32, Offer)> = Vec::new();
    let mut seen = HashSet::new();
    let wanted = brief.offers.clamp(1, 6) as usize;
    for n in 0..48u64 {
        let mut dice = Dice(brief.seed.wrapping_mul(0x1_0000_0001).wrapping_add(n));
        dice.roll();
        match one(scene, settings, &ground, brief, &feet, &gaps, &locks, dice) {
            Ok((score, mut offer, kind)) => {
                if !seen.insert(kind) {
                    continue;
                }
                offer.made_for = made_for;
                offer.id = format!("{:08x}-{n}", brief.seed & 0xffff_ffff);
                found.push((score, offer));
                if found.len() >= wanted * 3 {
                    break;
                }
            }
            Err(why) => *whys.entry(why).or_default() += 1,
        }
    }
    if found.is_empty() {
        let why = whys.into_iter().max_by_key(|(_, n)| *n).map(|(why, _)| why);
        return Err(format!(
            "Nothing fits there: {}",
            why.unwrap_or_else(|| "none of the locks go with it".into())
        ));
    }
    found.sort_by(|a, b| b.0.total_cmp(&a.0));
    Ok(found
        .into_iter()
        .take(wanted)
        .map(|(_, offer)| offer)
        .collect())
}

type Stand = (String, String, Vec3);

#[allow(clippy::too_many_arguments)]
fn one(
    scene: &Scene,
    settings: &PhysicsSettings,
    ground: &Ground,
    brief: &Brief,
    feet: &[Stand],
    gaps: &[Between],
    locks: &[Lock],
    dice: Dice,
) -> Result<(f32, Offer, String), String> {
    let name = match brief.name.trim() {
        "" => "Machine",
        name => name,
    };
    let old = scene.actors.len();
    let mut copy = scene.clone();
    let root = copy.add_actor(kits::root(name, feet[0].2, MachineSpec::default()));
    let name = copy
        .actor(&root)
        .map_or(name.to_string(), |a| a.name.clone());
    let mut site = Site {
        scene: copy,
        settings,
        ground,
        root: root.clone(),
        name,
        machine: MachineSpec::default(),
        dice,
        taken: Vec::new(),
        items: Vec::new(),
        about: Vec::new(),
    };
    let mut places = Vec::new();
    for (actor, label, at) in feet {
        let id = site.machine.fresh_id(label);
        site.machine.places.push(Place {
            id: id.clone(),
            label: label.clone(),
            actor: actor.clone(),
            on: String::new(),
        });
        places.push(id);
        site.taken.push(Block::new(
            *at + Vec3::Y,
            Quat::IDENTITY,
            Vec3::new(0.6, 1.0, 0.6),
        ));
    }
    site.machine.start = places[0].clone();
    site.machine.goal = vec![Term::new(places.last().expect("two or more"), "here")];
    for (n, gap) in gaps.iter().enumerate() {
        let (a, b) = (feet[n].2, feet[n + 1].2);
        match gap {
            Between::Opening { spot, .. } => {
                let middle = Vec3::from(spot.at);
                site.keep_free(a, middle, 1.4);
                site.keep_free(middle, b, 1.4);
            }
            Between::Open => site.keep_free(a, b, 1.4),
            Between::Gap { spot, far } => {
                site.keep_free(a, spot.point(0.0, 0.0, 0.0), 1.8);
                site.keep_free(spot.point(0.0, 0.0, *far), b, 1.8);
            }
            Between::Climb { spot, up, .. } => {
                let (low, top) = if *up { (a, b) } else { (b, a) };
                let edge = spot.point(0.0, 0.0, DECK / 2.0);
                site.keep_free(low, spot.point(0.0, 0.0, -DECK / 2.0), 1.8);
                site.keep_free(Vec3::new(edge.x, top.y, edge.z), top, 1.8);
            }
        }
    }
    let mut kinds = Vec::new();
    let mut last_door: Option<String> = None;
    for (i, gap) in gaps.iter().enumerate() {
        let n = i + 1;
        let (here, there) = (places[i].clone(), places[i + 1].clone());
        let (a, b) = (feet[i].2, feet[i + 1].2);
        let can = |lock: &Lock| match lock {
            Lock::Airlock => matches!(gap, Between::Opening { .. }) && last_door.is_some(),
            // A deck takes too long to catch, and a bridge would turn under
            // whoever is on it.
            Lock::Timer => matches!(gap, Between::Opening { .. }),
            _ => true,
        };
        let fits: Vec<Lock> = locks.iter().copied().filter(can).collect();
        if *gap == Between::Open {
            site.way(&here, &there, None);
            last_door = None;
            kinds.push("walk".to_string());
            continue;
        }
        if fits.is_empty() {
            return Err("none of the locks you allow goes with what is there: allow more".into());
        }
        let lock = site.dice.pick(&fits);
        let walk = (b - a).length() / 3.0;
        let (mover, stop, port) = match gap {
            Between::Open => unreachable!("handled above"),
            Between::Opening {
                spot,
                wide,
                high,
                thick,
            } => {
                let swing = *wide <= 2.6 && site.dice.below(2) == 0;
                let id = if swing {
                    let open = site.dice.pick(&[88.0, -88.0]);
                    let kit = Kit::Door {
                        wide: *wide,
                        high: *high,
                        open,
                    };
                    site.kit(kit, &format!("Door {n}"), *spot)?.0
                } else {
                    let side = site.dice.pick(&[1.0, -1.0]);
                    let run = (wide + 0.25) * site.dice.pick(&[1.0, -1.0]);
                    let at = spot.point(0.0, 0.0, side * (thick / 2.0 + 0.11));
                    let kit = Kit::Gate {
                        wide: wide + 0.3,
                        high: *high,
                        run,
                    };
                    site.kit(kit, &format!("Gate {n}"), Spot::new(at, spot.turn))?
                        .0
                };
                site.way(&here, &there, Some((&id, "open")));
                kinds.push(if swing { "door" } else { "gate" }.to_string());
                (id, "open", "drive")
            }
            Between::Gap { spot, far } => {
                let bridge = *far < DECK + 1.2 || (*far <= 10.0 && site.dice.below(2) == 0);
                if bridge {
                    let long = far - 0.1;
                    let middle = spot.point(0.0, 0.0, far / 2.0);
                    let kit = Kit::Turntable {
                        long,
                        wide: 1.8,
                        open: 90.0,
                    };
                    let (id, _) =
                        site.kit(kit, &format!("Bridge {n}"), Spot::new(middle, spot.turn))?;
                    site.way(&here, &there, Some((&id, "across")));
                    kinds.push("bridge".to_string());
                    (id, "across", "drive")
                } else {
                    let run = far - DECK - 0.1;
                    let start = spot.point(0.0, 0.0, DECK / 2.0 + 0.05);
                    let kit = Kit::Platform {
                        wide: DECK,
                        deep: DECK,
                        run,
                    };
                    let (id, made) =
                        site.kit(kit, &format!("Platform {n}"), Spot::new(start, spot.turn))?;
                    let deck = site.calls(
                        n,
                        (&id, &made.actor),
                        [(&here, a), (&there, b)],
                        start,
                        spot.turn,
                    )?;
                    site.way(&here, &deck, Some((&id, "near")));
                    site.way(&deck, &there, Some((&id, "far")));
                    kinds.push("platform".to_string());
                    (id, "far", "allow")
                }
            }
            Between::Climb { spot, rise, up } => {
                let kit = Kit::Lift {
                    wide: DECK,
                    deep: DECK,
                    rise: *rise,
                };
                let (id, made) = site.kit(kit, &format!("Lift {n}"), *spot)?;
                let half = Vec3::new(DECK / 2.0, 1.5, DECK / 2.0);
                site.taken
                    .push(Block::new(spot.point(0.0, 1.5, 0.0), spot.quat(), half));
                let ends = if *up {
                    [(&*here, a), (&*there, b)]
                } else {
                    [(&*there, b), (&*here, a)]
                };
                let top = spot.point(0.0, 0.2, 0.0);
                let deck = site.calls(n, (&id, &made.actor), ends, top, spot.turn)?;
                site.way(ends[0].0, &deck, Some((&id, "down")));
                site.way(&deck, ends[1].0, Some((&id, "up")));
                kinds.push("lift".to_string());
                (id, "up", "allow")
            }
        };
        let trip = walk
            + 3.0
            + site.machine.part(&mover).map_or(0.0, |p| match &p.does {
                Does::Mover(m) => m.seconds(m.stops[1].at - m.stops[0].at),
                _ => 0.0,
            });
        let (from, out) = site.lock(lock, n, (&here, a), last_door.as_deref(), trip)?;
        site.machine.wire((&from, out), (&mover, port));
        if lock == Lock::Charge {
            site.charge(n, &mover, stop, &here, a)?;
        }
        if lock == Lock::Airlock
            && let Some(before) = &last_door
        {
            let shut = |part: &str| Term {
                not: true,
                ..Term::new(part, "closed")
            };
            let id = site.machine.fresh_id(&format!("airlock {n}"));
            site.machine.rules.push(Rule {
                id,
                label: "One door at a time".into(),
                never: vec![shut(before), shut(&mover)],
            });
        }
        kinds.push(format!("{lock:?}").to_lowercase());
        last_door = matches!(gap, Between::Opening { .. })
            .then(|| (mover, lock))
            .filter(|(_, lock)| matches!(lock, Lock::Lever | Lock::Charge))
            .map(|(door, _)| door);
    }
    site.machine.wants.push(Want::NeverStuck);
    if brief.steps > 0 {
        site.machine
            .wants
            .push(Want::AtLeast { steps: brief.steps });
    }
    let Site {
        mut scene,
        machine,
        mut about,
        ..
    } = site;
    if let Some(slot) = scene
        .actor_mut(&root)
        .and_then(|a| a.components.machine_mut())
    {
        *slot = machine.clone();
    }
    let verdict = judge(&scene, settings, &root, &machine)?;
    let steps = verdict.0.steps.len();
    about.insert(0, tell_kinds(&kinds));
    // Longer is better up to what was asked for, and variety always is.
    let kinds_used: HashSet<&String> = kinds.iter().collect();
    let score =
        kinds_used.len() as f32 * 2.0 - (steps as f32 - brief.steps.max(6) as f32).abs() * 0.1;
    let offer = Offer {
        id: String::new(),
        about: about.join("; "),
        actors: scene.actors.split_off(old),
        verdict: verdict.0,
        seconds: verdict.1,
        made_for: 0,
    };
    Ok((score, offer, kinds.join("+")))
}

fn tell_kinds(kinds: &[String]) -> String {
    let words: Vec<String> = kinds
        .chunks(2)
        .map(|pair| match pair {
            [what, lock] if what != "walk" => format!(
                "a {what} {}",
                match lock.as_str() {
                    "lever" => "on a lever",
                    "timer" => "that shuts again",
                    "order" => "behind three buttons",
                    "crate" => "held by a crate on a plate",
                    "charge" => "that needs charge",
                    _ => "that waits for the door before it",
                }
            ),
            _ => String::new(),
        })
        .filter(|w| !w.is_empty())
        .collect();
    let mut text = words.join(", then ");
    if let Some(first) = text.get_mut(0..1) {
        first.make_ascii_uppercase();
    }
    text
}

/// Seconds a person takes for each step, by how far apart things are.
pub fn pace(
    spec: &MachineSpec,
    bound: &super::check::Bound,
    ground: &Ground,
) -> impl Fn(&Step) -> f32 {
    let at: Vec<(String, Vec3)> = (spec.places.iter().zip(&bound.places))
        .filter_map(|(p, actor)| Some((p.id.clone(), ground.stands(actor.as_deref()?)?.0)))
        .collect();
    let ways: Vec<(String, f32)> = (spec.ways.iter())
        .map(|w| {
            let find = |id: &str| at.iter().find(|(p, _)| p == id).map(|(_, at)| *at);
            let far = match (find(&w.from), find(&w.to)) {
                (Some(a), Some(b)) => Vec3::new(a.x - b.x, 0.0, a.z - b.z).length(),
                _ => 4.0,
            };
            (w.id.clone(), far)
        })
        .collect();
    move |step| match step {
        Step::Walk { way, .. } => {
            let far = ways
                .iter()
                .find(|(id, _)| id == way)
                .map_or(4.0, |(_, far)| *far);
            far / 3.0 + 0.4
        }
        Step::Take { .. } | Step::Put { .. } => 2.0,
        _ => 1.2,
    }
}

/// Everything that is checked about a machine before it is offered.
pub fn judge(
    scene: &Scene,
    settings: &PhysicsSettings,
    root: &str,
    machine: &MachineSpec,
) -> Result<(Verdict, f32), String> {
    let first = |troubles: Vec<super::Trouble>| troubles.into_iter().find(|t| !t.warning);
    let (plan, _) = compile(machine).map_err(|t| first(t).map_or(String::new(), |t| t.message))?;
    let actor = scene.actor(root).ok_or("the machine went missing")?;
    let (bound, troubles) = bind(machine, actor, &scene.actors);
    if let Some(trouble) = first(troubles) {
        return Err(trouble.message);
    }
    if let Some(trouble) = first(look(machine, &bound, &scene.actors, settings)) {
        return Err(trouble.message);
    }
    let tags = Tags::of(machine);
    let verdict = solve(&plan, tags.clone(), Budget::default());
    if !verdict.holds() {
        let why = first(verdict.troubles(&plan));
        return Err(why.map_or("nobody can say whether it works".into(), |t| t.message));
    }
    let ground = Ground::of(&scene.actors, settings);
    let played = confirm(
        &plan,
        &tags,
        &verdict.steps,
        &pace(machine, &bound, &ground),
    );
    if !played.through {
        return Err(played.why);
    }
    Ok((verdict, played.seconds))
}
