//! A scene's space, ship, places and what goes on at them, read from the
//! components on its actors and checked before anything runs.

use super::course::{Course, Way, free_period};
use super::process::{Kind, MOST_STAGES, Process, Stage};
use super::river::Space;
use super::vector::{V3, v3};
use crate::model::{Problem, Record, linear, slot_is_plain};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use sha2::{Digest, Sha256};

pub const MOST_PLACES: usize = 8;
pub const MOST_SIGHTS: usize = 24;
pub const MOST_PROCESSES: usize = 16;

/// Who a clock, a signal or a look belongs to: 0 is the ship, then places.
pub type Who = usize;
pub const SHIP: Who = 0;

#[derive(Debug, Clone, PartialEq)]
pub struct Setup {
    pub space: Space,
    /// Where a flat space's round trips turn, and its edge is measured from.
    pub middle: V3,
    /// As far from the middle as the record goes.
    pub edge: f64,
    /// Seconds of the ship's clock for each second of the game.
    pub pace: f64,
    /// How near and how slow is being there.
    pub reach: f64,
    pub slow: f64,
    /// Seconds of a falling body's track that are kept.
    pub keeps: f64,
    pub autosave: bool,
    pub slot: String,
    pub look: Look,
    pub ship: Option<Ship>,
    pub places: Vec<Place>,
    pub sights: Vec<Sight>,
    pub processes: Vec<Process>,
    /// Tells a save of this setup from one of another.
    pub digest: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Look {
    pub shown: bool,
    /// Rows of the picture.
    pub rows: u32,
    /// Nits a plain white surface gives.
    pub bright: f64,
    pub stars: f64,
    pub grid: bool,
    /// Whether quicker light keeps its color but not its extra brightness.
    pub even: bool,
    pub seed: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Ship {
    pub actor: String,
    pub name: String,
    pub at: V3,
    pub going: V3,
    /// The most its engine gives, as its crew feels it.
    pub thrust: f64,
    pub yaw: f64,
    pub pitch: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Moves {
    Set(Course),
    /// Let go at the start, with this velocity past someone holding still.
    Falls(V3),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    pub actor: String,
    pub name: String,
    pub at: V3,
    pub moves: Moves,
    /// Seconds of `T` before the start that anyone knows it was there for.
    pub known: f64,
    /// Seconds of its own clock between pulses, 0 for none.
    pub pulse: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    Ball,
    Box,
    Ring,
}

/// Something at a place that is drawn from afar, as it was when its light
/// left.
#[derive(Debug, Clone, PartialEq)]
pub struct Sight {
    pub actor: String,
    pub name: String,
    pub on: usize,
    pub offset: V3,
    pub shape: Shape,
    pub size: V3,
    /// Which way a ring faces: 0 to 2 for x to z.
    pub axis: usize,
    pub color: [f32; 3],
    pub glow: f64,
    pub stripes: bool,
    /// Lit for `lit` of every `blink` seconds of its clock.
    pub blink: f64,
    pub lit: f64,
    pub follows: Option<usize>,
    pub grows: bool,
    pub colors: Vec<[f32; 3]>,
    /// Where it is at each stage, from its own place.
    pub spots: Vec<V3>,
    /// Whether the actor shows and hides with the ship's coming and going.
    pub swaps: bool,
}

fn zero() -> V3 {
    V3::ZERO
}

macro_rules! part {
    ($name:ident { $($field:ident : $ty:ty = $default:expr),* $(,)? }) => {
        #[derive(Debug, Clone, Deserialize)]
        #[serde(default, deny_unknown_fields)]
        struct $name { $($field: $ty),* }
        impl Default for $name {
            fn default() -> Self { $name { $($field: $default),* } }
        }
    };
}

part!(SpacePart {
    signal_speed: f64 = 25.0,
    model: String = "hole".into(),
    hole_size: f64 = 12.0,
    edge: f64 = 2000.0,
    pace: f64 = 1.0,
    reach: f64 = 14.0,
    slow: f64 = 0.08,
    keeps: f64 = 120.0,
    shown: bool = true,
    rows: f64 = 360.0,
    bright: f64 = 4000.0,
    stars: f64 = 1.0,
    grid: bool = false,
    even: bool = true,
    seed: f64 = 1.0,
    save: String = "off".into(),
    slot: String = "voyage".into(),
});

part!(ShipPart {
    name: String = "Ship".into(),
    thrust: f64 = 60.0,
    going_x: f64 = 0.0,
    going_y: f64 = 0.0,
    going_z: f64 = 0.0,
    yaw: f64 = 0.0,
    pitch: f64 = 0.0,
});

part!(PlacePart {
    name: String = "Station".into(),
    moves: String = "stays".into(),
    round: f64 = 0.0,
    axle: String = "y".into(),
    falls_x: f64 = 0.0,
    falls_y: f64 = 0.0,
    falls_z: f64 = 0.0,
    known: f64 = 60.0,
    pulse: f64 = 0.0,
});

part!(SightPart {
    on: Option<String> = None,
    shape: String = "ball".into(),
    wide: f64 = 2.0,
    high: f64 = 2.0,
    deep: f64 = 2.0,
    axis: String = "y".into(),
    color: String = "#D8DEE9".into(),
    glow: f64 = 1.0,
    stripes: bool = false,
    blink: f64 = 0.0,
    lit: f64 = 0.3,
    follows: Option<String> = None,
    grows: bool = false,
    colors: Vec<String> = vec![],
    spots: Vec<SpotPart> = vec![],
    swaps: bool = true,
});

part!(SpotPart {
    x: f64 = 0.0,
    y: f64 = 0.0,
    z: f64 = 0.0,
});

part!(ProcessPart {
    name: String = "Garden".into(),
    on: Option<String> = None,
    kind: String = "grows".into(),
    stages: Vec<StagePart> = vec![],
    seconds: f64 = 60.0,
    most: f64 = 10.0,
});

part!(StagePart {
    name: String = "stage".into(),
    seconds: f64 = 20.0,
});

#[derive(Default)]
struct Reader {
    problems: Vec<Problem>,
}

impl Reader {
    fn say(&mut self, actor: &str, text: String) {
        self.problems.push(Problem {
            actor: Some(actor.to_string()),
            text,
        });
    }

    fn part<T: DeserializeOwned + Default>(&mut self, record: &Record, what: &str) -> T {
        serde_json::from_value(record.payload.clone()).unwrap_or_else(|err| {
            self.say(&record.actor, format!("{what} can't be read: {err}"));
            T::default()
        })
    }

    fn number(
        &mut self,
        actor: &str,
        what: &str,
        value: f64,
        range: std::ops::RangeInclusive<f64>,
    ) -> f64 {
        if value.is_finite() && range.contains(&value) {
            return value;
        }
        let (low, high) = (*range.start(), *range.end());
        self.say(
            actor,
            format!("{what} can't be {value}: use {low} to {high}"),
        );
        low
    }

    /// Two movers would fight over the actor, and gravity would count twice.
    fn is_free(&mut self, record: &Record, name: &str) {
        let what = match record.moved_by.as_deref() {
            None => return,
            Some("physics") => "physics moves it too: take its body off or make it kinematic",
            Some("character") => "it walks as a character too: take its controller and motor off",
            Some(_) => "it hangs off another actor: take it off that",
        };
        self.say(&record.actor, format!("{name} can't fly here, {what}"));
    }

    fn name(&mut self, actor: &str, what: &str, name: &str, taken: &[&str]) -> String {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 40 {
            self.say(actor, format!("{what} needs a name of 1 to 40 letters"));
        } else if taken.iter().any(|t| t.eq_ignore_ascii_case(name)) {
            self.say(
                actor,
                format!("There are two called {name:?}: give one another name"),
            );
        }
        name.to_string()
    }

    fn pick<T: Copy>(&mut self, actor: &str, what: &str, given: &str, from: &[(&str, T)]) -> T {
        if let Some((_, found)) = from.iter().find(|(name, _)| *name == given) {
            return *found;
        }
        let names: Vec<&str> = from.iter().map(|(name, _)| *name).collect();
        self.say(
            actor,
            format!("{what} can't be {given:?}: use {}", names.join(", ")),
        );
        from[0].1
    }

    fn color(&mut self, actor: &str, who: &str, text: &str) -> [f32; 3] {
        linear(text).unwrap_or_else(|| {
            self.say(
                actor,
                format!("{who}'s color {text:?} isn't one: pick it again, such as #F2B84B"),
            );
            [1.0; 3]
        })
    }
}

const AXES: [(&str, usize); 3] = [("x", 0), ("y", 1), ("z", 2)];

/// Reads a scene's records. `None` where no actor has a space on it, and a
/// scene like that is left alone.
pub fn read(records: &Value) -> Result<Option<Setup>, Vec<Problem>> {
    let records: Vec<Record> = match records {
        Value::Array(list) => list
            .iter()
            .filter_map(|r| serde_json::from_value(r.clone()).ok())
            .collect(),
        _ => vec![],
    };
    let of = |kind: &str| -> Vec<&Record> {
        let mut picked: Vec<&Record> = records
            .iter()
            .filter(|r| r.type_id.rsplit('/').next() == Some(kind))
            .collect();
        // The order actors stand in the scene file shouldn't matter.
        picked.sort_by(|a, b| a.actor.cmp(&b.actor));
        picked
    };
    let spaces = of("space");
    let (ships, place_records) = (of("ship"), of("place"));
    let (sight_records, process_records) = (of("sight"), of("process"));
    let mut reader = Reader::default();
    let Some(host) = spaces.first() else {
        let stray = (ships.iter().chain(&place_records))
            .chain(&sight_records)
            .chain(&process_records)
            .next();
        if let Some(stray) = stray {
            reader.say(
                &stray.actor,
                "This needs a Space with signals: add that to one actor".into(),
            );
            return Err(reader.problems);
        }
        return Ok(None);
    };
    for extra in &spaces[1..] {
        reader.say(
            &extra.actor,
            "There are two Spaces with signals: keep one".into(),
        );
    }
    for extra in ships.iter().skip(1) {
        reader.say(
            &extra.actor,
            "There are two flown ships: keep one, the game's time goes by its clock".into(),
        );
    }
    for (found, most, what) in [
        (place_records.len(), MOST_PLACES, "places with a clock"),
        (sight_records.len(), MOST_SIGHTS, "sights"),
        (process_records.len(), MOST_PROCESSES, "local processes"),
    ] {
        if found > most {
            reader.say(
                &host.actor,
                format!("There are {found} {what}: use {most} at most"),
            );
        }
    }

    let who = host.actor.as_str();
    let part: SpacePart = reader.part(host, "The space");
    let c = reader.number(who, "The signal speed", part.signal_speed, 0.1..=100_000.0);
    let hole = reader.pick(
        who,
        "The model",
        &part.model,
        &[("hole", true), ("flat", false)],
    );
    let middle = spot(host);
    let space = if hole {
        let size = reader.number(who, "The hole's size", part.hole_size, 0.1..=10_000.0);
        Space::with_hole(c, middle, size)
    } else {
        Space::flat(c)
    };
    let least = space.hole.map_or(1.0, |h| h.size * 4.0);
    let edge = reader.number(who, "The edge", part.edge, least..=100_000.0);
    let look = Look {
        shown: part.shown,
        rows: reader.number(who, "The picture's rows", part.rows, 36.0..=1440.0) as u32,
        bright: reader.number(who, "The brightness", part.bright, 0.0..=1e6),
        stars: reader.number(who, "The stars", part.stars, 0.0..=10.0),
        grid: part.grid,
        even: part.even,
        seed: reader.number(who, "The sky's number", part.seed, 0.0..=9999.0) as u32,
    };
    let autosave = reader.pick(who, "Saving", &part.save, &[("off", false), ("auto", true)]);
    if !slot_is_plain(&part.slot) {
        reader.say(
            who,
            format!(
                "Save slot {:?} won't do: use 1 to 40 letters, numbers, dashes or underscores",
                part.slot
            ),
        );
    }
    let mut setup = Setup {
        space,
        middle,
        edge,
        pace: reader.number(who, "The pace", part.pace, 0.01..=100.0),
        reach: reader.number(who, "The reach", part.reach, 0.01..=1000.0),
        slow: reader.number(who, "The docking speed", part.slow, 0.001..=0.9),
        keeps: reader.number(who, "What the record keeps", part.keeps, 1.0..=3600.0),
        autosave,
        slot: part.slot.clone(),
        look,
        ship: None,
        places: vec![],
        sights: vec![],
        processes: vec![],
        digest: String::new(),
    };
    if let Some(record) = ships.first() {
        read_ship(&mut setup, record, &mut reader);
    }
    for record in place_records.iter().take(MOST_PLACES) {
        read_place(&mut setup, record, &mut reader);
    }
    for record in process_records.iter().take(MOST_PROCESSES) {
        read_process(&mut setup, record, &mut reader);
    }
    for record in sight_records.iter().take(MOST_SIGHTS) {
        read_sight(&mut setup, record, &mut reader);
    }
    if setup.ship.is_none() && setup.places.is_empty() {
        reader.say(
            who,
            "Nothing here has a clock: add a Flown ship or a Place with a clock".into(),
        );
    }
    if !reader.problems.is_empty() {
        return Err(reader.problems);
    }
    // Looks may change without spoiling a save.
    let rules = Setup {
        look: Look {
            shown: true,
            rows: 0,
            bright: 0.0,
            stars: 0.0,
            grid: false,
            even: false,
            seed: 0,
        },
        sights: vec![],
        autosave: false,
        slot: String::new(),
        ..setup.clone()
    };
    let digest = Sha256::digest(format!("{rules:?}").as_bytes());
    setup.digest = digest[..8].iter().map(|b| format!("{b:02x}")).collect();
    Ok(Some(setup))
}

fn spot(record: &Record) -> V3 {
    record.position.map_or_else(zero, |p| V3(p.map(f64::from)))
}

/// A velocity past someone who holds still there, as one on the map.
fn launched(space: &Space, at: V3, going: V3) -> Option<V3> {
    let share = going.length() / space.c;
    let r = space.radius(at);
    if share >= 0.999 || space.hole.is_some_and(|h| r <= h.size * 1.0001) {
        return None;
    }
    // The still one's momentum, boosted: their axes are the river's, turned
    // by nothing, as the boost between them is straight in or out.
    let still = space.momentum(at, V3::ZERO)?;
    let stretch = 1.0 / (1.0 - share * share).sqrt();
    let own = going * stretch;
    let lift = space.stretch(still);
    let along = still.dot(own) / (space.c * space.c);
    Some(own + still * (stretch + along / (lift + 1.0)))
}

fn read_ship(setup: &mut Setup, record: &Record, reader: &mut Reader) {
    let who = record.actor.as_str();
    let part: ShipPart = reader.part(record, "The ship");
    let name = reader.name(who, "The ship", &part.name, &[]);
    reader.is_free(record, &name);
    let (at, going) = (spot(record), v3(part.going_x, part.going_y, part.going_z));
    if inside(setup, at) {
        reader.say(
            who,
            format!("{name} starts inside the hole: move it farther out"),
        );
    } else if launched(&setup.space, at, going).is_none() {
        reader.say(
            who,
            format!("{name} starts as fast as a signal: slow it down"),
        );
    }
    let thrust = reader.number(who, "The ship's thrust", part.thrust, 0.0..=1e6);
    setup.ship = Some(Ship {
        actor: record.actor.clone(),
        name,
        at,
        going,
        thrust,
        yaw: reader.number(who, "The ship's yaw", part.yaw, -360.0..=360.0),
        pitch: reader.number(who, "The ship's pitch", part.pitch, -90.0..=90.0),
    });
}

fn inside(setup: &Setup, at: V3) -> bool {
    setup
        .space
        .hole
        .is_some_and(|h| (at - h.at).length() <= h.size * 1.0001)
}

fn read_place(setup: &mut Setup, record: &Record, reader: &mut Reader) {
    let who = record.actor.as_str();
    let part: PlacePart = reader.part(record, "The place");
    let taken: Vec<&str> = setup.names().collect();
    let name = reader.name(who, "The place", &part.name, &taken);
    let at = spot(record);
    let (space, middle) = (setup.space, setup.middle);
    let moves = match part.moves.as_str() {
        "falls" => {
            let going = v3(part.falls_x, part.falls_y, part.falls_z);
            if inside(setup, at) || launched(&space, at, going).is_none() {
                reader.say(
                    who,
                    format!("{name} can't fall from there: start it outside the hole and slower than a signal"),
                );
            }
            Moves::Falls(going)
        }
        given => {
            let round = reader.pick(
                who,
                &format!("How {name} moves"),
                given,
                &[("stays", false), ("circles", true), ("falls", false)],
            );
            let way = if round {
                circle(setup, &part, at, who, &name, reader)
            } else {
                Way::Still
            };
            match Course::new(&space, at, way, 0.0) {
                Ok(course) => Moves::Set(course),
                Err(why) => {
                    reader.say(who, format!("{name} {why}"));
                    Moves::Falls(V3::ZERO)
                }
            }
        }
    };
    if (at - middle).length() > setup.edge {
        reader.say(
            who,
            format!("{name} is past the edge: move it in, or move the edge out"),
        );
    }
    if !matches!(moves, Moves::Set(c) if c.way == Way::Still) {
        reader.is_free(record, &name);
    }
    setup.places.push(Place {
        actor: record.actor.clone(),
        name,
        at,
        moves,
        known: reader.number(who, "How long it was there", part.known, 0.0..=100_000.0),
        pulse: reader.number(who, "The pulse", part.pulse, 0.0..=3600.0),
    });
}

fn circle(
    setup: &Setup,
    part: &PlacePart,
    at: V3,
    who: &str,
    name: &str,
    reader: &mut Reader,
) -> Way {
    let (space, middle) = (&setup.space, setup.middle);
    let out = at - middle;
    let axis = reader.pick(who, "The axle", &part.axle, &AXES);
    let mut axle = V3::ZERO;
    axle.0[axis] = 1.0;
    // Square to the way out, so it goes round in a circle and not a cone.
    let Some(up) = out.unit() else {
        reader.say(
            who,
            format!("{name} is in the middle of its circle: move it out"),
        );
        return Way::Still;
    };
    let axle = (axle - up * axle.dot(up))
        .unit()
        .unwrap_or_else(|| up.square());
    let free = free_period(space, out.length());
    let period = match (part.round, free) {
        (0.0, Some(free)) => free,
        (0.0, None) => {
            reader.say(
                who,
                format!(
                    "{name} has nothing to circle freely in flat space: say how long a round takes"
                ),
            );
            1.0
        }
        (given, _) => given,
    };
    Way::Round {
        middle,
        axle,
        period,
    }
}

fn read_process(setup: &mut Setup, record: &Record, reader: &mut Reader) {
    let who = record.actor.as_str();
    let part: ProcessPart = reader.part(record, "The local process");
    let taken: Vec<String> = setup.processes.iter().map(|p| p.name.clone()).collect();
    let taken: Vec<&str> = taken.iter().map(String::as_str).collect();
    let name = reader.name(who, "The local process", &part.name, &taken);
    let on = setup.whose(part.on.as_deref(), who);
    if on.is_none() {
        reader.say(
            who,
            format!("{name} goes by nobody's clock: pick a place or the ship for it"),
        );
    }
    let kind = reader.pick(
        who,
        &format!("What {name} does"),
        &part.kind,
        &[
            ("grows", Kind::Grows),
            ("repeats", Kind::Repeats),
            ("drains", Kind::Drains),
            ("makes", Kind::Makes),
        ],
    );
    let staged = matches!(kind, Kind::Grows | Kind::Repeats);
    let least = if kind == Kind::Grows { 2 } else { 1 };
    if staged && !(least..=MOST_STAGES).contains(&part.stages.len()) {
        reader.say(who, format!("{name} needs {least} to {MOST_STAGES} stages"));
    }
    let last = part.stages.len().saturating_sub(1);
    let stages = part.stages.iter().enumerate().map(|(i, s)| Stage {
        name: s.name.trim().to_string(),
        seconds: if kind == Kind::Grows && i == last {
            0.0
        } else {
            reader.number(
                who,
                &format!("{name}'s stage {}", i + 1),
                s.seconds,
                0.1..=1e6,
            )
        },
    });
    let stages: Vec<Stage> = stages.collect();
    setup.processes.push(Process {
        actor: record.actor.clone(),
        on: on.unwrap_or(SHIP),
        kind,
        stages: if staged { stages } else { vec![] },
        seconds: reader.number(who, &format!("{name}'s seconds"), part.seconds, 0.1..=1e6),
        most: reader.number(who, &format!("The most {name} holds"), part.most, 1.0..=1e6),
        name,
    });
}

fn read_sight(setup: &mut Setup, record: &Record, reader: &mut Reader) {
    let who = record.actor.as_str();
    let part: SightPart = reader.part(record, "The sight");
    let Some(on) = setup
        .whose(part.on.as_deref(), who)
        .and_then(|w| w.checked_sub(1))
    else {
        reader.say(
            who,
            "This sight is at no place: pick the Place with a clock it belongs to".into(),
        );
        return;
    };
    let follows = part.follows.as_deref().filter(|f| !f.is_empty());
    let follows = follows.and_then(|actor| {
        let found = setup.processes.iter().position(|p| p.actor == actor);
        match found {
            Some(at) if setup.processes[at].on == on + 1 => Some(at),
            _ => {
                reader.say(
                    who,
                    "This sight follows something that isn't a local process at its place".into(),
                );
                None
            }
        }
    });
    if part.colors.len() > MOST_STAGES || part.spots.len() > MOST_STAGES {
        reader.say(
            who,
            format!("This sight has too many colors or spots: {MOST_STAGES} at most"),
        );
    }
    if follows.is_none() && (part.grows || !part.colors.is_empty() || !part.spots.is_empty()) {
        reader.say(
            who,
            "This sight changes with nothing: pick the local process it follows".into(),
        );
    }
    let size = v3(
        reader.number(who, "The sight's width", part.wide, 0.01..=10_000.0),
        reader.number(who, "The sight's height", part.high, 0.01..=10_000.0),
        reader.number(who, "The sight's depth", part.deep, 0.01..=10_000.0),
    );
    let place = &setup.places[on];
    let rides =
        !matches!(place.moves, Moves::Set(c) if c.way == Way::Still) && place.actor != record.actor;
    // Hung off its own place it only goes where that does.
    if (rides || !part.spots.is_empty()) && record.moved_by.as_deref() != Some("parent") {
        reader.is_free(record, "This sight");
    }
    setup.sights.push(Sight {
        actor: record.actor.clone(),
        name: record.actor.clone(),
        on,
        offset: spot(record) - setup.places[on].at,
        shape: reader.pick(
            who,
            "The sight's shape",
            &part.shape,
            &[
                ("ball", Shape::Ball),
                ("box", Shape::Box),
                ("ring", Shape::Ring),
            ],
        ),
        size,
        axis: reader.pick(who, "The way it faces", &part.axis, &AXES),
        color: reader.color(who, "This sight", &part.color),
        glow: reader.number(who, "The glow", part.glow, 0.0..=1000.0),
        stripes: part.stripes,
        blink: reader.number(who, "The blink", part.blink, 0.0..=3600.0),
        lit: reader.number(who, "The lit share", part.lit, 0.0..=1.0),
        follows,
        grows: part.grows,
        colors: (part.colors.iter().take(MOST_STAGES))
            .map(|c| reader.color(who, "This sight", c))
            .collect(),
        spots: (part.spots.iter().take(MOST_STAGES))
            .map(|s| v3(s.x, s.y, s.z))
            .collect(),
        swaps: part.swaps,
    });
}

impl Setup {
    /// The ship's name, then the places'.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        let ship = self.ship.iter().map(|s| s.name.as_str());
        ship.chain(self.places.iter().map(|p| p.name.as_str()))
    }

    /// Whom an actor picked in a field stands for. Empty is the actor the
    /// field is on.
    fn whose(&self, picked: Option<&str>, own: &str) -> Option<Who> {
        let actor = picked.filter(|p| !p.is_empty()).unwrap_or(own);
        if self.ship.as_ref().is_some_and(|s| s.actor == actor) {
            return Some(SHIP);
        }
        let place = self.places.iter().position(|p| p.actor == actor)?;
        Some(place + 1)
    }

    /// A name from a block. Empty or "ship" is the ship.
    pub fn named(&self, name: &str) -> Option<Who> {
        let name = name.trim();
        if let Some(ship) = &self.ship
            && (name.is_empty()
                || name.eq_ignore_ascii_case("ship")
                || name.eq_ignore_ascii_case(&ship.name))
        {
            return Some(SHIP);
        }
        let found = self
            .places
            .iter()
            .position(|p| p.name.eq_ignore_ascii_case(name) || p.actor == name)?;
        Some(found + 1)
    }

    pub fn who(&self, who: Who) -> &str {
        match who {
            SHIP => self.ship.as_ref().map_or("The ship", |s| &s.name),
            place => &self.places[place - 1].name,
        }
    }

    pub fn process_named(&self, name: &str) -> Option<usize> {
        let name = name.trim();
        self.processes
            .iter()
            .position(|p| p.name.eq_ignore_ascii_case(name) || p.actor == name)
    }

    /// The momentum of something let go at `at` with `going` past someone
    /// holding still there.
    pub fn launch(&self, at: V3, going: V3) -> V3 {
        launched(&self.space, at, going).unwrap_or(V3::ZERO)
    }
}
