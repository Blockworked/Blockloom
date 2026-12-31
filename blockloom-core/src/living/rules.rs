//! Rules made ready to run: names looked up, formulas parsed, and what each
//! one can touch worked out from every branch rather than taken on trust.

use super::expr::{self, Expr, Sort, Whose};
use super::id::{Id, Names};
use super::provider::{Provider, Providers};
use super::spec::*;
use crate::creature::recipe::Role;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// Something wrong with what was written, and where.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Problem {
    /// The part it is in: `rule:farm`, `region:river`, `clock`.
    pub place: String,
    pub message: String,
    /// A warning runs anyway.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub warning: bool,
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let place = self.place.replacen(':', " ", 1);
        write!(f, "{place}: {}", self.message)
    }
}

/// Every name a world knows, by index. Saved with it, so indexes hold.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Tables {
    pub resources: Names,
    pub kinds: Names,
    pub regions: Names,
    pub routes: Names,
    pub rules: Names,
    /// Fields, signals and relations: made up freely by rules and games.
    pub words: Names,
}

/// Whose stock or field, once looked up.
#[derive(Debug, Clone, PartialEq)]
pub enum Whom {
    Here,
    Them,
    Region(u32),
    /// Looked up as it runs: entities come and go.
    Entity(Id),
}

pub type Formula = Expr<u32, Whom>;

