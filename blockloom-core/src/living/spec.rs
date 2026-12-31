//! What a creator writes down: the regions, what they hold, who lives there
//! and the rules that move it all along. It belongs to the project document
//! and is empty, off and free until somebody turns it on.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

fn is_true(value: &bool) -> bool {
    *value
}

fn is_false(value: &bool) -> bool {
    !*value
}

fn is_zero(value: &i64) -> bool {
    *value == 0
}

/// The project's living world.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct LivingSpec {
    pub enabled: bool,
    pub clock: Clock,
    /// Finite inventory driven by the world's regions and accepted clock.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub materials: Option<crate::matter::FieldSpec>,
    /// Families of made-up creatures that are born, grow and have young here.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub creatures: Option<Box<crate::creature::CreatureSpec>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub resources: Vec<ResourceSpec>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub kinds: Vec<KindSpec>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub regions: Vec<RegionSpec>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub routes: Vec<RouteSpec>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub entities: Vec<EntitySpec>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<RuleSpec>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub crowds: Vec<CrowdSpec>,
    pub limits: Limits,
    pub changes: RuleChanges,
    pub saves: SavePolicy,
}

impl LivingSpec {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// What a saved world does when the project's rules are no longer the ones it
/// has been running. Either way nothing that happened is rewritten.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RuleChanges {
    /// The new rules hold from the tick it opens at, and it keeps a note.
    #[default]
    Adopt,
    /// It goes on with the rules it was made with.
    Keep,
}

/// When the world is written down.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SavePolicy {
    /// All the time. A crash loses a few seconds and never a command.
    #[default]
    Always,
    /// Only when the game saves it, so loading an older save goes back to
    /// the world as it was then.
    Asked,
}

/// When the world's time moves. Frames and cameras never move it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TimePolicy {
    /// With the game: it stops while the game is paused.
    #[default]
    Play,
    /// With the machine that hosts the game, pause menu or not.
    Host,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Clock {
    /// Milliseconds of play in one world tick.
    pub tick_millis: u32,
    /// World ticks in a day, for `day` and `hour` in formulas.
    pub day_ticks: i64,
    pub policy: TimePolicy,
    /// Whether time away from the game counts, up to `away_limit` ticks.
    #[serde(skip_serializing_if = "is_false")]
    pub away: bool,
    pub away_limit: i64,
    /// The world's dice. Two worlds with the same seed roll the same.
    pub seed: u64,
}

impl Clock {
    /// The integer fixed rate used for accumulating Play time and saving its remainder.
    pub fn fixed_millihertz(rate: f32) -> u64 {
        let rate = if rate.is_finite() { rate } else { 60.0 };
        (f64::from(rate.clamp(1.0, 1000.0)) * 1000.0).round() as u64
    }
}

impl Default for Clock {
    fn default() -> Self {
        Self {
            tick_millis: 1000,
            day_ticks: 1440,
            policy: TimePolicy::Play,
            away: false,
            away_limit: 10_080,
            seed: 1,
        }
    }
}

/// How much the world may keep and do at once. Reaching one is reported and
/// nothing is thrown away quietly.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Limits {
    /// History kept per region. Older entries go, and the inspector says
    /// from when it is complete.
    pub history: usize,
    /// History kept per named entity. There can be thousands of them, so
    /// this is most of what a big world weighs.
    pub life: usize,
    /// How far the world may fall behind its clock, in ticks, before the
    /// clock waits for it. Time away has its own limit.
    pub behind: i64,
    /// Events that may wait at once. Rules that keep setting off more than
    /// they finish run into this, some 40 MB on, and are told so.
    pub pending: usize,
    /// Command receipts kept per sender for answering a repeat.
    pub receipts: usize,
    /// Background work per fixed step, in microseconds.
    pub step_micros: u32,
    /// The most people and crowd members on screen as actors at once.
    pub near: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            history: 64,
            life: 16,
            behind: 100,
            pending: 100_000,
            receipts: 1024,
            step_micros: 1500,
            near: 64,
        }
    }
}

/// Something regions and entities hold a whole number of: grain, water,
/// deer, credits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ResourceSpec {
    pub id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
}

