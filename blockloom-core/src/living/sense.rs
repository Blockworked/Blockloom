//! What a running game sees of its living world, and how its blocks and
//! scripts ask for things. Every way to act ends up as a [`CommandSpec`], so
//! a block, a script and a test all go through the same door.

use super::id::Id;
use super::rules::Tables;
use super::spec::{CommandSpec, StepSpec};
use super::state::{Holder, Outcome, Place};
use super::world::{Answer, World};
use crate::value::Evaluated;
use rustc_hash::FxHashMap;
use std::cell::RefCell;
use std::sync::{Arc, Mutex, MutexGuard};

/// An actor standing in for somebody: who, and the owner number they had
/// when it started to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Standing {
    pub who: Id,
    pub owner: u64,
    /// The part of their body it is, as `path#number`, when it isn't all of
    /// them.
    pub part: Option<String>,
    /// It is of a creature's body.
    pub body: bool,
}

/// What this thread's blocks read. The host fills it in each fixed step.
#[derive(Default)]
pub struct LivingSense {
    pub world: Option<Arc<Mutex<World>>>,
    /// Why there is no world to read.
    pub trouble: String,
    /// Shared saves report the disk worker's last completed ticket.
    pub saved_tick: Option<i64>,
    pub saving: bool,
    pub save_error: String,
    /// Actors on screen standing in for somebody.
    pub standing: FxHashMap<String, Standing>,
    /// The last answer each asking actor got. Empty is yes.
    pub answers: FxHashMap<String, String>,
    /// The news being told this step: where and about whom.
    pub news: (String, String),
}

thread_local! {
    static SENSE: RefCell<LivingSense> = RefCell::default();
}

pub fn update<R>(f: impl FnOnce(&mut LivingSense) -> R) -> R {
    SENSE.with(|sense| f(&mut sense.borrow_mut()))
}

fn lock(world: &Mutex<World>) -> MutexGuard<'_, World> {
    world.lock().unwrap_or_else(|e| e.into_inner())
}

fn with_world<R>(f: impl FnOnce(&World) -> Result<R, String>) -> Result<R, String> {
    SENSE.with(|sense| {
        let sense = sense.borrow();
        match &sense.world {
            Some(world) => f(&lock(world)),
            None if sense.trouble.is_empty() => Err(
                "This game has no living world here: turn it on in the Living world panel"
                    .to_string(),
            ),
            None => Err(sense.trouble.clone()),
        }
    })
}

/// A region or somebody, by id or by the actor that stands in for them. `me`
/// is who the asking actor stands in for.
fn holder(world: &World, me: &str, text: &str) -> Result<Holder, String> {
    let s = world.state();
    let text = text.trim();
    let id = if matches!(text, "" | "me" | "myself") {
        standing(me)
            .ok_or("This actor doesn't stand in for anybody: name a region or somebody")?
            .who
    } else if let Some(standing) = standing(text) {
        standing.who
    } else {
        Id::parse(text)?
    };
    s.region(&id)
        .map(Holder::Region)
        .or_else(|| s.entity(&id).map(Holder::Entity))
        .ok_or_else(|| format!("No region or person is called \"{id}\": check the name"))
}

fn somebody(world: &World, me: &str, text: &str) -> Result<u32, String> {
    match holder(world, me, text)? {
        Holder::Entity(who) => Ok(who),
        Holder::Region(_) => Err(format!("\"{}\" is a region: name a person", text.trim())),
    }
}

/// Whether an actor is of some creature's body, the first part of it too.
pub fn is_part(actor: &str) -> bool {
    SENSE.with(|sense| {
        let sense = sense.borrow();
        sense.standing.get(actor).is_some_and(|s| s.body)
    })
}

fn standing(actor: &str) -> Option<Standing> {
    SENSE.with(|sense| sense.borrow().standing.get(actor).cloned())
}

fn text(text: impl Into<String>) -> Evaluated {
    Evaluated::Text(text.into())
}

fn number(n: i64) -> Evaluated {
    Evaluated::Number(n as f64)
}

pub fn read_stock(me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    let (resource, place) = (args[0].as_text(), args[1].as_text());
    with_world(|world| {
        let of = holder(world, me, &place)?;
        let id = Id::parse(&resource)?;
        let resource = find_resource(&world.state().tables, &id)?;
        Ok(number(world.stock(of, resource)))
    })
}