#[derive(Debug, Clone, PartialEq)]
pub enum Carrier {
    Nobody,
    One(Whom),
    /// The first living one of a kind who is here.
    Any(u32),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Written {
    Number(Formula),
    Text(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    Make {
        resource: u32,
        amount: Formula,
        to: Whom,
    },
    Use {
        resource: u32,
        amount: Formula,
        from: Whom,
        up_to: bool,
    },
    Move {
        resource: u32,
        amount: Formula,
        from: Whom,
        to: Whom,
        up_to: bool,
    },
    Send {
        resource: u32,
        amount: Formula,
        to: u32,
        with: Carrier,
        up_to: bool,
    },
    Travel {
        who: Whom,
        to: u32,
    },
    Set {
        field: u32,
        of: Whom,
        value: Written,
    },
    Signal {
        signal: u32,
        after: Formula,
        to: Option<u32>,
        about: Option<Whom>,
        amount: Formula,
    },
    Cancel {
        signal: u32,
        to: Option<u32>,
        about: Option<Whom>,
    },
    Recall {
        who: Whom,
    },
    Hold {
        who: Whom,
        ticks: Formula,
    },
    Release {
        who: Whom,
    },
    Route {
        route: u32,
        open: bool,
    },
    Spawn {
        kind: u32,
        id: Option<Id>,
        name: String,
    },
    Retire {
        who: Whom,
        why: String,
    },
    Relate {
        who: Whom,
        to: Whom,
        relation: u32,
        by: Formula,
    },
    Learn {
        who: Whom,
        field: u32,
        of: Whom,
    },
    Hatch {
        family: String,
        from: Option<Whom>,
        id: Option<Id>,
        name: String,
    },
    Breed {
        who: Whom,
        with: Option<Whom>,
    },
    Grow {
        who: Whom,
        parts: Formula,
    },
    Mend {
        who: Whom,
        health: Formula,
    },
    Hurt {
        who: Whom,
        part: Limb,
        amount: Formula,
        why: String,
    },
    Salvage {
        heaps: Formula,
        to: Whom,
    },
    Remodel {
        who: Whom,
    },
    Admit {
        want: u64,
    },
    Balk {
        want: u64,
        why: String,
    },
    Tell {
        message: String,
    },
    Note {
        text: String,
    },
}

/// Which part of a creature a step means.
#[derive(Debug, Clone, PartialEq)]
pub enum Limb {
    Any,
    Role(Role),
    /// A part's id in the recipe, or its path in one body.
    Named(String),
    /// Just that one: whatever grew there since is another.
    Numbered(String, u64),
}

impl Limb {
    /// `foot`, `leg.0l`, or `leg.0l#7` for the seventh part somebody grew.
    pub fn parse(text: &str) -> Result<Self, String> {
        let text = text.trim();
        if text.is_empty() {
            return Ok(Limb::Any);
        }
        if let Some(role) = Role::parse(text) {
            return Ok(Limb::Role(role));
        }
        if let Some((path, number)) = text.split_once('#') {
            let number = number.parse().map_err(|_| {
                format!("\"{text}\" names no part: write its path, # and its number")
            })?;
            return Ok(Limb::Numbered(path.to_string(), number));
        }
        Ok(Limb::Named(text.to_string()))
    }

    pub fn tell(&self) -> String {
        match self {
            Limb::Any => "part".into(),
            Limb::Role(role) => role.word().into(),
            Limb::Named(name) => name.clone(),
            Limb::Numbered(path, number) => format!("{path} (number {number})"),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Trigger {
    Every {
        ticks: i64,
        offset: i64,
    },
    Signal(u32),
    Arrival(Option<u32>),
    Stock {
        resource: u32,
        below: bool,
        amount: i64,
    },
    Random(Formula),
}

/// What running a rule may read or change, over every branch.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Footprint {
    pub reads: BTreeSet<u32>,
    pub writes: BTreeSet<u32>,
    /// Regions named outright, besides the one it runs in.
    pub regions: BTreeSet<u32>,
    /// It reaches somebody by name, wherever they are.
    pub anyone: bool,
    /// It opens or closes routes.
    pub routes: bool,
    pub dice: bool,
}

#[derive(Clone)]
pub enum Body {
    Steps {
        only_if: Option<Formula>,
        steps: Vec<Step>,
        otherwise: Vec<Step>,
    },
    Provider {
        code: Arc<dyn Provider>,
        settings: serde_json::Value,
    },
}

/// A steady amount each firing, held between nothing and the room there is.
/// Any number of firings nobody looked at come to
/// `clamp(amount + change * firings)`, exactly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Law {
    pub resource: u32,
    pub change: i64,
}

#[derive(Clone)]
pub struct Rule {
    /// Its index in [`Tables::rules`].
    pub id: u32,
    pub name: String,
    pub trigger: Trigger,
    pub phase: Phase,
    pub each: Option<u32>,
    pub body: Body,
    pub quiet: bool,
    /// Ticks until another go, or 0, and how many goes there are.
    pub retry: (i64, u32),
    pub regions: Vec<u32>,
    pub footprint: Footprint,
    /// Keys this rule's dice.
    pub hash: u64,
    pub law: Option<Law>,
}

/// What each region listens for, as places in [`Compiled::rules`].
#[derive(Debug, Clone, Default)]
pub struct Listens {
    pub every: Vec<u32>,
    pub random: Vec<u32>,
    pub arrival: Vec<u32>,
    pub signal: Vec<(u32, u32)>,
    pub stock: Vec<(u32, u32)>,
    /// Rules worked out by their law here, with why the rest that could be
    /// aren't.
    pub laws: Vec<u32>,
    pub not_laws: Vec<(u32, String)>,
}

#[derive(Clone, Default)]
pub struct Compiled {
    /// In the order the project lists them, which is the order they run in.
    pub rules: Vec<Rule>,
    /// By region index.
    pub listens: Vec<Listens>,
    /// The routes at each region, by region index.
    pub ways: Vec<Vec<u32>>,
    /// Ticks in a day.
    pub day: i64,
    pub digest: String,
    pub(super) controls: super::materials::Controls,
    pub(super) creatures: super::creatures::Families,
}

/// Looks names up while compiling, and remembers what was touched.
pub(super) struct Scope<'a> {
    pub(super) tables: &'a mut Tables,
    /// Whether an entity by this id is or could be there.
    entity: &'a dyn Fn(&Id) -> bool,
    /// Whether anybody can be `them`.
    them: bool,
    /// The engine itself is asking.
    engine: bool,
    footprint: Footprint,
}

impl<'a> Scope<'a> {
    pub(super) fn new(tables: &'a mut Tables, entity: &'a dyn Fn(&Id) -> bool, them: bool) -> Self {
        Self {
            tables,
            entity,
            them,
            engine: false,
            footprint: Footprint::default(),
        }
    }

    pub(super) fn resource(&self, text: &str) -> Result<u32, String> {
        let id = Id::parse(text)?;
        self.tables.resources.find(&id).ok_or_else(|| {
            format!("There's no resource called \"{id}\": add it to the world's resources")
        })
    }

    fn region(&self, text: &str) -> Result<u32, String> {
        let id = Id::parse(text)?;
        self.tables
            .regions
            .find(&id)
            .ok_or_else(|| format!("There's no region called \"{id}\": add it or pick another"))
    }

    fn whom(&mut self, whose: &Whose) -> Result<Whom, String> {
        match whose {
            Whose::Here => Ok(Whom::Here),
            Whose::Them if self.them => Ok(Whom::Them),
            Whose::Them => Err(
                "Nobody is \"them\" here: run it for each of a kind, or on a signal or an arrival"
                    .to_string(),
            ),
            Whose::Named(id) => {
                if let Some(region) = self.tables.regions.find(id) {
                    self.footprint.regions.insert(region);
                    Ok(Whom::Region(region))
                } else if (self.entity)(id) {
                    self.footprint.anyone = true;
                    Ok(Whom::Entity(id.clone()))
                } else {
                    Err(format!(
                        "No region or entity is called \"{id}\": add it or pick another"
                    ))
                }
            }
        }
    }

    fn whose(&mut self, text: &str) -> Result<Whom, String> {
        let whose = Whose::parse(text)?;
        self.whom(&whose)
    }

    /// Somebody, not a region.
    fn somebody(&mut self, text: &str) -> Result<Whom, String> {
        match self.whose(text)? {
            Whom::Here | Whom::Region(_) => Err(format!(
                "\"{}\" is a place: name an entity, or them",
                if text.trim().is_empty() { "here" } else { text }
            )),
            somebody => Ok(somebody),
        }
    }

    pub(super) fn formula(&mut self, text: &str) -> Result<Formula, String> {
        let parsed = expr::parse(text)?;
        let mut dice = false;
        let mut reads = Vec::new();
        parsed.walk(&mut |e| match e {
            Expr::Stock(id, _) | Expr::Free(id, _) => reads.push(id.clone()),
            Expr::Chance(..) | Expr::Roll(_) | Expr::Successes(..) => dice = true,
            _ => {}
        });
        for id in &reads {
            let resource = self.resource(id.as_str())?;
            self.footprint.reads.insert(resource);
        }
        self.footprint.dice |= dice;
        // Two borrows of the scope: names first, then whose.
        let mut whoms = Vec::new();
        let named = {
            let mut lookup = |sort: Sort, id: &Id| -> Result<u32, String> {
                match sort {
                    Sort::Resource => self.resource(id.as_str()),
                    Sort::Kind => self.tables.kinds.find(id).ok_or_else(|| {
                        format!("There's no kind called \"{id}\": add it to the world's kinds")
                    }),
                    Sort::Route => self.tables.routes.find(id).ok_or_else(|| {
                        format!("There's no route called \"{id}\": add it or pick another")
                    }),
                    Sort::Field | Sort::Relation => Ok(self.tables.words.add(id)),
                }
            };
            parsed.resolve(&mut lookup, &mut |whose: &Whose| {
                whoms.push(whose.clone());
                Ok(whoms.len() - 1)
            })?
        };
        let whoms = whoms
            .iter()
            .map(|whose| self.whom(whose))
            .collect::<Result<Vec<_>, _>>()?;
        let formula: Formula = named.resolve(&mut |_, n| Ok::<_, String>(*n), &mut |at| {
            Ok(whoms[*at].clone())
        })?;
        let mut wrong = None;
        formula.walk(&mut |e| match e {
            Expr::Count(_, Whom::Them | Whom::Entity(_)) => {
                wrong = Some("count. looks at a region: write count.farmer or count.farmer@river");
            }
            Expr::Free(_, Whom::Them | Whom::Entity(_)) => {
                wrong = Some("Only regions have room: write free.grain or free.grain@river");
            }
            Expr::Relation(_, Whom::Region(_)) => {
                wrong = Some("relation. is between entities: name one after the @");
            }
            Expr::Known(_) if !self.them => {
                wrong = Some(
                    "known. reads what \"them\" heard, and nobody is \"them\" here: run it for each of a kind",
                );
            }
            Expr::Relation(..) if !self.them => {
                wrong = Some(
                    "relation. reads how \"them\" feels, and nobody is \"them\" here: run it for each of a kind",
                );
            }
            _ => {}
        });
        match wrong {
            Some(wrong) => Err(wrong.to_string()),
            None => Ok(formula),
        }
    }

    fn amount(&mut self, text: &str) -> Result<Formula, String> {
        let formula = self.formula(if text.trim().is_empty() { "1" } else { text })?;
        if formula.constant().is_some_and(|n| n < 0) {
            return Err(format!(
                "\"{}\" is less than nothing: use a number from 0 up",
                text.trim()
            ));
        }
        Ok(formula)
    }

    fn step(&mut self, step: &StepSpec) -> Result<Step, String> {
        let writes = |scope: &mut Self, resource: u32| {
            scope.footprint.writes.insert(resource);
        };
        Ok(match step {
            StepSpec::Make {
                resource,
                amount,
                to,
            } => {
                let resource = self.resource(resource)?;
                writes(self, resource);
                Step::Make {
                    resource,
                    amount: self.amount(amount)?,
                    to: self.whose(to)?,
                }
            }
            StepSpec::Use {
                resource,
                amount,
                from,
                up_to,
            } => {
                let resource = self.resource(resource)?;
                writes(self, resource);
                Step::Use {
                    resource,
                    amount: self.amount(amount)?,
                    from: self.whose(from)?,
                    up_to: *up_to,
                }
            }
            StepSpec::Move {
                resource,
                amount,
                from,
                to,
                up_to,
            } => {
                let resource = self.resource(resource)?;
                writes(self, resource);
                let (from, to) = (self.whose(from)?, self.whose(to)?);
                if from == to {
                    return Err(
                        "It moves something to where it already is: change from or to".to_string(),
                    );
                }
                let far = |whom: &Whom| matches!(whom, Whom::Region(_));
                if far(&from) || far(&to) {
                    return Err(
                        "Move stays inside a region: use Send to reach another one".to_string()
                    );
                }
                Step::Move {
                    resource,
                    amount: self.amount(amount)?,
                    from,
                    to,
                    up_to: *up_to,
                }
            }
            StepSpec::Send {
                resource,
                amount,
                to,
                with,
                up_to,
            } => {
                let resource = self.resource(resource)?;
                writes(self, resource);
                Step::Send {
                    resource,
                    amount: self.amount(amount)?,
                    to: self.region(to)?,
                    with: match with.trim() {
                        "" => Carrier::Nobody,
                        any if any.starts_with("any ") => {
                            let id = Id::parse(&any[4..])?;
                            Carrier::Any(self.tables.kinds.find(&id).ok_or_else(|| {
                                format!(
                                    "There's no kind called \"{id}\": add it to the world's kinds"
                                )
                            })?)
                        }
                        one => Carrier::One(self.somebody(one)?),
                    },
                    up_to: *up_to,
                }
            }
            StepSpec::Travel { who, to } => Step::Travel {
                who: self.somebody(who)?,
                to: self.region(to)?,
            },
            StepSpec::Set { field, of, value } => Step::Set {
                field: self.tables.words.add(&Id::parse(field)?),
                of: self.whose(of)?,
                value: {
                    let text = value.trim();
                    match text
                        .strip_prefix('"')
                        .and_then(|rest| rest.strip_suffix('"'))
                    {
                        Some(words) if !words.contains('"') => Written::Text(words.to_string()),
                        _ => Written::Number(self.formula(text)?),
                    }
                },
            },
            StepSpec::Signal {
                signal,
                after,
                to,
                about,
                amount,
            } => Step::Signal {
                signal: self.tables.words.add(&Id::parse(signal)?),
                after: self.amount(if after.trim().is_empty() { "0" } else { after })?,
                to: self.other_region(to)?,
                about: self.about(about)?,
                amount: self.formula(if amount.trim().is_empty() {
                    "0"
                } else {
                    amount
                })?,
            },
            StepSpec::Cancel { signal, to, about } => Step::Cancel {
                signal: self.tables.words.add(&Id::parse(signal)?),
                to: self.other_region(to)?,
                about: self.about(about)?,
            },
            StepSpec::Recall { who } => Step::Recall {
                who: self.somebody(who)?,
            },
            StepSpec::Hold { who, ticks } => Step::Hold {
                who: self.somebody(who)?,
                ticks: self.formula(if ticks.trim().is_empty() { "0" } else { ticks })?,
            },
            StepSpec::Release { who } => Step::Release {
                who: self.somebody(who)?,
            },
            StepSpec::Route { route, open } => {
                let id = Id::parse(route)?;
                self.footprint.routes = true;
                Step::Route {
                    route: self.tables.routes.find(&id).ok_or_else(|| {
                        format!("There's no route called \"{id}\": add it or pick another")
                    })?,
                    open: *open,
                }
            }
            StepSpec::Spawn { kind, id, name } => {
                let kind_id = Id::parse(kind)?;
                Step::Spawn {
                    kind: self.tables.kinds.find(&kind_id).ok_or_else(|| {
                        format!("There's no kind called \"{kind_id}\": add it to the world's kinds")
                    })?,
                    id: match id.trim() {
                        "" => None,
                        id => Some(Id::parse(id)?),
                    },
                    name: name.clone(),
                }
            }
            StepSpec::Retire { who, why } => Step::Retire {
                who: self.somebody(who)?,
                why: why.clone(),
            },
            StepSpec::Relate {
                who,
                to,
                relation,
                by,
            } => Step::Relate {
                who: self.somebody(who)?,
                to: self.somebody(to)?,
                relation: self.tables.words.add(&Id::parse(relation)?),
                by: self.formula(by)?,
            },
            StepSpec::Learn { who, field, of } => Step::Learn {
                who: self.somebody(who)?,
                field: self.tables.words.add(&Id::parse(field)?),
                of: self.whose(of)?,
            },
            StepSpec::Hatch { family, .. } if !crate::creature::recipe::is_name(family.trim()) => {
                return Err(format!(
                    "\"{family}\" is no creature family: pick one of the world's"
                ));
            }
            StepSpec::Hatch {
                family,
                from,
                id,
                name,
            } => Step::Hatch {
                family: family.trim().to_string(),
                from: match from.trim() {
                    "" => None,
                    from => Some(self.whose(from)?),
                },
                id: match id.trim() {
                    "" => None,
                    id => Some(Id::parse(id)?),
                },
                name: name.clone(),
            },
            StepSpec::Breed { who, with } => Step::Breed {
                who: self.somebody(who)?,
                with: {
                    self.footprint.dice = true;
                    self.about(with)?
                },
            },
            StepSpec::Grow { who, parts } => Step::Grow {
                who: self.somebody(who)?,
                parts: self.amount(parts)?,
            },
            StepSpec::Mend { who, health } => Step::Mend {
                who: self.somebody(who)?,
                health: self.amount(health)?,
            },
            StepSpec::Hurt {
                who,
                part,
                amount,
                why,
            } => Step::Hurt {
                who: self.somebody(who)?,
                part: Limb::parse(part)?,
                amount: {
                    self.footprint.dice = true;
                    self.amount(amount)?
                },
                why: why.clone(),
            },
            StepSpec::Salvage { heaps, to } => Step::Salvage {
                heaps: self.amount(heaps)?,
                to: self.whose(to)?,
            },
            StepSpec::Remodel { who } => Step::Remodel {
                who: self.somebody(who)?,
            },
            StepSpec::Admit { .. } | StepSpec::Balk { .. } if !self.engine => {
                return Err(
                    "Only the engine says whether physics holds a body: take this step out"
                        .to_string(),
                );
            }
            StepSpec::Admit { want } => Step::Admit { want: *want },
            StepSpec::Balk { want, why } => Step::Balk {
                want: *want,
                why: why.clone(),
            },
            StepSpec::Tell { message } if message.trim().is_empty() => {
                return Err("The message to tell the game is empty: type one".to_string());
            }
            StepSpec::Tell { message } => Step::Tell {
                message: message.trim().to_string(),
            },
            StepSpec::Note { text } => Step::Note { text: text.clone() },
        })
    }

    fn other_region(&mut self, text: &str) -> Result<Option<u32>, String> {
        match text.trim() {
            "" | "here" => Ok(None),
            other => {
                let region = self.region(other)?;
                self.footprint.regions.insert(region);
                Ok(Some(region))
            }
        }
    }

    fn about(&mut self, text: &str) -> Result<Option<Whom>, String> {
        match text.trim() {
            "" => Ok(None),
            who => self.somebody(who).map(Some),
        }
    }
}

/// A command's steps, ready to run. New words it needs are only kept when
/// all of it compiles.
pub struct Request {
    pub only_if: Option<Formula>,
    pub steps: Vec<Step>,
}

///
/// `keep` false only checks it, and leaves the tables as they were.
pub fn compile_command(
    tables: &mut Tables,
    entity: &dyn Fn(&Id) -> bool,
    command: &CommandSpec,
    keep: bool,
) -> Result<Request, String> {
    let words = tables.words.len();
    let mut scope = Scope {
        tables,
        entity,
        them: !command.who.trim().is_empty(),
        engine: command.from == super::creatures::BODIES,
        footprint: Footprint::default(),
    };
    let compiled = (|| {
        let only_if = match command.only_if.trim() {
            "" => None,
            text => Some(scope.formula(text)?),
        };
        let steps = command
            .steps
            .iter()
            .map(|step| scope.step(step))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Request { only_if, steps })
    })();
    if compiled.is_err() || !keep {
        tables.words.truncate(words);
    }
    compiled
}

fn ids<'a>(
    problems: &mut Vec<Problem>,
    sort: &str,
    list: impl Iterator<Item = &'a str>,
) -> Vec<Option<Id>> {
    let mut seen = BTreeSet::new();
    list.enumerate()
        .map(|(row, text)| {
            let place = format!("{sort}:{}", if text.is_empty() { "?" } else { text });
            let id = match Id::parse(text) {
                Ok(id) => id,
                Err(_) if text.trim().is_empty() => {
                    problems.push(Problem {
                        place,
                        message: format!("Number {} has no id: give it a short name", row + 1),
                        warning: false,
                    });
                    return None;
                }
                Err(message) => {
                    problems.push(Problem {
                        place,
                        message,
                        warning: false,
                    });
                    return None;
                }
            };
            if !seen.insert(id.clone()) {
                problems.push(Problem {
                    place,
                    message: format!("Two of them are called \"{id}\": rename one"),
                    warning: false,
                });
                return None;
            }
            Some(id)
        })
        .collect()
}