/// A sort of named entity: farmer, ship, elk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct KindSpec {
    pub id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// The actor a nearby one appears as. Empty stays unseen.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub actor: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RegionSpec {
    pub id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// Words rules can pick regions by, as `#farmland`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// The scene it is in, by id. Empty means whichever is open.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub scene: String,
    pub center: [f32; 3],
    /// How near a player gets before its people appear as actors. Zero is
    /// all the while its scene is open.
    pub radius: f32,
    /// How far around the center they stand when they do.
    pub spread: f32,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub stock: BTreeMap<String, i64>,
    /// The most of a resource it has room for. Unlisted ones have no limit.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub room: BTreeMap<String, i64>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub fields: BTreeMap<String, Datum>,
}

/// A way from one region to another. Nothing moves between regions without one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RouteSpec {
    pub id: String,
    pub from: String,
    pub to: String,
    /// How long the trip takes. At least one tick.
    pub ticks: i64,
    #[serde(skip_serializing_if = "is_true")]
    pub both_ways: bool,
    #[serde(skip_serializing_if = "is_true")]
    pub open: bool,
    /// Points a traveller passes on the way, from `from` to `to`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub path: Vec<[f32; 3]>,
}

impl Default for RouteSpec {
    fn default() -> Self {
        Self {
            id: String::new(),
            from: String::new(),
            to: String::new(),
            ticks: 60,
            both_ways: true,
            open: true,
            path: Vec::new(),
        }
    }
}

/// Somebody or something with a name of its own.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct EntitySpec {
    pub id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    pub kind: String,
    pub home: String,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub stock: BTreeMap<String, i64>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub fields: BTreeMap<String, Datum>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub relations: Vec<RelationSpec>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RelationSpec {
    pub to: String,
    pub relation: String,
    pub value: i64,
}

/// Nearby actors standing in for a count, like deer for `stock.deer`. They
/// have no names and nothing they do is remembered.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CrowdSpec {
    pub resource: String,
    pub actor: String,
    /// How many of the resource one actor stands for.
    pub each: i64,
    pub most: u32,
}

impl Default for CrowdSpec {
    fn default() -> Self {
        Self {
            resource: String::new(),
            actor: String::new(),
            each: 1,
            most: 8,
        }
    }
}

/// A field's value: a whole number or words.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Datum {
    Number(i64),
    Text(String),
}

impl Default for Datum {
    fn default() -> Self {
        Datum::Number(0)
    }
}

impl Datum {
    pub fn number(&self) -> i64 {
        match self {
            Datum::Number(n) => *n,
            Datum::Text(_) => 0,
        }
    }
}

impl std::fmt::Display for Datum {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Datum::Number(n) => write!(f, "{n}"),
            Datum::Text(text) => f.write_str(text),
        }
    }
}

/// Where in a tick a rule runs. Everything due at once goes in this order,
/// then by region, then by the rule's place in the list.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default,
)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    /// Weather and anything else that comes from outside.
    Weather,
    #[default]
    Make,
    Use,
    Leave,
    Arrive,
    /// Deaths, breakages and other interruptions, before work completes.
    Interrupt,
    Finish,
    Tell,
}

impl Phase {
    pub const ALL: [Phase; 8] = [
        Phase::Weather,
        Phase::Make,
        Phase::Use,
        Phase::Leave,
        Phase::Arrive,
        Phase::Interrupt,
        Phase::Finish,
        Phase::Tell,
    ];

    pub fn word(self) -> &'static str {
        match self {
            Phase::Weather => "weather",
            Phase::Make => "make",
            Phase::Use => "use",
            Phase::Leave => "leave",
            Phase::Arrive => "arrive",
            Phase::Interrupt => "interrupt",
            Phase::Finish => "finish",
            Phase::Tell => "tell",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "on", rename_all = "snake_case")]
pub enum TriggerSpec {
    /// Every so many ticks, the first after `offset` (or one full wait).
    Every {
        ticks: i64,
        #[serde(default, skip_serializing_if = "is_zero")]
        offset: i64,
    },
    /// When a signal by this name reaches the region.
    Signal { signal: String },
    /// When a traveller or a shipment gets here: any, or one bringing a
    /// resource.
    Arrival {
        #[serde(default, skip_serializing_if = "String::is_empty")]
        resource: String,
    },
    /// The moment a stock crosses a line, not all the while it is past it.
    Stock {
        resource: String,
        #[serde(default)]
        below: bool,
        amount: i64,
    },
    /// At random, `rate` times in a million ticks on average. The rate is a
    /// formula and may change while the wait goes on.
    Random { rate: String },
}