fn find_resource(tables: &Tables, id: &Id) -> Result<u32, String> {
    tables
        .resources
        .find(id)
        .ok_or_else(|| format!("There's no resource called \"{id}\": add it to the living world"))
}

pub fn read_field(me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    use super::spec::Datum;
    use super::state::field_of;
    let (field, place) = (args[0].as_text(), args[1].as_text());
    with_world(|world| {
        if let Some(cell) = place.trim().strip_prefix('@') {
            if matches!(field.trim(), "saved_tick" | "saving" | "save_error")
                && world
                    .spec()
                    .materials
                    .as_ref()
                    .is_some_and(|f| !f.checkpoint_plugin.is_empty())
            {
                world.material_value(cell, "tick")?;
                return SENSE.with(|sense| {
                    let sense = sense.borrow();
                    let tick = sense.saved_tick.unwrap_or(-1);
                    Ok(match field.trim() {
                        "saving" => number(sense.saving.into()),
                        "save_error" => text(sense.save_error.clone()),
                        _ if tick > 1 << 53 => text(tick.to_string()),
                        _ => number(tick),
                    })
                });
            }
            let value = world.material_value(cell, field.trim())?;
            if value.unsigned_abs() > 1 << 53 {
                return Ok(text(value.to_string()));
            }
            return Ok(number(value));
        }
        let of = holder(world, me, &place)?;
        let s = world.state();
        let fields = match of {
            Holder::Region(at) => &s.regions[at as usize].fields,
            Holder::Entity(who) => &s.entities[who as usize].fields,
        };
        let value = s
            .tables
            .words
            .find(&Id::parse(&field)?)
            .and_then(|field| field_of(fields, field));
        Ok(match value {
            Some(Datum::Number(n)) => number(*n),
            Some(Datum::Text(words)) => text(words.clone()),
            None => text(""),
        })
    })
}

/// What `about somebody` can answer.
pub const ABOUT: &[&str] = &[
    "region",
    "going to",
    "ticks to go",
    "home",
    "name",
    "kind",
    "alive",
];

pub fn read_about(me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    let (what, who) = (args[0].as_text(), args[1].as_text());
    with_world(|world| {
        let who = somebody(world, me, &who)?;
        let s = world.state();
        let e = &s.entities[who as usize];
        let region = |at: u32| text(s.tables.regions.get(at).short());
        let trip = match e.place {
            Place::Road(id) => s.events.trip(id).map(|(_, trip)| trip),
            _ => None,
        };
        Ok(match what.as_str() {
            "going to" => trip.map_or(text(""), |trip| region(trip.to)),
            "ticks to go" => number(trip.map_or(0, |trip| trip.ahead(s.tick))),
            "home" => region(e.home),
            "name" => text(e.name.clone()),
            "kind" => text(s.tables.kinds.get(e.kind).short()),
            "alive" => Evaluated::Bool(!matches!(e.place, Place::Gone(_))),
            _ => match e.place {
                Place::In(at) => region(at),
                _ => text(""),
            },
        })
    })
}

pub fn read_count(_me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    let (kind, place) = (args[0].as_text(), args[1].as_text());
    with_world(|world| {
        let s = world.state();
        let id = Id::parse(&place)?;
        let at = s
            .region(&id)
            .ok_or_else(|| format!("There's no region called \"{id}\": check the name"))?;
        let here = &s.regions[at as usize];
        if matches!(kind.trim(), "" | "any" | "anyone") {
            return Ok(number(here.here.len() as i64));
        }
        let kind = Id::parse(&kind)?;
        let kind = s
            .tables
            .kinds
            .find(&kind)
            .ok_or_else(|| format!("There's no kind called \"{kind}\": check the name"))?;
        Ok(number(i64::from(here.kinds[kind as usize])))
    })
}

pub const TIMES: &[&str] = &["tick", "hour", "day", "ticks behind"];

pub fn read_time(_me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    let what = args[0].as_text();
    with_world(|world| {
        let (tick, day) = (world.tick(), world.rules().day);
        Ok(number(match what.as_str() {
            "hour" => tick % day,
            "day" => tick / day,
            "ticks behind" => world.behind(),
            _ => tick,
        }))
    })
}