/// Everything wrong or odd with a world, for whoever is writing it. The
/// editor hasn't the engine plugins a game has, so a rule that runs one's
/// code only gets a note here and is checked when the game starts.
pub fn check(spec: &LivingSpec) -> Vec<Problem> {
    let mut here = spec.clone();
    let mut notes = Vec::new();
    here.rules.retain(|rule| {
        let plugin = rule.provider.trim();
        if !plugin.is_empty() {
            notes.push(Problem {
                place: format!("rule:{}", rule.id),
                message: format!(
                    "It runs \"{plugin}\", which only a game with that engine plugin has: it is checked when the game starts"
                ),
                warning: true,
            });
        }
        plugin.is_empty()
    });
    let found = match compile(&here, &mut Tables::default(), &Providers::default()) {
        Ok((_, warnings)) => warnings,
        Err(problems) => problems,
    };
    found.into_iter().chain(notes).collect()
}

/// Looks every name up in `tables`, adding the new ones, and makes the rules
/// ready. Any problem that isn't a warning means the world doesn't start.
pub fn compile(
    spec: &LivingSpec,
    tables: &mut Tables,
    providers: &Providers,
) -> Result<(Compiled, Vec<Problem>), Vec<Problem>> {
    let mut problems = Vec::new();
    let mut fault = |place: &str, message: String| {
        problems.push(Problem {
            place: place.to_string(),
            message,
            warning: false,
        })
    };
    if spec.clock.tick_millis == 0 {
        fault(
            "clock",
            "A world tick lasts no time: use at least 1 ms".into(),
        );
    }
    if spec.clock.day_ticks < 1 {
        fault("clock", "A day has no ticks: use at least 1".into());
    }
    if spec.clock.away && spec.clock.away_limit < 1 {
        fault(
            "clock",
            "Time away counts but its limit is nothing: raise the limit or turn it off".into(),
        );
    }
    if spec.regions.is_empty() {
        fault("world", "It has no regions: add one".into());
    }
    let resources = ids(
        &mut problems,
        "resource",
        spec.resources.iter().map(|r| r.id.as_str()),
    );
    let kinds = ids(
        &mut problems,
        "kind",
        spec.kinds.iter().map(|k| k.id.as_str()),
    );
    let regions = ids(
        &mut problems,
        "region",
        spec.regions.iter().map(|r| r.id.as_str()),
    );
    let routes = ids(
        &mut problems,
        "route",
        spec.routes.iter().map(|r| r.id.as_str()),
    );
    let entities = ids(
        &mut problems,
        "entity",
        spec.entities.iter().map(|e| e.id.as_str()),
    );
    let rules = ids(
        &mut problems,
        "rule",
        spec.rules.iter().map(|r| r.id.as_str()),
    );
    for (names, found) in [
        (&mut tables.resources, &resources),
        (&mut tables.kinds, &kinds),
        (&mut tables.regions, &regions),
        (&mut tables.routes, &routes),
        (&mut tables.rules, &rules),
    ] {
        for id in found.iter().flatten() {
            names.add(id);
        }
    }
    let mut named: BTreeSet<Id> = entities.iter().flatten().cloned().collect();
    for region in regions.iter().flatten() {
        if named.contains(region) {
            problems.push(Problem {
                place: format!("region:{region}"),
                message: format!("An entity is called \"{region}\" too: rename one"),
                warning: false,
            });
        }
    }
    for rule in &spec.rules {
        for step in rule.steps.iter().chain(&rule.otherwise) {
            if let StepSpec::Spawn { id, .. } = step
                && let Ok(id) = Id::parse(id)
            {
                named.insert(id);
            }
        }
    }
    check_places(spec, tables, &mut problems);

    let is_entity = |id: &Id| named.contains(id);
    let mut compiled = Compiled {
        listens: vec![Listens::default(); tables.regions.len()],
        ways: vec![Vec::new(); tables.regions.len()],
        day: spec.clock.day_ticks.max(1),
        ..Default::default()
    };
    match super::materials::Controls::compile(spec, tables) {
        Ok(controls) => compiled.controls = controls,
        Err(message) => problems.push(super::materials::problem(message)),
    }
    problems.extend(super::creatures::check(spec, tables, &is_entity));
    for (rule, id) in spec.rules.iter().zip(&rules) {
        let Some(id) = id else { continue };
        if !rule.enabled {
            continue;
        }
        let place = format!("rule:{id}");
        match compile_rule(rule, id, spec, tables, &is_entity, providers) {
            Ok((rule, warnings)) => {
                problems.extend(warnings.into_iter().map(|message| Problem {
                    place: place.clone(),
                    message,
                    warning: true,
                }));
                compiled.rules.push(rule);
            }
            Err(message) => problems.push(Problem {
                place,
                message,
                warning: false,
            }),
        }
    }
    unset_fields(spec, &mut problems);
    if problems.iter().any(|p| !p.warning) {
        return Err(problems);
    }
    listen(&mut compiled, spec, tables);
    for route in &spec.routes {
        let find = |names: &Names, text: &str| Id::parse(text).ok().and_then(|id| names.find(&id));
        if let (Some(at), Some(from), Some(to)) = (
            find(&tables.routes, &route.id),
            find(&tables.regions, &route.from),
            find(&tables.regions, &route.to),
        ) {
            compiled.ways[from as usize].push(at);
            compiled.ways[to as usize].push(at);
        }
    }
    compiled.digest = digest(spec, &compiled);
    Ok((compiled, problems))
}

