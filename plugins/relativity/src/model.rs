//! An exhibit as its creator set it, checked and made exact.
//!
//! Everything an exhibit will do follows from this, so a run is the model and
//! how far it has got. Nothing here changes once a run starts.

use crate::exact::{Ratio, TooFine};
use crate::path::{BadPath, Event, Path, together};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub const MAX_LAMPS: usize = 8;
pub const MAX_FLASHES: usize = 8;
pub const MAX_OBSERVERS: usize = 6;
pub const MAX_LEGS: usize = 8;
pub const MAX_QUESTIONS: usize = 8;
pub const MAX_BEATS: f64 = 200.0;
/// Furthest anything may be from the exhibit, in tiles.
pub const MAX_TILES: f64 = 500.0;

/// What is wrong with a setup, and where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub actor: Option<String>,
    pub text: String,
}

/// The shape that tells a lamp apart without its color.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Glyph {
    Circle,
    Square,
    Triangle,
    Diamond,
    Bar,
    Cross,
}

impl Glyph {
    fn named(name: &str) -> Option<Glyph> {
        Some(match name {
            "circle" => Glyph::Circle,
            "square" => Glyph::Square,
            "triangle" => Glyph::Triangle,
            "diamond" => Glyph::Diamond,
            "bar" => Glyph::Bar,
            "cross" => Glyph::Cross,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Lamp {
    pub actor: String,
    pub name: String,
    pub color: [f32; 3],
    pub glyph: Glyph,
    /// Where it stands along the rail, in light beats from the exhibit.
    pub x: Ratio,
    /// Every flash reaches everyone before the exhibit ends, so none leaves
    /// after this. Players may count on that.
    pub latest: Ratio,
    pub flashes: Vec<Ratio>,
    pub glow: Ratio,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Observer {
    pub actor: String,
    pub name: String,
    pub color: [f32; 3],
    pub path: Path,
    /// The first beat its record covers.
    pub log_from: Ratio,
    /// How many beats back the record goes, or all of it.
    pub log_keeps: Option<Ratio>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ask {
    SentFirst,
    ArrivedFirst,
    ClockAhead,
}

/// Whose "at the same time" an order goes by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chart {
    /// The observer and its leg, or the hall when there is none.
    pub of: Option<(usize, usize)>,
    /// How fast the chart moves through the hall, in signal speeds.
    pub speed: Ratio,
}

impl Chart {
    pub const HALL: Chart = Chart {
        of: None,
        speed: Ratio::ZERO,
    };

    /// Sorts events the way this chart dates them. It is the date with a
    /// positive factor left out, so it stays a whole fraction.
    pub fn key(&self, event: Event) -> Result<Ratio, TooFine> {
        event.t.minus(self.speed.times(event.x)?)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Question {
    pub actor: String,
    pub title: String,
    pub ask: Ask,
    /// Who has to answer, from what reached them.
    pub at: usize,
    pub chart: Chart,
    /// The signals it is about.
    pub about: Vec<usize>,
    /// The clock to compare with.
    pub other: Option<usize>,
}

/// One flash, and when it gets to everyone.
#[derive(Debug, Clone, PartialEq)]
pub struct Signal {
    pub lamp: usize,
    /// Which of the lamp's flashes, from 0.
    pub number: usize,
    pub sent: Event,
    pub arrives: Vec<Event>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum What {
    Sent { signal: usize },
    Arrived { signal: usize, observer: usize },
    Met { a: usize, b: usize },
}

/// Something that will happen. The order of the list is the order they are
/// taken in, which settles nothing about which of two at one beat came first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Planned {
    pub at: Event,
    pub what: What,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trails {
    Always,
    AfterAnswer,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Model {
    pub actor: String,
    /// Where the exhibit stands in the scene.
    pub origin: [f32; 3],
    /// Light beats to metres.
    pub metres: f32,
    /// Light beats to tiles: the signal speed.
    pub speed: Ratio,
    pub length: Ratio,
    /// Beats a second, in hundredths.
    pub pace: u32,
    pub autoplay: bool,
    pub stop_on_arrival: bool,
    /// How deep a beat is on the floor, in metres.
    pub depth: f32,
    pub trails: Trails,
    pub start_view: usize,
    /// Whether it saves by itself, and under what name.
    pub autosave: bool,
    pub slot: String,
    /// Which setup of the flashes this is: 0 as placed, or a made one.
    pub variant: u32,
    pub lamps: Vec<Lamp>,
    pub observers: Vec<Observer>,
    pub questions: Vec<Question>,
    pub signals: Vec<Signal>,
    pub planned: Vec<Planned>,
    pub digest: String,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct Record {
    #[serde(default)]
    pub(crate) actor: String,
    pub(crate) type_id: String,
    #[serde(default)]
    pub(crate) payload: Value,
    #[serde(default)]
    pub(crate) position: Option<[f32; 3]>,
    /// What else moves the actor: physics, a character or a parent.
    #[serde(default)]
    pub(crate) moved_by: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct ExhibitPart {
    signal_speed: f64,
    tile: f64,
    length: f64,
    pace: f64,
    autoplay: bool,
    stop_on_arrival: bool,
    beat_depth: f64,
    trails: String,
    start_view: Value,
    variant: u32,
    save: String,
    slot: String,
}

impl Default for ExhibitPart {
    fn default() -> Self {
        ExhibitPart {
            signal_speed: 1.0,
            tile: 1.0,
            length: 20.0,
            pace: 1.0,
            autoplay: false,
            stop_on_arrival: false,
            beat_depth: 0.5,
            trails: "always".into(),
            start_view: Value::Null,
            variant: 0,
            save: "off".into(),
            slot: "observatory".into(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct LampPart {
    name: String,
    color: String,
    glyph: String,
    flash: f64,
    more: Vec<f64>,
    glow: f64,
}

impl Default for LampPart {
    fn default() -> Self {
        LampPart {
            name: String::new(),
            color: "#F2B84B".into(),
            glyph: "circle".into(),
            flash: 0.0,
            more: vec![],
            glow: 1.0,
        }
    }
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct LegPart {
    beats: f64,
    tiles: f64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct ObserverPart {
    name: String,
    color: String,
    leaves: f64,
    legs: Vec<LegPart>,
    log_from: f64,
    log_keeps: f64,
}

impl Default for ObserverPart {
    fn default() -> Self {
        ObserverPart {
            name: String::new(),
            color: "#8FD3FF".into(),
            leaves: 0.0,
            legs: vec![],
            log_from: 0.0,
            log_keeps: 0.0,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct QuestionPart {
    title: String,
    ask: String,
    at: Value,
    chart: Value,
    leg: u32,
    about: Vec<String>,
    flash: u32,
    other: Value,
}

impl Default for QuestionPart {
    fn default() -> Self {
        QuestionPart {
            title: String::new(),
            ask: "sent_first".into(),
            at: Value::Null,
            chart: Value::Null,
            leg: 1,
            about: vec![],
            flash: 1,
            other: Value::Null,
        }
    }
}

/// Gathers what is wrong, so a creator sees all of it at once.
#[derive(Default)]
struct Found(Vec<Problem>);

impl Found {
    fn say(&mut self, actor: &str, text: impl Into<String>) {
        self.0.push(Problem {
            actor: (!actor.is_empty()).then(|| actor.to_string()),
            text: text.into(),
        });
    }

    fn part<T: serde::de::DeserializeOwned + Default>(&mut self, what: &str, record: &Record) -> T {
        let payload = match &record.payload {
            Value::Null => json!({}),
            other => other.clone(),
        };
        serde_json::from_value(payload).unwrap_or_else(|err| {
            self.say(
                &record.actor,
                format!("{what}: {err}: type it again under Plugins, Project data"),
            );
            T::default()
        })
    }

    /// A typed number, in range and to the hundredth.
    fn number(
        &mut self,
        actor: &str,
        what: &str,
        value: f64,
        range: std::ops::RangeInclusive<f64>,
    ) -> Ratio {
        if value.is_finite()
            && range.contains(&value)
            && let Some(exact) = Ratio::typed(value, range.end().abs().max(range.start().abs()))
        {
            return exact;
        }
        self.say(
            actor,
            format!(
                "{what} is {value}: make it {} to {}",
                range.start(),
                range.end()
            ),
        );
        Ratio::ZERO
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

pub(crate) fn linear(text: &str) -> Option<[f32; 3]> {
    let hex = text.strip_prefix('#')?;
    if !matches!(hex.len(), 6 | 8) || !hex.is_ascii() {
        return None;
    }
    let mut rgb = [0.0; 3];
    for (i, out) in rgb.iter_mut().enumerate() {
        let byte = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
        let c = f32::from(byte) / 255.0;
        *out = if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        };
    }
    Some(rgb)
}

fn id_of(value: &Value) -> Option<&str> {
    value.as_str().filter(|id| !id.is_empty())
}

/// What the scene's records set up. `None` when there is no exhibit at all.
pub fn read(records: &Value) -> Result<Option<Model>, Vec<Problem>> {
    read_variant(records, None)
}

/// The same with the variant picked by the caller instead of the exhibit.
pub fn read_variant(records: &Value, variant: Option<u32>) -> Result<Option<Model>, Vec<Problem>> {
    let mut found = Found::default();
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
    let exhibits = of("exhibit");
    let (lamp_records, observer_records, question_records) =
        (of("lamp"), of("observer"), of("question"));
    let Some(exhibit) = exhibits.first() else {
        if let Some(stray) = lamp_records
            .iter()
            .chain(&observer_records)
            .chain(&question_records)
            .next()
        {
            found.say(
                &stray.actor,
                "There's no exhibit in this scene: add Relativity exhibit to an actor",
            );
            return Err(found.0);
        }
        return Ok(None);
    };
    for extra in &exhibits[1..] {
        found.say(
            &extra.actor,
            "This scene has two exhibits: keep one and remove this one",
        );
    }
    let part: ExhibitPart = found.part("Relativity exhibit", exhibit);
    let who = exhibit.actor.as_str();
    let speed = found.number(who, "Signal speed", part.signal_speed, 0.01..=100.0);
    let tile = found.number(who, "Tile size", part.tile, 0.05..=100.0);
    let length = found.number(who, "Length", part.length, 1.0..=MAX_BEATS);
    found.number(who, "Pace", part.pace, 0.1..=20.0);
    found.number(who, "Beat depth", part.beat_depth, 0.05..=10.0);
    let trails = match part.trails.as_str() {
        "always" => Trails::Always,
        "after_answer" => Trails::AfterAnswer,
        other => {
            found.say(
                who,
                format!("Trails is {other:?}: pick always or after_answer"),
            );
            Trails::Always
        }
    };
    if !slot_is_plain(&part.slot) {
        found.say(
            who,
            format!(
                "Save slot {:?} won't do: use 1 to 40 letters, numbers, dashes or underscores",
                part.slot
            ),
        );
    }
    let autosave = part.save == "auto";
    if !autosave && part.save != "off" {
        found.say(who, format!("Saving is {:?}: pick off or auto", part.save));
    }
    if speed.sign() <= 0 || tile.sign() <= 0 {
        return Err(found.0);
    }
    let origin = exhibit.position.unwrap_or([0.0; 3]);
    let place = |found: &mut Found, name: &str, record: &Record| -> Ratio {
        let at = record.position.unwrap_or(origin);
        let tiles = f64::from(at[0] - origin[0]) / tile.approx();
        let tiles = found.number(
            &record.actor,
            &format!("{name}'s distance from the exhibit, in tiles,"),
            tiles,
            -MAX_TILES..=MAX_TILES,
        );
        tiles.over(speed).unwrap_or(Ratio::ZERO)
    };

    let mut lamps = Vec::new();
    for record in &lamp_records {
        let part: LampPart = found.part("Signal lamp", record);
        let id = record.actor.as_str();
        named(&mut found, id, "lamp", &part.name);
        let mut flashes = vec![found.number(
            id,
            &format!("{}'s flash", part.name),
            part.flash,
            0.0..=length.approx(),
        )];
        for more in &part.more {
            flashes.push(found.number(
                id,
                &format!("{}'s flash", part.name),
                *more,
                0.0..=length.approx(),
            ));
        }
        if flashes.len() > MAX_FLASHES {
            found.say(
                id,
                format!(
                    "{} flashes {} times: {MAX_FLASHES} is the most",
                    part.name,
                    flashes.len()
                ),
            );
            flashes.truncate(MAX_FLASHES);
        }
        flashes.sort();
        if flashes.windows(2).any(|two| two[0] == two[1]) {
            found.say(
                id,
                format!(
                    "{} flashes twice on one beat: move one or remove it",
                    part.name
                ),
            );
        }
        let glyph = Glyph::named(&part.glyph).unwrap_or_else(|| {
            found.say(
                id,
                format!(
                    "{}'s shape {:?} isn't one: pick it again",
                    part.name, part.glyph
                ),
            );
            Glyph::Circle
        });
        lamps.push(Lamp {
            actor: record.actor.clone(),
            color: found.color(id, &part.name, &part.color),
            glyph,
            x: place(&mut found, &part.name, record),
            glow: found.number(id, &format!("{}'s glow", part.name), part.glow, 0.05..=50.0),
            flashes,
            latest: length,
            name: part.name,
        });
    }

    let mut observers: Vec<Observer> = Vec::new();
    for record in &observer_records {
        let part: ObserverPart = found.part("Observer", record);
        let id = record.actor.as_str();
        named(&mut found, id, "observer", &part.name);
        let name = part.name.clone();
        let x = place(&mut found, &name, record);
        let leaves = found.number(
            id,
            &format!("The beat {name} leaves"),
            part.leaves,
            0.0..=MAX_BEATS,
        );
        if part.legs.len() > MAX_LEGS {
            found.say(
                id,
                format!(
                    "{name} has {} legs: {MAX_LEGS} is the most",
                    part.legs.len()
                ),
            );
        }
        let mut legs = Vec::new();
        for (i, leg) in part.legs.iter().take(MAX_LEGS).enumerate() {
            let beats = found.number(
                id,
                &format!("{name}'s leg {}, in beats,", i + 1),
                leg.beats,
                0.0..=MAX_BEATS,
            );
            let tiles = found.number(
                id,
                &format!("{name}'s leg {}, in tiles,", i + 1),
                leg.tiles,
                -MAX_TILES..=MAX_TILES,
            );
            legs.push((beats, tiles.over(speed).unwrap_or(Ratio::ZERO)));
        }
        let path = if legs.is_empty() {
            Path::still(x)
        } else {
            Path::new(Event::new(leaves, x), &legs).unwrap_or_else(|bad| {
                found.say(
                    id,
                    match bad {
                        BadPath::NoTime(i) => {
                            format!("{name}'s leg {} takes no time: give it some beats", i + 1)
                        }
                        BadPath::TooFast(i) => format!(
                            "{name}'s leg {} is as fast as a signal or faster: give it more than {} beats or fewer tiles",
                            i + 1,
                            show(legs[i].1.abs())
                        ),
                        BadPath::TooFine => {
                            format!("{name}'s legs need rounder numbers")
                        }
                    },
                );
                Path::still(x)
            })
        };
        let log_from = found.number(
            id,
            &format!("{name}'s record start"),
            part.log_from,
            0.0..=MAX_BEATS,
        );
        let keeps = found.number(
            id,
            &format!("How long {name}'s record keeps"),
            part.log_keeps,
            0.0..=MAX_BEATS,
        );
        observers.push(Observer {
            actor: record.actor.clone(),
            color: found.color(id, &name, &part.color),
            name,
            path,
            log_from,
            log_keeps: (keeps.sign() > 0).then_some(keeps),
        });
    }

    for (what, count, most) in [
        ("lamps", lamps.len(), MAX_LAMPS),
        ("observers", observers.len(), MAX_OBSERVERS),
        ("questions", question_records.len(), MAX_QUESTIONS),
    ] {
        if count > most {
            found.say(
                who,
                format!("This exhibit has {count} {what}: {most} is the most"),
            );
        }
    }
    if lamps.is_empty() {
        found.say(who, "There's no lamp yet: add Signal lamp to an actor");
    }
    if observers.is_empty() {
        found.say(who, "There's nobody to watch yet: add Observer to an actor");
    }
    lamps.sort_by(|a, b| a.x.cmp(&b.x).then_with(|| a.name.cmp(&b.name)));
    observers.sort_by(|a, b| a.name.cmp(&b.name));
    for (i, lamp) in lamps.iter().enumerate() {
        if lamps[..i].iter().any(|other| same(&other.name, &lamp.name)) {
            found.say(
                &lamp.actor,
                format!("Two lamps are called {}: rename one", lamp.name),
            );
        }
        if lamps[..i]
            .iter()
            .any(|other| other.glyph == lamp.glyph && other.color == lamp.color)
        {
            found.say(
                &lamp.actor,
                format!(
                    "{} looks just like another lamp: change its color or shape",
                    lamp.name
                ),
            );
        }
    }
    for (i, one) in observers.iter().enumerate() {
        if observers[..i].iter().any(|two| same(&two.name, &one.name)) {
            found.say(
                &one.actor,
                format!("Two observers are called {}: rename one", one.name),
            );
        }
    }
    if !found.0.is_empty() {
        return Err(found.0);
    }

    let variant = variant.unwrap_or(part.variant);
    let start_view = match id_of(&part.start_view) {
        None => 0,
        Some(id) => observers
            .iter()
            .position(|o| o.actor == id)
            .unwrap_or_else(|| {
                found.say(
                    who,
                    "The observer it starts from isn't in this scene: pick another",
                );
                0
            }),
    };
    let mut questions = Vec::new();
    let mut numbers = Vec::new();
    let mut asked: Vec<(QuestionPart, &Record)> = question_records
        .iter()
        .map(|record| (found.part("Signal question", record), *record))
        .collect();
    asked.sort_by(|a, b| a.0.title.cmp(&b.0.title));
    for (part, record) in asked {
        if let Some(question) = question(&mut found, record, &part, &lamps, &observers) {
            questions.push(question);
            numbers.push(part.flash.max(1) as usize - 1);
        }
    }
    for (i, one) in questions.iter().enumerate() {
        if questions[..i]
            .iter()
            .any(|two: &Question| same(&two.title, &one.title))
        {
            found.say(
                &one.actor,
                format!("Two questions are called {}: rename one", one.title),
            );
        }
    }
    if !found.0.is_empty() {
        return Err(found.0);
    }
    let metres = speed.approx() * tile.approx();
    let mut model = Model {
        actor: exhibit.actor.clone(),
        origin,
        metres: metres as f32,
        speed,
        length,
        pace: (part.pace * 100.0).round() as u32,
        autoplay: part.autoplay,
        stop_on_arrival: part.stop_on_arrival,
        depth: part.beat_depth as f32,
        trails,
        start_view,
        autosave,
        slot: part.slot.clone(),
        variant: 0,
        lamps,
        observers,
        questions,
        signals: vec![],
        planned: vec![],
        digest: String::new(),
    };
    let planned = model.plan(&numbers);
    if planned.is_err() {
        found.say(
            who,
            "These numbers are too fine to keep exact: use rounder ones",
        );
        return Err(found.0);
    }
    model.reach()?;
    model.sense()?;
    if variant > 0 {
        let Some(made) = crate::puzzle::variant(&model, variant) else {
            found.say(
                who,
                format!("No set of flashes makes puzzle {variant} here: give it more beats, or use puzzle 0"),
            );
            return Err(found.0);
        };
        model = made;
    }
    model.seal();
    Ok(Some(model))
}

fn named(found: &mut Found, actor: &str, what: &str, name: &str) {
    if name.trim().is_empty() {
        found.say(actor, format!("This {what} has no name: give it one"));
    } else if name.chars().count() > 24 {
        found.say(
            actor,
            format!("{name} is a long name: keep it to 24 letters"),
        );
    }
}

fn same(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

pub fn slot_is_plain(slot: &str) -> bool {
    (1..=40).contains(&slot.len())
        && slot
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn question(
    found: &mut Found,
    record: &Record,
    part: &QuestionPart,
    lamps: &[Lamp],
    observers: &[Observer],
) -> Option<Question> {
    let id = record.actor.as_str();
    let before = found.0.len();
    named(found, id, "question", &part.title);
    let title = part.title.trim().to_string();
    let ask = match part.ask.as_str() {
        "sent_first" => Ask::SentFirst,
        "arrived_first" => Ask::ArrivedFirst,
        "clock_ahead" => Ask::ClockAhead,
        other => {
            found.say(id, format!("{title} asks {other:?}: pick one of the list"));
            return None;
        }
    };
    let observer = |id: &str| observers.iter().position(|o| o.actor == id);
    let Some(at) = id_of(&part.at).and_then(observer) else {
        found.say(
            id,
            format!("{title} has nobody to answer it: pick an observer in this scene"),
        );
        return None;
    };
    let mut chart = Chart::HALL;
    if ask == Ask::SentFirst
        && let Some(of) = id_of(&part.chart)
    {
        match observer(of) {
            None => found.say(
                id,
                format!("{title}'s chart isn't an observer in this scene: pick one, or clear it for the hall"),
            ),
            Some(of) => {
                let legs = observers[of].path.legs();
                let leg = part.leg.max(1) as usize - 1;
                if legs.is_empty() {
                    chart.of = Some((of, 0));
                } else if let Some(leg_found) = legs.get(leg) {
                    chart = Chart {
                        of: Some((of, leg)),
                        speed: leg_found.speed,
                    };
                } else {
                    found.say(
                        id,
                        format!(
                            "{title} goes by leg {} but {} has {}: pick one of those",
                            part.leg,
                            observers[of].name,
                            legs.len()
                        ),
                    );
                }
            }
        }
    }
    let mut about = Vec::new();
    let mut other = None;
    if ask == Ask::ClockAhead {
        other = id_of(&part.other).and_then(observer);
        match other {
            None => found.say(
                id,
                format!("{title} has no second clock: pick another observer"),
            ),
            Some(two) if two == at => found.say(
                id,
                format!("{title} compares a clock with itself: pick another observer"),
            ),
            _ => {}
        }
    } else {
        // Nothing picked means every lamp.
        let all: Vec<String> = lamps.iter().map(|lamp| lamp.actor.clone()).collect();
        let picked = if part.about.is_empty() {
            &all
        } else {
            &part.about
        };
        for actor in picked {
            let Some(lamp) = lamps.iter().position(|lamp| lamp.actor == *actor) else {
                found.say(
                    id,
                    format!("{title} is about a lamp that isn't in this scene: pick another"),
                );
                continue;
            };
            if about.contains(&lamp) {
                found.say(
                    id,
                    format!("{title} names {} twice: remove one", lamps[lamp].name),
                );
            } else if lamps[lamp].flashes.len() < part.flash.max(1) as usize {
                found.say(
                    id,
                    format!(
                        "{title} asks about flash {} but {} has {}: pick an earlier one",
                        part.flash,
                        lamps[lamp].name,
                        lamps[lamp].flashes.len()
                    ),
                );
            } else {
                about.push(lamp);
            }
        }
        about.sort_unstable();
        if about.len() < 2 && found.0.len() == before {
            found.say(
                id,
                format!("{title} needs two lamps to compare: add another"),
            );
        }
    }
    (found.0.len() == before).then_some(Question {
        actor: record.actor.clone(),
        title,
        ask,
        at,
        chart,
        // Lamps for now; `plan` turns them into signals.
        about,
        other,
    })
}

impl Model {
    /// Works out every flash, every arrival and every meeting. `numbers` is
    /// which flash each question is about; its lamps become signals.
    fn plan(&mut self, numbers: &[usize]) -> Result<(), TooFine> {
        self.lay_signals()?;
        for (question, number) in self.questions.iter_mut().zip(numbers) {
            for about in &mut question.about {
                *about = signal_of(&self.signals, *about, *number).ok_or(TooFine)?;
            }
        }
        Ok(())
    }

    /// The same exhibit with other flashes. Each lamp keeps how many it has,
    /// so a question still means the same flash.
    pub fn with_flashes(&self, flashes: Vec<Vec<Ratio>>, variant: u32) -> Result<Model, TooFine> {
        let mut made = self.clone();
        for (lamp, flashes) in made.lamps.iter_mut().zip(flashes) {
            lamp.flashes = flashes;
        }
        made.variant = variant;
        made.lay_signals()?;
        Ok(made)
    }

    fn lay_signals(&mut self) -> Result<(), TooFine> {
        self.signals.clear();
        self.planned.clear();
        for (l, lamp) in self.lamps.iter().enumerate() {
            for (number, t) in lamp.flashes.iter().enumerate() {
                let sent = Event::new(*t, lamp.x);
                let mut arrives = Vec::with_capacity(self.observers.len());
                for observer in &self.observers {
                    arrives.push(observer.path.reached_by(sent)?);
                }
                self.signals.push(Signal {
                    lamp: l,
                    number,
                    sent,
                    arrives,
                });
            }
        }
        for (signal, s) in self.signals.iter().enumerate() {
            self.planned.push(Planned {
                at: s.sent,
                what: What::Sent { signal },
            });
            for (observer, at) in s.arrives.iter().enumerate() {
                self.planned.push(Planned {
                    at: *at,
                    what: What::Arrived { signal, observer },
                });
            }
        }
        for a in 0..self.observers.len() {
            for b in a + 1..self.observers.len() {
                let (one, two) = (&self.observers[a].path, &self.observers[b].path);
                for (from, _) in together(one, two, self.length)? {
                    if from.sign() > 0 {
                        self.planned.push(Planned {
                            at: one.event(from)?,
                            what: What::Met { a, b },
                        });
                    }
                }
            }
        }
        // What happens after the exhibit ends never happens.
        let length = self.length;
        self.planned.retain(|p| p.at.t <= length);
        self.planned
            .sort_by(|a, b| a.at.t.cmp(&b.at.t).then(a.what.cmp(&b.what)));
        Ok(())
    }

    /// How late each lamp may flash, and whether it keeps to that.
    fn reach(&mut self) -> Result<(), Vec<Problem>> {
        let mut found = Found::default();
        for (l, lamp) in self.lamps.iter_mut().enumerate() {
            let mut furthest: Option<(Ratio, usize)> = None;
            for (o, observer) in self.observers.iter().enumerate() {
                let latest = observer
                    .path
                    .place(self.length)
                    .and_then(|x| self.length.minus(x.minus(lamp.x)?.abs()));
                if let Ok(latest) = latest
                    && furthest.is_none_or(|(least, _)| latest < least)
                {
                    furthest = Some((latest, o));
                }
            }
            let Some((latest, o)) = furthest else {
                continue;
            };
            lamp.latest = latest;
            let who = &self.observers[o];
            for signal in self
                .signals
                .iter()
                .filter(|s| s.lamp == l && s.sent.t > latest)
            {
                found.say(
                    &lamp.actor,
                    format!(
                        "{}'s flash at {} only reaches {} at beat {}, after the end: flash by {}, or make the exhibit longer",
                        lamp.name,
                        show(signal.sent.t),
                        who.name,
                        show(signal.arrives[o].t),
                        show_f((latest.approx() * 100.0).floor() / 100.0)
                    ),
                );
            }
        }
        if found.0.is_empty() {
            Ok(())
        } else {
            Err(found.0)
        }
    }

    /// Questions nobody could ever put in this hall.
    fn sense(&self) -> Result<(), Vec<Problem>> {
        let mut found = Found::default();
        for question in &self.questions {
            let Some(other) = question.other else {
                continue;
            };
            let (a, b) = (&self.observers[question.at], &self.observers[other]);
            match crate::puzzle::trip(self, question.at, other) {
                Ok(Some(trip)) => {
                    let told = a.path.gains_on(&b.path, trip.0, trip.1);
                    if !matches!(told, Ok(Some(_))) {
                        found.say(
                            &question.actor,
                            format!(
                                "{}: these two clocks end too close to tell apart exactly: change a leg",
                                question.title
                            ),
                        );
                    }
                }
                _ => found.say(
                    &question.actor,
                    format!(
                        "{}: {} and {} never part and meet again before beat {}: bring one back",
                        question.title,
                        a.name,
                        b.name,
                        show(self.length)
                    ),
                ),
            }
        }
        if found.0.is_empty() {
            Ok(())
        } else {
            Err(found.0)
        }
    }

    /// Names this exact setup, so a save can tell whether it still fits.
    /// Looks and pace don't count: they change nothing that happens.
    fn seal(&mut self) {
        let facts = json!({
            "kind": "relativity-1",
            "length": self.length.to_string(),
            "variant": self.variant,
            "lamps": self.lamps.iter().map(|l| json!([
                l.actor, l.name, l.x.to_string(),
                l.flashes.iter().map(Ratio::to_string).collect::<Vec<_>>(),
            ])).collect::<Vec<_>>(),
            "observers": self.observers.iter().map(|o| json!([
                o.actor, o.name, o.path.event(Ratio::ZERO).map(|e| e.x.to_string()).ok(),
                o.path.legs().iter().map(|leg| json!([
                    leg.from.t.to_string(), leg.to.t.to_string(), leg.to.x.to_string(),
                ])).collect::<Vec<_>>(),
                o.log_from.to_string(), o.log_keeps.map(|k| k.to_string()),
            ])).collect::<Vec<_>>(),
            "questions": self.questions.iter().map(|q| json!([
                q.actor, q.title, format!("{:?}", q.ask), q.at, q.chart.speed.to_string(),
                q.about, q.other,
            ])).collect::<Vec<_>>(),
        });
        self.digest = hex(&Sha256::digest(facts.to_string().as_bytes()));
    }

    pub fn signal_name(&self, signal: usize) -> String {
        let s = &self.signals[signal];
        let lamp = &self.lamps[s.lamp];
        if lamp.flashes.len() == 1 {
            lamp.name.clone()
        } else {
            format!("{} {}", lamp.name, s.number + 1)
        }
    }

    pub fn observer_named(&self, name: &str) -> Option<usize> {
        self.observers.iter().position(|o| same(&o.name, name))
    }

    pub fn lamp_named(&self, name: &str) -> Option<usize> {
        self.lamps.iter().position(|l| same(&l.name, name))
    }

    pub fn question_named(&self, name: &str) -> Option<usize> {
        self.questions.iter().position(|q| same(&q.title, name))
    }

    /// "the hall", or "Ferry" and its leg when it has several.
    pub fn chart_name(&self, chart: Chart) -> String {
        match chart.of {
            None => "the hall".to_string(),
            Some((of, leg)) => {
                let observer = &self.observers[of];
                if observer.path.legs().len() > 1 {
                    format!("{} on leg {}", observer.name, leg + 1)
                } else {
                    observer.name.clone()
                }
            }
        }
    }
}

fn signal_of(signals: &[Signal], lamp: usize, number: usize) -> Option<usize> {
    signals
        .iter()
        .position(|s| s.lamp == lamp && s.number == number)
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A number as people read it: to the hundredth, without loose zeros.
pub fn show(value: Ratio) -> String {
    show_f(value.approx())
}

pub fn show_f(value: f64) -> String {
    let text = format!("{value:.2}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" {
        "0".into()
    } else {
        text.into()
    }
}