impl Default for TriggerSpec {
    fn default() -> Self {
        TriggerSpec::Every {
            ticks: 60,
            offset: 0,
        }
    }
}

/// One step a rule takes. A rule's steps all happen or none do.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum StepSpec {
    /// Brings some of a resource into the world. What there's no room for is
    /// never made.
    Make {
        resource: String,
        amount: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        to: String,
    },
    /// Takes some out of the world for good.
    Use {
        resource: String,
        amount: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        from: String,
        /// Take what there is when there isn't enough; `short` is the rest.
        #[serde(default, skip_serializing_if = "is_false")]
        up_to: bool,
    },
    /// Hands some over in the same region.
    Move {
        resource: String,
        amount: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        from: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        to: String,
        #[serde(default, skip_serializing_if = "is_false")]
        up_to: bool,
    },
    /// Sends some to another region along an open route. It is neither here
    /// nor there until it arrives.
    Send {
        resource: String,
        amount: String,
        to: String,
        /// Who takes it: empty for nobody, `them`, an entity's id, or
        /// `any farmer` for the first of a kind who is here.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        with: String,
        #[serde(default, skip_serializing_if = "is_false")]
        up_to: bool,
    },
    /// Somebody sets out for another region.
    Travel {
        #[serde(default = "them", skip_serializing_if = "is_them")]
        who: String,
        to: String,
    },
    /// Writes a field: a formula, or words in quotes.
    Set {
        field: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        of: String,
        value: String,
    },
    /// Sends a signal, now or after a while.
    Signal {
        signal: String,
        /// Ticks to wait: 0 is right after this.
        #[serde(default = "zero", skip_serializing_if = "is_zero_text")]
        after: String,
        /// The region that hears it. Empty is here.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        to: String,
        /// Who it is about: empty for nobody.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        about: String,
        #[serde(default = "zero", skip_serializing_if = "is_zero_text")]
        amount: String,
    },
    /// Calls off waiting signals of this name in a region.
    Cancel {
        signal: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        to: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        about: String,
    },
    /// Turns a traveller or their shipment around.
    Recall {
        who: String,
    },
    /// Stops a traveller where they are on the road, for some ticks or until
    /// they are let go.
    Hold {
        #[serde(default = "them", skip_serializing_if = "is_them")]
        who: String,
        /// 0 is until somebody lets them go.
        #[serde(default = "zero", skip_serializing_if = "is_zero_text")]
        ticks: String,
    },
    /// Lets somebody who was held go on from where they are.
    Release {
        #[serde(default = "them", skip_serializing_if = "is_them")]
        who: String,
    },
    Route {
        route: String,
        open: bool,
    },
    /// A new named entity. An empty id is made from the kind and a number.
    Spawn {
        kind: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        id: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        name: String,
    },
    /// An entity is gone for good. What it held stays in its region.
    Retire {
        #[serde(default = "them", skip_serializing_if = "is_them")]
        who: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        why: String,
    },
    /// Changes how one entity feels about another.
    Relate {
        #[serde(default = "them", skip_serializing_if = "is_them")]
        who: String,
        to: String,
        relation: String,
        by: String,
    },
    /// Somebody finds out a field's value as it is now. It can go stale.
    Learn {
        #[serde(default = "them", skip_serializing_if = "is_them")]
        who: String,
        field: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        of: String,
    },
    /// The first member of a creature family, straight from its recipe.
    Hatch {
        family: String,
        /// Who pays for its first part. Empty is nobody: it is made.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        from: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        id: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        name: String,
    },
    /// A creature here has a child, and pays for its first part.
    Breed {
        #[serde(default = "them", skip_serializing_if = "is_them")]
        who: String,
        /// The other parent. Empty is any of its family here, where its
        /// recipe asks for two.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        with: String,
    },
    /// A creature grows the next parts of its body out of what it holds.
    Grow {
        #[serde(default = "them", skip_serializing_if = "is_them")]
        who: String,
        #[serde(default = "one", skip_serializing_if = "is_one")]
        parts: String,
    },
    /// Makes hurt parts whole by up to so much health, and grows back one
    /// that was lost when there is any left over.
    Mend {
        #[serde(default = "them", skip_serializing_if = "is_them")]
        who: String,
        #[serde(default = "one", skip_serializing_if = "is_one")]
        health: String,
    },
    /// Hurts a part of a creature. One that gives way falls off with all
    /// that hangs on it.
    Hurt {
        #[serde(default = "them", skip_serializing_if = "is_them")]
        who: String,
        /// Empty for any, a role like `foot`, a part's id or its path.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        part: String,
        amount: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        why: String,
    },
    /// Takes up what fell off creatures here, oldest first.
    Salvage {
        #[serde(default = "one", skip_serializing_if = "is_one")]
        heaps: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        to: String,
    },
    /// A creature goes over to its family's recipe as it is now.
    Remodel {
        #[serde(default = "them", skip_serializing_if = "is_them")]
        who: String,
    },
    /// Physics holds the body somebody waited for. Only the engine says so.
    Admit {
        want: u64,
    },
    /// Physics wouldn't have it. Only the engine says so.
    Balk {
        want: u64,
        why: String,
    },
    /// Tells the running game, as a broadcast.
    Tell {
        message: String,
    },
    /// A line in the region's history.
    Note {
        text: String,
    },
}