fn check_places(spec: &LivingSpec, tables: &mut Tables, problems: &mut Vec<Problem>) {
    let mut fault = |place: String, message: String| {
        problems.push(Problem {
            place,
            message,
            warning: false,
        })
    };
    let known = |names: &Names, text: &str| Id::parse(text).ok().and_then(|id| names.find(&id));
    let mut amounts = |place: &str, what: &str, stock: &BTreeMap<String, i64>| {
        for (resource, amount) in stock {
            if known(&tables.resources, resource).is_none() {
                fault(
                    place.to_string(),
                    format!(
                        "There's no resource called \"{resource}\": add it to the world's resources"
                    ),
                );
            }
            if *amount < 0 {
                fault(
                    place.to_string(),
                    format!("Its {what} of {resource} is less than nothing: use 0 or more"),
                );
            }
        }
    };
    for region in &spec.regions {
        let place = format!("region:{}", region.id);
        amounts(&place, "stock", &region.stock);
        amounts(&place, "room", &region.room);
    }
    for entity in &spec.entities {
        amounts(&format!("entity:{}", entity.id), "stock", &entity.stock);
    }
    for region in &spec.regions {
        let folded = |map: &BTreeMap<String, i64>, wanted: &str| {
            map.iter()
                .find(|(key, _)| Id::parse(key).ok() == Id::parse(wanted).ok())
                .map(|(_, amount)| *amount)
        };
        for (resource, amount) in &region.stock {
            if let Some(room) = folded(&region.room, resource)
                && *amount > room
            {
                fault(
                    format!("region:{}", region.id),
                    format!(
                        "It starts with {amount} {resource} and has room for {room}: lower the stock or raise the room"
                    ),
                );
            }
        }
        if !region.center.iter().all(|n| n.is_finite())
            || !region.radius.is_finite()
            || region.radius < 0.0
        {
            fault(
                format!("region:{}", region.id),
                "Its place isn't a number: type its center and radius again".into(),
            );
        }
    }
    for route in &spec.routes {
        let place = format!("route:{}", route.id);
        let (from, to) = (
            known(&tables.regions, &route.from),
            known(&tables.regions, &route.to),
        );
        for (end, text) in [(from, &route.from), (to, &route.to)] {
            if end.is_none() {
                fault(
                    place.clone(),
                    format!("There's no region called \"{text}\": pick where it goes"),
                );
            }
        }
        if from.is_some() && from == to {
            fault(place.clone(), "It goes nowhere: pick two regions".into());
        }
        if route.ticks < 1 {
            fault(
                place,
                "A trip on it takes no time: use at least 1 tick".into(),
            );
        }
    }
    for entity in &spec.entities {
        let place = format!("entity:{}", entity.id);
        if known(&tables.kinds, &entity.kind).is_none() {
            fault(
                place.clone(),
                format!(
                    "There's no kind called \"{}\": add it to the world's kinds",
                    entity.kind
                ),
            );
        }
        if known(&tables.regions, &entity.home).is_none() {
            fault(
                place.clone(),
                format!(
                    "There's no region called \"{}\": pick where it lives",
                    entity.home
                ),
            );
        }
        for relation in &entity.relations {
            let there = Id::parse(&relation.to).is_ok_and(|to| {
                spec.entities
                    .iter()
                    .any(|e| Id::parse(&e.id).is_ok_and(|id| id == to))
            });
            if !there {
                fault(
                    place.clone(),
                    format!("It knows nobody called \"{}\": pick an entity", relation.to),
                );
            }
            if let Err(message) = Id::parse(&relation.relation) {
                fault(place.clone(), message);
            }
        }
    }
    for crowd in &spec.crowds {
        let place = format!("crowd:{}", crowd.resource);
        if known(&tables.resources, &crowd.resource).is_none() {
            fault(
                place.clone(),
                format!(
                    "There's no resource called \"{}\": add it to the world's resources",
                    crowd.resource
                ),
            );
        }
        if crowd.each < 1 {
            fault(place, "One actor stands for none: use 1 or more".into());
        }
    }
    for (place, fields) in spec
        .regions
        .iter()
        .map(|r| (format!("region:{}", r.id), &r.fields))
        .chain(
            spec.entities
                .iter()
                .map(|e| (format!("entity:{}", e.id), &e.fields)),
        )
    {
        for field in fields.keys() {
            if let Err(message) = Id::parse(field) {
                fault(place.clone(), message);
            }
        }
    }
}

