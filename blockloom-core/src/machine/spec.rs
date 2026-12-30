//! A machine as it is saved: parts, the wires between their ports, the rules
//! that hold them back, and the places people get to by them.
//!
//! Everything goes by an id that never changes once made. A label is only
//! for reading, and two things may share one.

use crate::components::ActorComponent;
use crate::project::Actor;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// The document's format. A newer one is refused, never half read.
pub const FORMAT: u32 = 1;

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

/// One machine.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MachineSpec {
    pub version: u32,
    /// Goes up with every edit of what is joined to what. A plan made for an
    /// older one is turned down.
    pub revision: u64,
    pub enabled: bool,
    pub parts: Vec<Part>,
    pub wires: Vec<Wire>,
    /// Things that must never be so together.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<Rule>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub places: Vec<Place>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ways: Vec<Way>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub cargo: Vec<Cargo>,
    /// The place a player begins at.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub start: String,
    /// What counts as getting through: all of these at once.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub goal: Vec<Term>,
    /// What its author insists on. Building and repairs never break one.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub wants: Vec<Want>,
    /// Keep its state in the save the game is on.
    #[serde(skip_serializing_if = "is_default")]
    pub saves: bool,
    /// Who may send, call back and reset its parts and change its wires, see
    /// [`allows`]. A control says for itself who works it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub who: String,
    /// Whether blocks may cut and mend its wires while the game plays.
    #[serde(skip_serializing_if = "is_default")]
    pub live_wires: bool,
}

impl Default for MachineSpec {
    fn default() -> Self {
        Self {
            version: FORMAT,
            revision: 1,
            enabled: true,
            parts: Vec::new(),
            wires: Vec::new(),
            rules: Vec::new(),
            places: Vec::new(),
            ways: Vec::new(),
            cargo: Vec::new(),
            start: String::new(),
            goal: Vec::new(),
            wants: Vec::new(),
            saves: false,
            who: String::new(),
            live_wires: false,
        }
    }
}

/// One part of a machine.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Part {
    pub id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub label: String,
    /// The actor it is in the world. Logic and stores can do without one.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub actor: String,
    pub does: Does,
    /// Broadcast each time its state changes.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub tell: String,
}

impl Part {
    pub fn new(id: &str, label: &str, actor: &str, does: Does) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            actor: actor.into(),
            does,
            tell: String::new(),
        }
    }

    /// What people call it.
    pub fn title(&self) -> &str {
        if self.label.trim().is_empty() {
            &self.id
        } else {
            &self.label
        }
    }
}

/// What a part does.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Does {
    /// Someone works it by hand: a button, a lever, a wheel.
    Control(Control),
    /// On while enough of the right things rest on it.
    Plate(Plate),
    /// Goes between stops.
    Mover(Box<Mover>),
    /// Works a signal out from others.
    Logic(Logic),
    /// Shows a signal as a color.
    Light(Light),
    /// Holds a counted resource.
    Store(Store),
    /// Takes from one store to another while it runs.
    Flow(Flow),
}

impl Default for Does {
    fn default() -> Self {
        Does::Logic(Logic::default())
    }
}

impl Does {
    /// The kind as a word.
    pub fn name(&self) -> &'static str {
        match self {
            Does::Control(_) => "control",
            Does::Plate(_) => "plate",
            Does::Mover(_) => "mover",
            Does::Logic(_) => "logic",
            Does::Light(_) => "light",
            Does::Store(_) => "store",
            Does::Flow(_) => "flow",
        }
    }
}

/// How a control answers being worked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Press {
    /// On, then off again the next time.
    #[default]
    Toggle,
    /// On for good.
    Once,
    /// On for a while.
    Pulse,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Control {
    pub press: Press,
    /// How long a pulse lasts, in seconds.
    pub seconds: f32,
    /// How near someone has to be, in metres. 0 is any distance.
    pub reach: f32,
    /// Who may work it, see [`allows`].
    pub who: String,
    /// The place it is worked from.
    pub place: String,
}