/// Who an actor stands in for, or nobody.
pub fn read_who(_me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    let actor = args[0].as_text();
    Ok(text(
        standing(&actor).map_or(String::new(), |s| s.who.short().to_string()),
    ))
}

/// Who of a kind stands nearest to an actor, by where their actors are.
pub fn read_nearest(_me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    let (kind, within, actor) = (args[0].as_text(), args[1].as_number()?, args[2].as_text());
    let any = matches!(kind.trim(), "" | "any" | "anyone");
    let kind = if any { None } else { Some(Id::parse(&kind)?) };
    let here = crate::sense::read(|s| s.find(&actor).map(|a| a.position));
    let here = here.ok_or_else(|| format!("There's no actor \"{actor}\": check the name"))?;
    with_world(|world| {
        let s = world.state();
        let kind = kind.and_then(|kind| s.tables.kinds.find(&kind));
        if kind.is_none() && !any {
            return Err("There's no such kind: check the name".into());
        }
        let ours: Vec<String> = SENSE.with(|sense| {
            let sense = sense.borrow();
            let whole = sense.standing.iter().filter(|(_, at)| at.part.is_none());
            whole
                .filter(|(_, at)| {
                    kind.is_none_or(|kind| {
                        s.entity(&at.who)
                            .is_some_and(|who| s.entities[who as usize].kind == kind)
                    })
                })
                .map(|(id, _)| id.clone())
                .collect()
        });
        let nearest = crate::sense::read(|sensors| {
            ours.into_iter()
                .filter(|id| *id != actor)
                .filter_map(|id| {
                    let at = sensors.find(&id)?.position;
                    let far: f64 = (0..3).map(|i| f64::from(at[i] - here[i]).powi(2)).sum();
                    Some((far.sqrt(), id))
                })
                .filter(|(far, _)| *far <= within)
                .min_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)))
        });
        Ok(text(nearest.map(|(_, id)| id).unwrap_or_default()))
    })
}

pub const PARTS: &[&str] = &["name", "role", "path", "health"];

/// Which part of a creature an actor is.
pub fn read_part(_me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    let (what, actor) = (args[0].as_text(), args[1].as_text());
    let Some(hit) = standing(&actor) else {
        return Ok(text(""));
    };
    with_world(|world| {
        let who = world.state().entity(&hit.who);
        let Some((creature, recipe)) = who.and_then(|who| world.recipe_of(who)) else {
            return Ok(text(""));
        };
        let path = hit.part.as_deref().unwrap_or("#1");
        let (path, nth) = path.rsplit_once('#').unwrap_or((path, "0"));
        let held = creature
            .part(path)
            .filter(|p| path.is_empty() || p.number.to_string() == nth);
        let Some((held, at)) = held.zip(creature.plan.find(path)) else {
            return Ok(text(""));
        };
        let spec = &recipe.parts[creature.plan.parts[at].part];
        Ok(match what.as_str() {
            "role" => text(spec.role.word()),
            "path" => text(path),
            "health" => number(held.health),
            _ => text(spec.title()),
        })
    })
}

/// The actor standing in for somebody, or nothing while they are out of sight.
pub fn read_actor(_me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    let who = Id::parse(&args[0].as_text())?;
    Ok(text(SENSE.with(|sense| {
        sense
            .borrow()
            .standing
            .iter()
            .filter(|(_, standing)| standing.who == who && standing.part.is_none())
            .map(|(actor, _)| actor.clone())
            .min()
            .unwrap_or_default()
    })))
}

pub fn read_answer(me: &str, _: &[Evaluated]) -> Result<Evaluated, String> {
    Ok(text(SENSE.with(|sense| {
        sense.borrow().answers.get(me).cloned().unwrap_or_default()
    })))
}

pub const NEWS: &[&str] = &["region", "person"];

pub fn read_news(_me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    let person = args[0].as_text() == "person";
    Ok(text(SENSE.with(|sense| {
        let sense = sense.borrow();
        if person {
            sense.news.1.clone()
        } else {
            sense.news.0.clone()
        }
    })))
}

// ── Asking ──────────────────────────────────────────────────────────────