fn compile_rule(
    rule: &RuleSpec,
    id: &Id,
    spec: &LivingSpec,
    tables: &mut Tables,
    entity: &dyn Fn(&Id) -> bool,
    providers: &Providers,
) -> Result<(Rule, Vec<String>), String> {
    let mut warnings = Vec::new();
    let each = match rule.each.trim() {
        "" => None,
        kind => {
            let kind = Id::parse(kind)?;
            Some(tables.kinds.find(&kind).ok_or_else(|| {
                format!("There's no kind called \"{kind}\": add it to the world's kinds")
            })?)
        }
    };
    let mut regions = Vec::new();
    for wanted in &rule.regions {
        match wanted.trim().strip_prefix('#') {
            Some(tag) => {
                let found: Vec<u32> = spec
                    .regions
                    .iter()
                    .filter(|r| r.tags.iter().any(|t| t.trim().eq_ignore_ascii_case(tag)))
                    .filter_map(|r| tables.regions.find(&Id::parse(&r.id).ok()?))
                    .collect();
                if found.is_empty() {
                    warnings.push(format!(
                        "No region is tagged #{tag}: tag one, or this rule never runs"
                    ));
                }
                regions.extend(found);
            }
            None => {
                let region = Id::parse(wanted)?;
                regions.push(tables.regions.find(&region).ok_or_else(|| {
                    format!("There's no region called \"{region}\": add it or pick another")
                })?);
            }
        }
    }
    if rule.regions.is_empty() {
        regions.extend(
            spec.regions
                .iter()
                .filter_map(|r| tables.regions.find(&Id::parse(&r.id).ok()?)),
        );
    }
    regions.sort_unstable();
    regions.dedup();

    let mut scope = Scope {
        tables,
        entity,
        them: false,
        engine: false,
        footprint: Footprint::default(),
    };
    let trigger = match &rule.trigger {
        TriggerSpec::Every { ticks, offset } => {
            if *ticks < 1 {
                return Err("It waits no time between runs: use at least 1 tick".to_string());
            }
            if *offset < 0 {
                return Err("Its first run is before the world starts: use 0 or more".to_string());
            }
            Trigger::Every {
                ticks: *ticks,
                offset: *offset,
            }
        }
        TriggerSpec::Signal { signal } => {
            Trigger::Signal(scope.tables.words.add(&Id::parse(signal)?))
        }
        TriggerSpec::Arrival { resource } => Trigger::Arrival(match resource.trim() {
            "" => None,
            resource => Some(scope.resource(resource)?),
        }),
        TriggerSpec::Stock {
            resource,
            below,
            amount,
        } => {
            let resource = scope.resource(resource)?;
            scope.footprint.reads.insert(resource);
            Trigger::Stock {
                resource,
                below: *below,
                amount: *amount,
            }
        }
        TriggerSpec::Random { rate } => {
            let rate = scope.formula(rate)?;
            if scope.footprint.dice {
                return Err(
                    "Its rate rolls dice: use a steady formula, the waiting is random already"
                        .to_string(),
                );
            }
            let mut moves = false;
            rate.walk(&mut |e| {
                moves |= matches!(
                    e,
                    Expr::Tick
                        | Expr::Day
                        | Expr::Hour
                        | Expr::Amount
                        | Expr::Short
                        | Expr::Stock(_, Whom::Entity(_))
                        | Expr::Field(_, Whom::Entity(_))
                        | Expr::FieldIs(_, Whom::Entity(_), ..)
                );
            });
            if moves {
                return Err(
                    "Its rate depends on the time or on one entity: have another rule set a field here, and read that"
                        .to_string(),
                );
            }
            Trigger::Random(rate)
        }
    };
    scope.them = each.is_some() || matches!(trigger, Trigger::Signal(_) | Trigger::Arrival(_));

    let (body, footprint) = if rule.provider.trim().is_empty() {
        if rule.steps.is_empty() && rule.otherwise.is_empty() {
            return Err("It does nothing: add a step".to_string());
        }
        let only_if = match rule.only_if.trim() {
            "" => None,
            text => Some(scope.formula(text)?),
        };
        if only_if.is_none() && !rule.otherwise.is_empty() {
            warnings
                .push("Its else steps never run: add an if, or move them to its steps".to_string());
        }
        let steps = rule
            .steps
            .iter()
            .map(|step| scope.step(step))
            .collect::<Result<Vec<_>, _>>()?;
        let otherwise = rule
            .otherwise
            .iter()
            .map(|step| scope.step(step))
            .collect::<Result<Vec<_>, _>>()?;
        (
            Body::Steps {
                only_if,
                steps,
                otherwise,
            },
            scope.footprint,
        )
    } else {
        if !rule.steps.is_empty() || !rule.otherwise.is_empty() || !rule.only_if.is_empty() {
            return Err(
                "It has both a provider and steps of its own: clear one of them".to_string(),
            );
        }
        let code = providers.get(&rule.provider).ok_or_else(|| {
            format!(
                "Nothing here provides \"{}\": install the engine plugin that does, or use steps",
                rule.provider
            )
        })?;
        let mut declared = super::provider::Declared::new(&mut scope);
        code.declare(&rule.settings, &mut declared)?;
        (
            Body::Provider {
                code,
                settings: rule.settings.clone(),
            },
            scope.footprint,
        )
    };
    if rule.retry < 0 {
        return Err("It can't try again in the past: set retry to 0 or more ticks".to_string());
    }
    if rule.retry > 0 && matches!(trigger, Trigger::Every { .. } | Trigger::Random(_)) {
        return Err(
            "It comes round again on its own: leave retry at 0, or set it off with a signal"
                .to_string(),
        );
    }
    let law = steady(&trigger, each, &body, rule.quiet);
    Ok((
        Rule {
            id: tables.rules.add(id),
            name: if rule.name.trim().is_empty() {
                id.short().to_string()
            } else {
                rule.name.clone()
            },
            trigger,
            phase: rule.phase,
            each,
            body,
            quiet: rule.quiet,
            retry: (rule.retry, rule.tries),
            regions,
            footprint,
            hash: id.stable_hash(),
            law,
        },
        warnings,
    ))
}