impl Default for Control {
    fn default() -> Self {
        Self {
            press: Press::Toggle,
            seconds: 3.0,
            reach: 2.0,
            who: String::new(),
            place: String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Plate {
    /// What counts on it, see [`allows`]. Empty takes anything that isn't
    /// scenery.
    pub takes: String,
    pub count: u32,
    pub place: String,
}

impl Default for Plate {
    fn default() -> Self {
        Self {
            takes: String::new(),
            count: 1,
            place: String::new(),
        }
    }
}

/// How a mover's actor is moved.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "by", rename_all = "snake_case")]
pub enum Drive {
    /// The motor of one of the actor's own hinge or slider constraints, so
    /// physics carries it out: it can be pushed, loaded and jammed.
    Joint { constraint: String },
    /// Straight along an axis of the actor, in metres from where it stands.
    /// Needs a kinematic body.
    Slide { axis: [f32; 3] },
    /// Round an axis of the actor, in degrees from how it stands. Needs a
    /// kinematic body.
    Turn { axis: [f32; 3] },
    /// Along a corridor, in metres from its start, with its middle `up` metres
    /// over the lane. Needs a kinematic body.
    Rail {
        corridor: String,
        #[serde(default)]
        up: f32,
    },
}

impl Drive {
    pub fn unit(&self) -> &'static str {
        match self {
            Drive::Turn { .. } => "°",
            Drive::Joint { .. } => "",
            _ => " m",
        }
    }
}

/// Somewhere a mover comes to rest.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Stop {
    /// Also the word for the state of being there.
    pub id: String,
    pub at: f32,
}

/// What a mover does when it can't get where it is going.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stuck {
    /// Goes back where it came from. If that fails too it stops for good.
    #[default]
    GoBack,
    /// Stops where it is until it is reset.
    Stop,
    /// Lets go of its motor and waits to be reset.
    LetGo,
}

/// What a mover uses up each time it goes.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Cost {
    pub amount: u32,
    /// Only for going to these stops. Empty is any.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub to: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mover {
    pub drive: Drive,
    pub stops: Vec<Stop>,
    /// The stop it stands at when the game begins.
    pub start: String,
    /// Metres or degrees a second, and how fast it gets up to that.
    pub speed: f32,
    pub pickup: f32,
    /// How near a stop counts as there.
    pub within: f32,
    /// Seconds it has to stay there before it has arrived.
    pub settle: f32,
    /// Seconds it is held up before it gives in.
    pub patience: f32,
    pub stuck: Stuck,
    #[serde(skip_serializing_if = "is_default")]
    pub cost: Cost,
}

impl Default for Mover {
    fn default() -> Self {
        Self {
            drive: Drive::Slide {
                axis: [0.0, 1.0, 0.0],
            },
            stops: Vec::new(),
            start: String::new(),
            speed: 1.5,
            pickup: 4.0,
            within: 0.04,
            settle: 0.1,
            patience: 2.0,
            stuck: Stuck::GoBack,
            cost: Cost::default(),
        }
    }
}