fn them() -> String {
    "them".to_string()
}

fn is_them(text: &String) -> bool {
    text == "them"
}

fn zero() -> String {
    "0".to_string()
}

fn is_zero_text(text: &String) -> bool {
    text == "0"
}

fn one() -> String {
    "1".to_string()
}

fn is_one(text: &String) -> bool {
    text == "1"
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RuleSpec {
    pub id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(skip_serializing_if = "is_true")]
    pub enabled: bool,
    /// Region ids or `#tags`. Empty means every region.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub regions: Vec<String>,
    pub trigger: TriggerSpec,
    pub phase: Phase,
    /// Runs once for each living entity of this kind here, as `them`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub each: String,
    /// A formula that has to be true.
    #[serde(rename = "if", skip_serializing_if = "String::is_empty")]
    pub only_if: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<StepSpec>,
    /// Steps for when `if` is false.
    #[serde(rename = "else", skip_serializing_if = "Vec::is_empty")]
    pub otherwise: Vec<StepSpec>,
    /// Tries again this many ticks later when its steps can't happen. For
    /// rules something sets off once: the rest come round on their own.
    #[serde(skip_serializing_if = "is_zero")]
    pub retry: i64,
    /// How many times it tries again before it gives up.
    #[serde(skip_serializing_if = "is_usual_tries")]
    pub tries: u32,
    /// Leaves it out of the history, and lets steady production be worked
    /// out in one go instead of tick by tick.
    #[serde(skip_serializing_if = "is_false")]
    pub quiet: bool,
    /// An engine plugin's own code, by its id, instead of steps.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub provider: String,
    /// What the provider is told.
    #[serde(skip_serializing_if = "serde_json::Value::is_null")]
    pub settings: serde_json::Value,
}

const TRIES: u32 = 100;

fn is_usual_tries(tries: &u32) -> bool {
    *tries == TRIES
}

impl Default for RuleSpec {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            enabled: true,
            regions: Vec::new(),
            trigger: TriggerSpec::default(),
            phase: Phase::default(),
            each: String::new(),
            only_if: String::new(),
            steps: Vec::new(),
            otherwise: Vec::new(),
            retry: 0,
            tries: TRIES,
            quiet: false,
            provider: String::new(),
            settings: serde_json::Value::Null,
        }
    }
}

/// Something a game asks of the world from outside its rules: a player's
/// purchase, a script's edict. It runs as one rule firing would.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct CommandSpec {
    /// Who asks: a name that outlives logins and runs.
    pub from: String,
    /// This sender's own count. Zero takes the next one.
    pub number: u64,
    /// Does this at most once in the world's life, whoever asks.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub once: String,
    pub region: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub who: String,
    #[serde(rename = "if", skip_serializing_if = "String::is_empty")]
    pub only_if: String,
    pub steps: Vec<StepSpec>,
    /// Refuses when the region moved on past the revision the asker saw.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seen_region: Option<u64>,
    /// Refuses when `who` changed hands since the asker saw them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seen_owner: Option<u64>,
}