impl super::provider::Lookup for Scope<'_> {
    fn reads(&mut self, resource: &str) -> Result<(), String> {
        let resource = self.resource(resource)?;
        self.footprint.reads.insert(resource);
        Ok(())
    }

    fn writes(&mut self, resource: &str) -> Result<(), String> {
        let resource = self.resource(resource)?;
        self.footprint.writes.insert(resource);
        Ok(())
    }

    fn reaches(&mut self, region: &str) -> Result<(), String> {
        let region = self.region(region)?;
        self.footprint.regions.insert(region);
        Ok(())
    }

    fn dice(&mut self) {
        self.footprint.dice = true;
    }
}

/// The law a rule follows, when all it does is add or take a fixed amount of
/// one thing, every so often, with nothing deciding whether.
fn steady(trigger: &Trigger, each: Option<u32>, body: &Body, quiet: bool) -> Option<Law> {
    let Body::Steps {
        only_if: None,
        steps,
        otherwise,
    } = body
    else {
        return None;
    };
    if !quiet
        || each.is_some()
        || !matches!(trigger, Trigger::Every { .. })
        || !otherwise.is_empty()
    {
        return None;
    }
    match steps.as_slice() {
        [
            Step::Make {
                resource,
                amount,
                to: Whom::Here,
            },
        ] => Some(Law {
            resource: *resource,
            change: amount.constant()?,
        }),
        [
            Step::Use {
                resource,
                amount,
                from: Whom::Here,
                up_to: true,
            },
        ] => Some(Law {
            resource: *resource,
            change: -amount.constant()?,
        }),
        _ => None,
    }
}