/// The statements that ask the world for something.
pub const ASKS: &[&str] = &[
    "living_change",
    "living_move",
    "living_send",
    "living_travel",
    "living_set",
    "living_signal",
    "living_cancel",
    "living_hold",
    "living_release",
    "living_route",
    "living_retire",
    "living_hurt",
    "living_ask",
];

/// A whole amount out of a block's slot.
fn whole(value: &Evaluated) -> Result<i64, String> {
    let n = value.as_number()?;
    if n.fract() != 0.0 || n.abs() > 1e15 {
        return Err(format!(
            "The living world counts in whole numbers and this is {n}: round it first"
        ));
    }
    Ok(n as i64)
}

/// What one of the [`ASKS`] asks for, from the actor that ran it.
pub fn asked(
    world: &World,
    verb: &str,
    me: &str,
    args: &[Evaluated],
) -> Result<CommandSpec, String> {
    let word = |at: usize| args.get(at).map(Evaluated::as_text).unwrap_or_default();
    let s = world.state();
    let region_of = |of: Holder| -> u32 {
        match of {
            Holder::Region(at) => at,
            Holder::Entity(who) => match s.entities[who as usize].place {
                Place::In(at) | Place::Gone(at) => at,
                Place::Road(id) => s
                    .events
                    .trip(id)
                    .map_or(s.entities[who as usize].home, |(_, trip)| trip.to),
            },
        }
    };
    let named = |of: Holder| -> String {
        match of {
            Holder::Region(_) => "here".to_string(),
            Holder::Entity(who) => s.entities[who as usize].id.to_string(),
        }
    };
    let region = |at: u32| s.tables.regions.get(at).to_string();
    let mut command = CommandSpec {
        from: "game".to_string(),
        ..Default::default()
    };
    match verb {
        "living_change" => {
            let of = holder(world, me, &word(1))?;
            let by = whole(&args[2])?;
            let (resource, to) = (word(0), named(of));
            command.region = region(region_of(of));
            command.steps = vec![if by >= 0 {
                StepSpec::Make {
                    resource,
                    amount: by.to_string(),
                    to,
                }
            } else {
                StepSpec::Use {
                    resource,
                    amount: (-by).to_string(),
                    from: to,
                    up_to: false,
                }
            }];
        }
        "living_move" => {
            let (from, to) = (holder(world, me, &word(2))?, holder(world, me, &word(3))?);
            if let (Holder::Region(a), Holder::Region(b)) = (from, to)
                && a != b
            {
                return Err(
                    "Goods don't jump between regions: use send, which takes a route".to_string(),
                );
            }
            command.region = region(match (from, to) {
                (Holder::Region(at), _) | (_, Holder::Region(at)) => at,
                _ => region_of(from),
            });
            command.steps = vec![StepSpec::Move {
                resource: word(1),
                amount: whole(&args[0])?.to_string(),
                from: named(from),
                to: named(to),
                up_to: false,
            }];
        }
        "living_send" => {
            command.region = word(2);
            command.steps = vec![StepSpec::Send {
                resource: word(1),
                amount: whole(&args[0])?.to_string(),
                to: word(3),
                with: match word(4).trim() {
                    "" | "nobody" => String::new(),
                    "me" | "myself" => "them".to_string(),
                    with => with.to_string(),
                },
                up_to: false,
            }];
        }
        "living_travel" => {
            let who = somebody(world, me, &word(0))?;
            command.region = region(region_of(Holder::Entity(who)));
            command.who = s.entities[who as usize].id.to_string();
            command.steps = vec![StepSpec::Travel {
                who: "them".to_string(),
                to: word(1),
            }];
        }
        "living_hold" | "living_release" => {
            let who = somebody(world, me, &word(0))?;
            command.region = region(region_of(Holder::Entity(who)));
            command.who = s.entities[who as usize].id.to_string();
            let who = "them".to_string();
            command.steps = vec![if verb == "living_hold" {
                StepSpec::Hold {
                    who,
                    ticks: whole(&args[1])?.max(0).to_string(),
                }
            } else {
                StepSpec::Release { who }
            }];
        }
        "living_set" => {
            let of = holder(world, me, &word(1))?;
            command.region = region(region_of(of));
            command.steps = vec![StepSpec::Set {
                field: word(0),
                of: named(of),
                value: match &args[2] {
                    Evaluated::Number(_) => whole(&args[2])?.to_string(),
                    Evaluated::Bool(on) => i64::from(*on).to_string(),
                    words => format!("\"{}\"", words.as_text().replace('"', "'")),
                },
            }];
        }
        "living_signal" => {
            command.region = word(1);
            command.steps = vec![StepSpec::Signal {
                signal: word(0),
                after: whole(&args[3])?.max(0).to_string(),
                to: String::new(),
                about: match word(2).trim() {
                    "" | "nobody" => String::new(),
                    who => s.entities[somebody(world, me, who)? as usize]
                        .id
                        .to_string(),
                },
                amount: "0".to_string(),
            }];
        }
        "living_cancel" => {
            command.region = word(1);
            command.steps = vec![StepSpec::Cancel {
                signal: word(0),
                to: String::new(),
                about: String::new(),
            }];
        }
        "living_route" => {
            let route = Id::parse(&word(1))?;
            let at =
                s.tables.routes.find(&route).ok_or_else(|| {
                    format!("There's no route called \"{route}\": check the name")
                })?;
            command.region = region(s.routes[at as usize].from);
            command.steps = vec![StepSpec::Route {
                route: route.to_string(),
                open: word(0) == "open",
            }];
        }
        "living_retire" => {
            let who = somebody(world, me, &word(0))?;
            command.region = region(region_of(Holder::Entity(who)));
            command.who = s.entities[who as usize].id.to_string();
            command.steps = vec![StepSpec::Retire {
                who: "them".to_string(),
                why: word(1),
            }];
        }
        "living_hurt" => {
            // A part of a body on screen is that part and no other, also
            // when it falls off in the same moment.
            let (actor, part) = (word(0), word(1));
            let hit = standing(actor.trim());
            let who = match &hit {
                Some(hit) => s.entity(&hit.who).ok_or("It isn't there any more")?,
                None => somebody(world, me, &actor)?,
            };
            command.region = region(region_of(Holder::Entity(who)));
            command.who = s.entities[who as usize].id.to_string();
            let named = part.trim();
            let part = match hit.and_then(|h| h.part) {
                Some(hit) if named.is_empty() || named.eq_ignore_ascii_case("any") => hit,
                _ if named.eq_ignore_ascii_case("any") => String::new(),
                _ => part,
            };
            command.steps = vec![StepSpec::Hurt {
                who: "them".to_string(),
                part,
                amount: whole(&args[2])?.max(0).to_string(),
                why: String::new(),
            }];
            // Whoever does the hurting may stand in for somebody else.
            return Ok(command);
        }
        "living_ask" => {
            let steps = word(0);
            command.steps = serde_json::from_str(steps.trim())
                .or_else(|_| serde_json::from_str(&format!("[{steps}]")))
                .map_err(|e| {
                    format!(
                        "These steps can't be read ({e}): write them as JSON, like {{\"do\": \"make\", \"resource\": \"grain\", \"amount\": \"5\"}}"
                    )
                })?;
            command.region = word(1);
            command.once = word(2);
            if let Some(standing) = standing(me) {
                command.who = standing.who.to_string();
            }
        }
        _ => return Err(format!("\"{verb}\" asks the living world for nothing")),
    }
    // Asked by somebody's stand-in: it only counts while they are still
    // the one it was made for.
    if let Some(standing) = standing(me)
        && (command.who.is_empty() || Id::parse(&command.who).as_ref() == Ok(&standing.who))
    {
        command.who = standing.who.to_string();
        command.seen_owner = Some(standing.owner);
    }
    Ok(command)
}

/// What to tell the one who asked. Empty is yes.
pub fn said(answer: &Answer) -> String {
    match answer {
        Answer::Did(receipt) | Answer::Again(receipt) => match &receipt.outcome {
            Outcome::Done { .. } => String::new(),
            Outcome::Refused { why, .. } => why.clone(),
            Outcome::Waiting => "waiting".to_string(),
        },
        Answer::Reused => "This number was used for something else: count on".to_string(),
        Answer::Expired => "This was asked too long ago to tell if it happened".to_string(),
        Answer::Invalid(why) => why.clone(),
    }
}