impl Mover {
    /// Seconds it takes to go `far` with nothing in its way.
    pub fn seconds(&self, far: f32) -> f32 {
        let (far, speed, pickup) = (far.abs(), self.speed.max(1e-3), self.pickup.max(1e-3));
        let moving = if far >= speed * speed / pickup {
            far / speed + speed / pickup
        } else {
            2.0 * (far / pickup).sqrt()
        };
        moving + self.settle
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogicOp {
    /// On when every input is.
    #[default]
    All,
    /// On when one input is.
    Any,
    /// On when its input is off.
    Not,
    /// On from the moment `set` is, until `reset` is.
    Latch,
    /// Follows its input once that has held for a while.
    Delay,
    /// On once its inputs came on one after the other, in the order they
    /// are wired. One out of turn starts it over.
    Order,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Logic {
    pub op: LogicOp,
    /// How long a delay is, in seconds.
    pub seconds: f32,
}

impl Default for Logic {
    fn default() -> Self {
        Self {
            op: LogicOp::All,
            seconds: 1.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Light {
    pub on: String,
    pub off: String,
    /// While nobody can say, such as when a part is missing.
    pub unknown: String,
}

impl Default for Light {
    fn default() -> Self {
        Self {
            on: "#7BD88F".into(),
            off: "#5B6470".into(),
            unknown: "#E5A33D".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Store {
    /// What it holds. Only stores of the same thing can be joined.
    pub resource: String,
    pub amount: u32,
    pub capacity: u32,
    /// Never runs out. The only way anything comes into being.
    #[serde(skip_serializing_if = "is_default")]
    pub endless: bool,
}

impl Default for Store {
    fn default() -> Self {
        Self {
            resource: "charge".into(),
            amount: 0,
            capacity: 4,
            endless: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Flow {
    pub amount: u32,
    /// Seconds between one go and the next.
    pub seconds: f32,
}

impl Default for Flow {
    fn default() -> Self {
        Self {
            amount: 1,
            seconds: 1.0,
        }
    }
}

/// One end of a wire.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct End {
    pub part: String,
    pub port: String,
}

impl End {
    pub fn new(part: &str, port: &str) -> Self {
        Self {
            part: part.into(),
            port: port.into(),
        }
    }
}

/// Joins an output to an input of the same type.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Wire {
    pub id: String,
    pub from: End,
    pub to: End,
    /// There, but carrying nothing.
    #[serde(skip_serializing_if = "is_default")]
    pub cut: bool,
    /// How far the part at the end of a shaft goes for each metre or degree
    /// of the one that drives it.
    #[serde(skip_serializing_if = "is_one")]
    pub ratio: f32,
}

fn is_one(value: &f32) -> bool {
    *value == 1.0
}

impl Default for Wire {
    fn default() -> Self {
        Self {
            id: String::new(),
            from: End::default(),
            to: End::default(),
            cut: false,
            ratio: 1.0,
        }
    }
}

/// One thing that is so: a part in a state, or someone at a place.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Term {
    pub part: String,
    /// A stop's id, `on` or `off`, `full`, `some` or `empty` for a store, and
    /// `here` for a place.
    pub is: String,
    #[serde(skip_serializing_if = "is_default")]
    pub not: bool,
}

impl Term {
    pub fn new(part: &str, is: &str) -> Self {
        Self {
            part: part.into(),
            is: is.into(),
            not: false,
        }
    }
}

/// Things that must never all be so at once. Whatever would make them so is
/// held back until it wouldn't.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Rule {
    pub id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub label: String,
    pub never: Vec<Term>,
}

/// Somewhere a person can stand.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Place {
    pub id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub label: String,
    /// The actor that marks it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub actor: String,
    /// The mover it goes along with, such as the floor of a lift.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub on: String,
}

/// A way from one place to another.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Way {
    pub id: String,
    pub from: String,
    pub to: String,
    pub both: bool,
    /// Open while all of these are so.
    #[serde(rename = "while", skip_serializing_if = "Vec::is_empty")]
    pub when: Vec<Term>,
    /// Too tight or steep to bring cargo along.
    #[serde(skip_serializing_if = "is_default")]
    pub no_cargo: bool,
}

/// A thing people carry or push about, for plates that ask for it.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Cargo {
    pub id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub label: String,
    pub actor: String,
    /// The place it begins at.
    pub place: String,
    /// What it is, for a plate's list. Empty goes by its actor's name.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub counts_as: String,
}

/// One thing a player does.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Step {
    Work {
        part: String,
    },
    Walk {
        way: String,
        to: String,
    },
    StandOn {
        part: String,
    },
    StepOff,
    Take {
        cargo: String,
    },
    /// Down on a plate, or where they stand when there is none.
    Put {
        cargo: String,
        on: String,
    },
    /// Until timers run out.
    Wait,
}

/// Something the author insists on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "want", rename_all = "snake_case")]
pub enum Want {
    /// From anywhere a player can get to, they can still get through.
    NeverStuck,
    /// Nobody gets through without this part being on, or having moved.
    Needs { part: String },
    /// Nobody gets to `then` without `first` having been so.
    Before { first: Term, then: Term },
    /// The shortest way through takes this many steps or more.
    AtLeast { steps: u32 },
    /// This way through keeps working.
    Keep { steps: Vec<Step> },
}

// ─── Who and what ───────────────────────────────────────────────────────────

/// Everything an actor goes by: its id, its name, the custom components it
/// carries, and `player` for one a player steers.
pub fn tags(actor: &Actor) -> Vec<String> {
    let mut out = vec![actor.id.clone(), actor.name.clone()];
    for component in actor.components.iter() {
        match component {
            ActorComponent::Custom { name, .. } => out.push(name.clone()),
            ActorComponent::CharacterMotor { motor }
                if motor.owner == crate::physics::motor::MotorOwner::Player =>
            {
                out.push("player".into());
            }
            _ => {}
        }
    }
    out
}

/// Whether someone going by `tags` is on `list`, names with commas between.
/// An empty list lets everyone on.
pub fn allows<S: AsRef<str>>(list: &str, tags: &[S]) -> bool {
    let mut names = list.split(',').map(str::trim).filter(|n| !n.is_empty());
    let mut any = false;
    let found = names.by_ref().any(|name| {
        any = true;
        tags.iter()
            .any(|tag| tag.as_ref().eq_ignore_ascii_case(name))
    });
    found || !any
}

// ─── Finding its actors ─────────────────────────────────────────────────────

/// Finds the actors a machine names. An actor it names is looked for among
/// the actors that hang off the machine's own, so each copy of a prefab
/// finds its own parts, and in the rest of the scene only when none of those
/// is meant.
pub struct Finder<'a> {
    root: &'a Actor,
    by_id: HashMap<&'a str, &'a Actor>,
    family: Vec<&'a Actor>,
    all: &'a [Actor],
}

impl<'a> Finder<'a> {
    pub fn new(root: &'a Actor, all: &'a [Actor]) -> Self {
        let by_id: HashMap<&str, &Actor> = all.iter().map(|a| (a.id.as_str(), a)).collect();
        let hangs = |actor: &Actor| {
            let mut at = actor.parent().map(str::to_owned);
            for _ in 0..64 {
                match at {
                    Some(id) if id == root.id => return true,
                    Some(id) => {
                        at = by_id
                            .get(id.as_str())
                            .and_then(|a| a.parent())
                            .map(str::to_owned)
                    }
                    None => return false,
                }
            }
            false
        };
        let family = all.iter().filter(|a| a.id == root.id || hangs(a)).collect();
        Self {
            root,
            by_id,
            family,
            all,
        }
    }

    /// The one actor meant by `name`, or why there isn't one.
    pub fn find(&self, name: &str) -> Result<&'a Actor, String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("names no actor: pick one".into());
        }
        if let Some(actor) = self.family.iter().find(|a| a.id == name) {
            return Ok(actor);
        }
        // Copies of a prefab get new ids, and keep the old ones as members.
        if let Some(link) = crate::prefab::link(self.root) {
            let own = if link.member.is_empty() {
                name.to_string()
            } else {
                format!("{}/{name}", link.member)
            };
            let member = |a: &&&Actor| {
                crate::prefab::link(a).is_some_and(|l| l.member == own && !l.member.is_empty())
            };
            let mut found = self.family.iter().filter(member);
            match (found.next(), found.next()) {
                (Some(actor), None) => return Ok(actor),
                (Some(_), Some(_)) => {
                    return Err(format!(
                        "names a prefab member that is there twice (\"{name}\"): delete one"
                    ));
                }
                _ => {}
            }
        } else if let Some(actor) = self.by_id.get(name) {
            return Ok(actor);
        }
        let named = |actors: &[&'a Actor]| -> Result<Option<&'a Actor>, String> {
            let mut found = actors.iter().filter(|a| a.name == name);
            match (found.next(), found.next()) {
                (Some(actor), None) => Ok(Some(actor)),
                (Some(_), Some(_)) => Err(format!(
                    "names \"{name}\", and there are several: give them different names"
                )),
                _ => Ok(None),
            }
        };
        if let Some(actor) = named(&self.family)? {
            return Ok(actor);
        }
        let rest: Vec<&Actor> = self.all.iter().collect();
        named(&rest)?.ok_or_else(|| {
            format!("names \"{name}\", which isn't in this scene: pick another actor")
        })
    }
}

impl MachineSpec {
    pub fn part(&self, id: &str) -> Option<&Part> {
        self.parts.iter().find(|p| p.id == id)
    }

    pub fn part_mut(&mut self, id: &str) -> Option<&mut Part> {
        self.parts.iter_mut().find(|p| p.id == id)
    }

    /// What people call the part, place or cargo `id`.
    pub fn title<'a>(&'a self, id: &'a str) -> &'a str {
        let label = |label: &'a str| (!label.trim().is_empty()).then_some(label);
        self.part(id)
            .map(Part::title)
            .or_else(|| {
                let place = self.places.iter().find(|p| p.id == id)?;
                label(&place.label)
            })
            .or_else(|| {
                let cargo = self.cargo.iter().find(|c| c.id == id)?;
                label(&cargo.label)
            })
            .unwrap_or(id)
    }

    /// An id nothing here has yet, made from `wish`.
    pub fn fresh_id(&self, wish: &str) -> String {
        let mut base: String = wish
            .trim()
            .to_lowercase()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        while base.contains("__") {
            base = base.replace("__", "_");
        }
        let base = match base.trim_matches('_') {
            "" => "part".to_string(),
            trimmed => trimmed.to_string(),
        };
        let taken = |id: &str| {
            self.parts.iter().any(|p| p.id == id)
                || self.wires.iter().any(|w| w.id == id)
                || self.rules.iter().any(|r| r.id == id)
                || self.places.iter().any(|p| p.id == id)
                || self.ways.iter().any(|w| w.id == id)
                || self.cargo.iter().any(|c| c.id == id)
        };
        if !taken(&base) {
            return base;
        }
        (2..)
            .map(|n| format!("{base}_{n}"))
            .find(|id| !taken(id))
            .expect("there is always another number")
    }

    /// Adds a wire between two ports and answers its id.
    pub fn wire(&mut self, from: (&str, &str), to: (&str, &str)) -> String {
        let id = self.fresh_id(&format!("{}_{}", from.0, to.0));
        self.wires.push(Wire {
            id: id.clone(),
            from: End::new(from.0, from.1),
            to: End::new(to.0, to.1),
            ..Wire::default()
        });
        id
    }

    /// Drops what names `id`, once the part itself is gone.
    pub fn forget(&mut self, id: &str) {
        self.wires.retain(|w| w.from.part != id && w.to.part != id);
        self.rules.retain(|r| r.never.iter().all(|t| t.part != id));
        self.goal.retain(|t| t.part != id);
        self.wants.retain(|want| match want {
            Want::Needs { part } => part != id,
            Want::Before { first, then } => first.part != id && then.part != id,
            Want::Keep { steps } => steps.iter().all(|s| match s {
                Step::Work { part } | Step::StandOn { part } => part != id,
                Step::Put { on, .. } => on != id,
                _ => true,
            }),
            _ => true,
        });
        for way in &mut self.ways {
            way.when.retain(|t| t.part != id);
        }
        self.places
            .iter_mut()
            .filter(|p| p.on == id)
            .for_each(|p| p.on.clear());
    }

    /// Brings numbers back into range. What is wrong in other ways is left
    /// for [`super::check`] to say.
    pub fn normalize(&mut self) {
        let sane = |v: &mut f32, usual: f32, low: f32, high: f32| {
            *v = if v.is_finite() {
                v.clamp(low, high)
            } else {
                usual
            };
        };
        self.version = self.version.max(1);
        self.revision = self.revision.max(1);
        for part in &mut self.parts {
            part.id = part.id.trim().to_owned();
            part.actor = part.actor.trim().to_owned();
            part.tell = part.tell.trim().to_owned();
            match &mut part.does {
                Does::Control(control) => {
                    sane(&mut control.seconds, 3.0, 0.05, 3600.0);
                    sane(&mut control.reach, 2.0, 0.0, 1000.0);
                }
                Does::Plate(plate) => plate.count = plate.count.clamp(1, 64),
                Does::Mover(mover) => {
                    sane(&mut mover.speed, 1.5, 0.01, 1000.0);
                    sane(&mut mover.pickup, 4.0, 0.01, 10_000.0);
                    sane(&mut mover.within, 0.04, 0.001, 45.0);
                    sane(&mut mover.settle, 0.1, 0.0, 10.0);
                    sane(&mut mover.patience, 2.0, 0.1, 600.0);
                    mover.cost.amount = mover.cost.amount.min(1_000_000);
                    if let Drive::Rail { up, .. } = &mut mover.drive {
                        sane(up, 0.0, -100.0, 100.0);
                    }
                    for stop in &mut mover.stops {
                        stop.id = stop.id.trim().to_owned();
                        sane(&mut stop.at, 0.0, -100_000.0, 100_000.0);
                    }
                }
                Does::Logic(logic) => sane(&mut logic.seconds, 1.0, 0.0, 3600.0),
                Does::Store(store) => {
                    store.capacity = store.capacity.clamp(1, 1_000_000);
                    store.amount = store.amount.min(store.capacity);
                    store.resource = store.resource.trim().to_owned();
                }
                Does::Flow(flow) => {
                    flow.amount = flow.amount.clamp(1, 1_000_000);
                    sane(&mut flow.seconds, 1.0, 0.02, 3600.0);
                }
                Does::Light(_) => {}
            }
        }
        for wire in &mut self.wires {
            sane(&mut wire.ratio, 1.0, -1000.0, 1000.0);
        }
    }

    /// Points the machine at other actors, by id. For copies of a scene.
    pub fn remap(&mut self, ids: &HashMap<String, String>) {
        let swap = |id: &mut String| {
            if let Some(next) = ids.get(id.as_str()) {
                *id = next.clone();
            }
        };
        for part in &mut self.parts {
            swap(&mut part.actor);
            if let Does::Mover(mover) = &mut part.does
                && let Drive::Rail { corridor, .. } = &mut mover.drive
            {
                swap(corridor);
            }
        }
        self.places.iter_mut().for_each(|p| swap(&mut p.actor));
        self.cargo.iter_mut().for_each(|c| swap(&mut c.actor));
    }
}