/// Files each rule under the regions it runs in, and settles where a law may
/// stand in for running tick by tick.
fn listen(compiled: &mut Compiled, spec: &LivingSpec, tables: &Tables) {
    let mut room: BTreeSet<(u32, u32)> = BTreeSet::new();
    for region in &spec.regions {
        let Some(at) = Id::parse(&region.id)
            .ok()
            .and_then(|id| tables.regions.find(&id))
        else {
            continue;
        };
        for resource in region.room.keys() {
            if let Some(resource) = Id::parse(resource)
                .ok()
                .and_then(|id| tables.resources.find(&id))
            {
                room.insert((at, resource));
            }
        }
    }
    for (place, rule) in compiled.rules.iter().enumerate() {
        let place = place as u32;
        for region in &rule.regions {
            let listens = &mut compiled.listens[*region as usize];
            match &rule.trigger {
                Trigger::Every { .. } => listens.every.push(place),
                Trigger::Random(_) => listens.random.push(place),
                Trigger::Arrival(_) => listens.arrival.push(place),
                Trigger::Signal(signal) => listens.signal.push((*signal, place)),
                Trigger::Stock { resource, .. } => listens.stock.push((*resource, place)),
            }
        }
    }
    let rules = &compiled.rules;
    for (region, listens) in compiled.listens.iter_mut().enumerate() {
        let region = region as u32;
        let steady: Vec<(u32, Law)> = listens
            .every
            .iter()
            .filter_map(|place| Some((*place, rules[*place as usize].law?)))
            .collect();
        for (place, law) in &steady {
            let name = tables.resources.get(law.resource);
            let refusal = if let Some((other, _)) = steady
                .iter()
                .find(|(other, l)| other != place && l.resource == law.resource)
            {
                Some(format!(
                    "\"{}\" steadily changes {name} here too, and the order they stop at a limit matters",
                    rules[*other as usize].name
                ))
            } else if let Some((_, watcher)) = listens
                .stock
                .iter()
                .find(|(resource, _)| *resource == law.resource)
            {
                Some(format!(
                    "\"{}\" waits for {name} to cross a line, so every change counts",
                    rules[*watcher as usize].name
                ))
            } else if law.change < 0 && room.contains(&(region, law.resource)) {
                Some(format!(
                    "shipments may be waiting for room for {name}, so every change counts"
                ))
            } else if rules.iter().any(|rule| {
                matches!(rule.trigger, Trigger::Random(_))
                    && rule.footprint.reads.contains(&law.resource)
                    && (rule.regions.contains(&region) || rule.footprint.regions.contains(&region))
            }) {
                Some(format!(
                    "a random rule's rate depends on {name}, so every change counts"
                ))
            } else {
                None
            };
            match refusal {
                Some(why) => listens.not_laws.push((*place, why)),
                None => listens.laws.push(*place),
            }
        }
    }
}

/// Warns about fields that are read and never written anywhere in the spec.
/// The game may still write one through a command.
fn unset_fields(spec: &LivingSpec, problems: &mut Vec<Problem>) {
    let mut set: BTreeSet<Id> = spec
        .regions
        .iter()
        .flat_map(|r| r.fields.keys())
        .chain(spec.entities.iter().flat_map(|e| e.fields.keys()))
        .filter_map(|field| Id::parse(field).ok())
        .collect();
    // A body writes these about itself, and a mind tells its region.
    let families = spec.creatures.iter().flat_map(|c| &c.families);
    let mut signals: BTreeSet<Id> = BTreeSet::new();
    for family in families {
        set.extend(
            super::creatures::field_names(&family.recipe).filter_map(|f| Id::parse(&f).ok()),
        );
        let moods = family.recipe.mind.moods.iter();
        signals.extend(
            moods
                .flat_map(|m| &m.until)
                .filter_map(|u| Id::parse(&u.tell).ok()),
        );
    }
    for step in spec
        .rules
        .iter()
        .flat_map(|r| r.steps.iter().chain(&r.otherwise))
    {
        match step {
            StepSpec::Set { field, .. } => set.extend(Id::parse(field).ok()),
            StepSpec::Signal { signal, .. } => signals.extend(Id::parse(signal).ok()),
            _ => {}
        }
    }
    let providers = spec.rules.iter().any(|r| !r.provider.is_empty());
    for rule in spec.rules.iter().filter(|r| r.enabled) {
        let place = || format!("rule:{}", rule.id);
        if let TriggerSpec::Signal { signal } = &rule.trigger
            && let Ok(id) = Id::parse(signal)
            && !signals.contains(&id)
            && !providers
        {
            problems.push(Problem {
                place: place(),
                message: format!(
                    "No rule sends the signal \"{id}\": it only runs if the game sends it"
                ),
                warning: true,
            });
        }
        let mut formulas = vec![rule.only_if.as_str()];
        if let TriggerSpec::Random { rate } = &rule.trigger {
            formulas.push(rate);
        }
        for step in rule.steps.iter().chain(&rule.otherwise) {
            match step {
                StepSpec::Make { amount, .. }
                | StepSpec::Use { amount, .. }
                | StepSpec::Move { amount, .. }
                | StepSpec::Send { amount, .. } => formulas.push(amount),
                StepSpec::Set { value, .. } => formulas.push(value),
                StepSpec::Signal { after, amount, .. } => formulas.extend([after.as_str(), amount]),
                StepSpec::Relate { by, .. } => formulas.push(by),
                _ => {}
            }
        }
        let mut unset = BTreeSet::new();
        for formula in formulas {
            if let Ok(parsed) = expr::parse(formula) {
                parsed.walk(&mut |e| {
                    if let Expr::Field(id, _) | Expr::FieldIs(id, ..) = e
                        && !set.contains(id)
                    {
                        unset.insert(id.clone());
                    }
                });
            }
        }
        for id in unset {
            problems.push(Problem {
                place: place(),
                message: format!(
                    "Nothing here sets the field \"{id}\", so it reads 0: check its spelling, or set it from the game"
                ),
                warning: true,
            });
        }
    }
}

/// Names this exact set of rules, so a save knows when they changed. Places
/// on the map and what things look like don't count.
fn digest(spec: &LivingSpec, compiled: &Compiled) -> String {
    let mut spec = spec.clone();
    for region in &mut spec.regions {
        region.scene = String::new();
        region.center = [0.0; 3];
        region.radius = 0.0;
        region.name = String::new();
    }
    for route in &mut spec.routes {
        route.path.clear();
    }
    for kind in &mut spec.kinds {
        kind.actor = String::new();
        kind.name = String::new();
    }
    spec.crowds.clear();
    if spec.materials.is_none() {
        spec.limits = Limits::default();
        spec.clock = Clock {
            day_ticks: spec.clock.day_ticks,
            seed: spec.clock.seed,
            ..Default::default()
        };
    }
    // The recipe can be much larger than the field. Keep the same byte order.
    use sha2::{Digest, Sha256};
    let mut stream = std::io::BufWriter::new(Sha256::new());
    let mut digest = match serde_json::to_writer(&mut stream, &spec) {
        Ok(()) => stream.into_inner().expect("in-memory digest"),
        Err(_) => Sha256::new(),
    };
    for rule in &compiled.rules {
        if let Body::Provider { code, .. } = &rule.body {
            digest.update(format!("|{}@{}", code.id(), code.version()));
        }
    }
    let hash = digest.finalize();
    hash.iter().take(16).map(|b| format!("{b:02x}")).collect()
}
