//! What the Living world panel's fields read and write. A field is a path
//! into the world's document and a kind, so every part of it is edited by
//! the same few controls.
use blockloom_core::living::LivingSpec;
use blockloom_core::living::spec::Phase;
use serde_json::{Map, Value, json};

/// The lists of the document, and the settings at its top.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) enum Group {
    World,
    Resources,
    Kinds,
    Regions,
    Routes,
    People,
    Crowds,
    Rules,
    Materials,
    Cells,
    Links,
    Bindings,
    Terrain,
    Sites,
}

impl Group {
    pub const LISTS: [Group; 7] = [
        Group::Regions,
        Group::Resources,
        Group::Rules,
        Group::Kinds,
        Group::People,
        Group::Routes,
        Group::Crowds,
    ];

    pub const MATERIAL_LISTS: [Group; 5] = [
        Group::Cells,
        Group::Links,
        Group::Bindings,
        Group::Terrain,
        Group::Sites,
    ];

    pub fn single(self) -> bool {
        matches!(self, Group::World | Group::Materials)
    }

    pub fn material(self) -> bool {
        self == Group::Materials || Self::MATERIAL_LISTS.contains(&self)
    }

    pub fn items(self, spec: &Value) -> &Value {
        match self {
            Group::World => spec,
            Group::Materials => &spec["materials"],
            group if group.material() => &spec["materials"][self.key()],
            _ => &spec[self.key()],
        }
    }

    pub fn items_mut(self, spec: &mut Value) -> &mut Value {
        match self {
            Group::World => spec,
            Group::Materials => &mut spec["materials"],
            group if group.material() => &mut spec["materials"][self.key()],
            _ => &mut spec[self.key()],
        }
    }

    /// Its place in the document.
    pub fn key(self) -> &'static str {
        match self {
            Group::World => "",
            Group::Resources => "resources",
            Group::Kinds => "kinds",
            Group::Regions => "regions",
            Group::Routes => "routes",
            Group::People => "entities",
            Group::Crowds => "crowds",
            Group::Rules => "rules",
            Group::Materials => "materials",
            Group::Cells => "cells",
            Group::Links => "links",
            Group::Bindings => "bindings",
            Group::Terrain => "terrain_supports",
            Group::Sites => "sites",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Group::World => "Clock and limits",
            Group::Resources => "Resources",
            Group::Kinds => "Kinds",
            Group::Regions => "Regions",
            Group::Routes => "Routes",
            Group::People => "People",
            Group::Crowds => "Crowds",
            Group::Rules => "Rules",
            Group::Materials => "Finite materials",
            Group::Cells => "Storage cells",
            Group::Links => "Connections",
            Group::Bindings => "Actor bindings",
            Group::Terrain => "Terrain supports",
            Group::Sites => "Terrain sites",
        }
    }

    /// One of them, for buttons and headings.
    pub fn one(self) -> &'static str {
        match self {
            Group::World => "Clock and limits",
            Group::Resources => "Resource",
            Group::Kinds => "Kind",
            Group::Regions => "Region",
            Group::Routes => "Route",
            Group::People => "Person",
            Group::Crowds => "Crowd",
            Group::Rules => "Rule",
            Group::Materials => "Finite materials",
            Group::Cells => "Storage cell",
            Group::Links => "Connection",
            Group::Bindings => "Actor binding",
            Group::Terrain => "Terrain support",
            Group::Sites => "Terrain site",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Group::World => "A tick is the smallest step of the world's time.",
            Group::Resources => "Anything regions and people hold a whole number of.",
            Group::Kinds => "A sort of person or thing with a name, and the actor it appears as.",
            Group::Regions => "Its people appear as actors when a player is within its radius.",
            Group::Routes => "Nothing moves between regions without one.",
            Group::People => "Anybody or anything with a name of its own.",
            Group::Crowds => "Nearby actors that stand for a count and have no names.",
            Group::Rules => "Its steps all happen or none do.",
            Group::Materials => {
                "Water and heat use whole game units. Only the host runs this field. Actor moisture and VOXEL water levels stay separate."
            }
            Group::Cells => {
                "A cell holds finite water in a vessel or in pores. Water adds to the load. Wetting halves the strength. Zero disables a wet threshold or strength test. Choose Ground or a supporting cell."
            }
            Group::Links => {
                "Water follows fill levels or pumps one way. Set fractions in thousandths. A valve must be positive. A watched cell must match at the start of the tick. Earlier connections have priority."
            }
            Group::Terrain => {
                "Choose a top-level 3D terrain with collision on. It supplies its own collider in headless play. Keep it free of manual colliders, rigid bodies, controllers and bindings."
            }
            Group::Sites => {
                "Bind a store to a supported cube in the shared save plugin. The valve can open only in the second position. Use palette IDs and whole X, Y, Z cell coordinates."
            }
            Group::Bindings => {
                "Choose a 3D decoration or kinematic body. Travel is the offset at full value, in whole millimetres along X, Y and Z."
            }
        }
    }

    /// What `rules::check` calls one of these before its id.
    pub fn place(self) -> &'static str {
        match self {
            Group::World => "",
            Group::Resources => "resource",
            Group::Kinds => "kind",
            Group::Regions => "region",
            Group::Routes => "route",
            Group::People => "entity",
            Group::Crowds => "crowd",
            Group::Rules => "rule",
            Group::Materials => "materials",
            Group::Cells => "cell",
            Group::Links => "link",
            Group::Bindings => "binding",
            Group::Terrain => "terrain",
            Group::Sites => "site",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Kind {
    Text,
    /// A whole number.
    Number,
    Decimal,
    Toggle,
    /// On unless the document says otherwise.
    ToggleOn,
    /// What the document holds, and what it is called.
    Choice(&'static [(&'static str, &'static str)]),
    /// The id of something in another list.
    Of(Group),
    /// The name of an actor in the project.
    Actor,
    ActorId,
    Endpoint,
    Substeps,
    Millimetres,
    GridPoint,
    /// The id of a scene.
    Scene,
    /// `farmland, coast`
    Words,
    /// `grain 40, tools 2`
    Amounts,
    /// `sky clear, price 2`
    Fields,
    /// `10, 0, -4`
    Point,
    /// Points with `;` between them.
    Points,
    /// `odo friend 5, mara owes 20`
    Relations,
    Json,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Slot {
    pub path: &'static str,
    pub label: &'static str,
    pub kind: Kind,
    /// What an empty field stands for.
    pub empty: &'static str,
}

pub(super) const fn slot(
    path: &'static str,
    label: &'static str,
    kind: Kind,
    empty: &'static str,
) -> Slot {
    Slot {
        path,
        label,
        kind,
        empty,
    }
}

const POLICIES: &[(&str, &str)] = &[("play", "With the game"), ("host", "Also while paused")];
const CHANGES: &[(&str, &str)] = &[
    ("adopt", "Take up new rules"),
    ("keep", "Keep its own rules"),
];
const SAVES: &[(&str, &str)] = &[("always", "All the time"), ("asked", "When the game saves")];
const TRIGGERS: &[(&str, &str)] = &[
    ("every", "Every so often"),
    ("signal", "A signal"),
    ("arrival", "An arrival"),
    ("stock", "A stock crossing a line"),
    ("random", "Chance"),
];
const PHASES: &[(&str, &str)] = &[
    ("weather", "1 Weather"),
    ("make", "2 Make"),
    ("use", "3 Use"),
    ("leave", "4 Leave"),
    ("arrive", "5 Arrive"),
    ("interrupt", "6 Interrupt"),
    ("finish", "7 Finish"),
    ("tell", "8 Tell"),
];
const LINES: &[(&str, &str)] = &[("false", "Reaches"), ("true", "Falls below")];
const DOORS: &[(&str, &str)] = &[("true", "Open"), ("false", "Close")];
pub(super) const STEPS: &[(&str, &str)] = &[
    ("make", "Make"),
    ("use", "Use up"),
    ("move", "Hand over"),
    ("send", "Send away"),
    ("travel", "Travel"),
    ("set", "Set a field"),
    ("signal", "Signal"),
    ("cancel", "Call off a signal"),
    ("recall", "Turn around"),
    ("hold", "Hold on the road"),
    ("release", "Let go on"),
    ("route", "Open or close a route"),
    ("spawn", "New person"),
    ("retire", "Gone for good"),
    ("relate", "Change a relation"),
    ("learn", "Find out"),
    ("tell", "Tell the game"),
    ("note", "Note in history"),
];

const ID: Slot = slot("id", "Id", Kind::Text, "");
const NAME: Slot = slot("name", "Name", Kind::Text, "From its id");

const WORLD: &[Slot] = &[
    slot("clock.tick_millis", "Tick, in ms of play", Kind::Number, ""),
    slot("clock.day_ticks", "Ticks in a day", Kind::Number, ""),
    slot("clock.policy", "Time passes", Kind::Choice(POLICIES), ""),
    slot("clock.away", "Time away counts", Kind::Toggle, ""),
    slot("clock.away_limit", "Most ticks away", Kind::Number, ""),
    slot("clock.seed", "Seed", Kind::Number, ""),
    slot("changes", "When rules change", Kind::Choice(CHANGES), ""),
    slot("saves", "It is saved", Kind::Choice(SAVES), ""),
    slot("limits.near", "Most people on screen", Kind::Number, ""),
    slot(
        "limits.step_micros",
        "Work per step, in µs",
        Kind::Number,
        "",
    ),
    slot("limits.history", "History per region", Kind::Number, ""),
    slot("limits.life", "History per person", Kind::Number, ""),
    slot(
        "limits.behind",
        "Clock waits when behind by",
        Kind::Number,
        "",
    ),
    slot("limits.pending", "Most events waiting", Kind::Number, ""),
    slot("limits.receipts", "Answers kept", Kind::Number, ""),
];

const RULE: &[Slot] = &[
    ID,
    NAME,
    slot("enabled", "On", Kind::ToggleOn, ""),
    slot("regions", "Regions", Kind::Words, "Every region"),
    slot("trigger.on", "Runs on", Kind::Choice(TRIGGERS), ""),
];

fn trigger(on: &str) -> &'static [Slot] {
    const RESOURCE: Slot = slot(
        "trigger.resource",
        "Resource",
        Kind::Of(Group::Resources),
        "",
    );
    match on {
        "every" => {
            &const {
                [
                    slot("trigger.ticks", "Every, in ticks", Kind::Number, ""),
                    slot("trigger.offset", "First at tick", Kind::Number, "0"),
                ]
            }
        }
        "signal" => &const { [slot("trigger.signal", "Signal", Kind::Text, "")] },
        "arrival" => &const { [RESOURCE] },
        "stock" => {
            &const {
                [
                    RESOURCE,
                    slot("trigger.below", "When it", Kind::Choice(LINES), ""),
                    slot("trigger.amount", "This many", Kind::Number, ""),
                ]
            }
        }
        "random" => {
            &const {
                [slot(
                    "trigger.rate",
                    "Times in a million ticks",
                    Kind::Text,
                    "",
                )]
            }
        }
        _ => &[],
    }
}

/// The fields of one step.
pub(super) fn step(does: &str) -> &'static [Slot] {
    const RESOURCE: Slot = slot("resource", "Resource", Kind::Of(Group::Resources), "");
    const AMOUNT: Slot = slot("amount", "Amount", Kind::Text, "");
    const WHO: Slot = slot("who", "Who", Kind::Text, "them");
    const OF: Slot = slot("of", "Whose", Kind::Text, "The region's");
    const FROM: Slot = slot("from", "From", Kind::Text, "The region");
    const UP_TO: Slot = slot("up_to", "Or what there is", Kind::Toggle, "");
    const TO: Slot = slot("to", "To", Kind::Text, "");
    match does {
        "make" => {
            &const {
                [
                    RESOURCE,
                    AMOUNT,
                    slot("to", "For", Kind::Text, "The region"),
                ]
            }
        }
        "use" => &const { [RESOURCE, AMOUNT, FROM, UP_TO] },
        "move" => {
            &const {
                [
                    RESOURCE,
                    AMOUNT,
                    FROM,
                    slot("to", "To", Kind::Text, "The region"),
                    UP_TO,
                ]
            }
        }
        "send" => {
            &const {
                [
                    RESOURCE,
                    AMOUNT,
                    TO,
                    slot("with", "Carried by", Kind::Text, "Nobody"),
                    UP_TO,
                ]
            }
        }
        "travel" => &const { [WHO, TO] },
        "set" => {
            &const {
                [
                    slot("field", "Field", Kind::Text, ""),
                    OF,
                    slot("value", "Value", Kind::Text, ""),
                ]
            }
        }
        "signal" => {
            &const {
                [
                    slot("signal", "Signal", Kind::Text, ""),
                    slot("after", "Ticks later", Kind::Text, "0"),
                    slot("to", "Heard in", Kind::Text, "Here"),
                    slot("about", "About", Kind::Text, "Nobody"),
                    slot("amount", "Amount", Kind::Text, "0"),
                ]
            }
        }
        "cancel" => {
            &const {
                [
                    slot("signal", "Signal", Kind::Text, ""),
                    slot("to", "Heard in", Kind::Text, "Here"),
                    slot("about", "About", Kind::Text, "Anybody"),
                ]
            }
        }
        "recall" => &const { [slot("who", "Who", Kind::Text, "")] },
        "hold" => &const { [WHO, slot("ticks", "For ticks", Kind::Text, "Until let go")] },
        "release" => &const { [WHO] },
        "route" => {
            &const {
                [
                    slot("route", "Route", Kind::Of(Group::Routes), ""),
                    slot("open", "Do", Kind::Choice(DOORS), ""),
                ]
            }
        }
        "spawn" => {
            &const {
                [
                    slot("kind", "Kind", Kind::Of(Group::Kinds), ""),
                    slot("id", "Id", Kind::Text, "From the kind"),
                    NAME,
                ]
            }
        }
        "retire" => &const { [WHO, slot("why", "Why", Kind::Text, "")] },
        "relate" => {
            &const {
                [
                    WHO,
                    slot("to", "To", Kind::Text, ""),
                    slot("relation", "Relation", Kind::Text, ""),
                    slot("by", "By", Kind::Text, ""),
                ]
            }
        }
        "learn" => &const { [WHO, slot("field", "Field", Kind::Text, ""), OF] },
        "tell" => &const { [slot("message", "Broadcast", Kind::Text, "")] },
        "note" => &const { [slot("text", "Text", Kind::Text, "")] },
        _ => &[],
    }
}

/// The fields of one thing, in order. A rule's steps come after them.
pub(super) fn slots(group: Group, item: &Value) -> Vec<Slot> {
    let list: &[Slot] = match group {
        Group::World => WORLD,
        Group::Materials
        | Group::Cells
        | Group::Links
        | Group::Bindings
        | Group::Terrain
        | Group::Sites => {
            return super::materials::slots(group, item);
        }
        Group::Resources => &[ID, NAME],
        Group::Kinds => &[ID, NAME, slot("actor", "Appears as", Kind::Actor, "")],
        Group::Regions => &[
            ID,
            NAME,
            slot("tags", "Tags", Kind::Words, "None"),
            slot("scene", "Scene", Kind::Scene, ""),
            slot("center", "Center", Kind::Point, ""),
            slot("radius", "Radius", Kind::Decimal, ""),
            slot("spread", "People stand within", Kind::Decimal, ""),
            slot("stock", "Stock", Kind::Amounts, "grain 40, tools 2"),
            slot("room", "Room for", Kind::Amounts, "No limit"),
            slot("fields", "Fields", Kind::Fields, "sky clear, price 2"),
        ],
        Group::Routes => &[
            ID,
            slot("from", "From", Kind::Of(Group::Regions), ""),
            slot("to", "To", Kind::Of(Group::Regions), ""),
            slot("ticks", "Ticks on the way", Kind::Number, ""),
            slot("both_ways", "Both ways", Kind::ToggleOn, ""),
            slot("open", "Open", Kind::ToggleOn, ""),
            slot("path", "By way of", Kind::Points, "Straight"),
        ],
        Group::People => &[
            ID,
            NAME,
            slot("kind", "Kind", Kind::Of(Group::Kinds), ""),
            slot("home", "Home", Kind::Of(Group::Regions), ""),
            slot("stock", "Stock", Kind::Amounts, "Nothing"),
            slot("fields", "Fields", Kind::Fields, "None"),
            slot("relations", "Relations", Kind::Relations, "odo friend 5"),
        ],
        Group::Crowds => &[
            slot("resource", "Resource", Kind::Of(Group::Resources), ""),
            slot("actor", "Appears as", Kind::Actor, ""),
            slot("each", "One stands for", Kind::Number, ""),
            slot("most", "Most on screen", Kind::Number, ""),
        ],
        Group::Rules => {
            let on = item["trigger"]["on"].as_str().unwrap_or("every");
            let mut list = RULE.to_vec();
            list.extend(trigger(on));
            list.push(slot("phase", "In a tick", Kind::Choice(PHASES), ""));
            list.push(slot("each", "Once for each", Kind::Of(Group::Kinds), ""));
            if matches!(on, "signal" | "arrival" | "stock") {
                list.push(slot("retry", "Try again after", Kind::Number, "Never"));
                if item["retry"].as_i64().unwrap_or(0) > 0 {
                    list.push(slot("tries", "Tries", Kind::Number, "100"));
                }
            }
            list.push(slot("quiet", "Leave out of history", Kind::Toggle, ""));
            list.push(slot("provider", "Plugin rule", Kind::Text, "None"));
            if item["provider"].as_str().is_some_and(|p| !p.is_empty()) {
                list.push(slot("settings", "Its settings", Kind::Json, ""));
            } else {
                list.push(slot("if", "If", Kind::Text, "Always"));
            }
            return list;
        }
    };
    list.to_vec()
}

/// What is at a dotted path, or null.
fn at<'a>(item: &'a Value, path: &str) -> &'a Value {
    path.split('.').fold(item, |here, key| &here[key])
}

fn number(value: &Value) -> String {
    match value.as_f64() {
        Some(n) if value.is_f64() => (n as f32).to_string(),
        _ => value.to_string(),
    }
}

fn point(value: &Value) -> String {
    let list = value.as_array().into_iter().flatten();
    list.map(number).collect::<Vec<_>>().join(", ")
}

fn plain(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        other => number(other),
    }
}

/// A field as text. A toggle reads `true` or `false`.
pub(super) fn text(item: &Value, slot: &Slot) -> String {
    let value = if slot.path.is_empty() {
        item
    } else {
        at(item, slot.path)
    };
    let pairs = |value: &Value| {
        let map = value.as_object().into_iter().flatten();
        map.map(|(key, value)| format!("{key} {}", plain(value)))
            .collect::<Vec<_>>()
            .join(", ")
    };
    match slot.kind {
        Kind::Substeps if value.is_null() => "1".into(),
        Kind::Toggle => (value == true).to_string(),
        Kind::ToggleOn => (value != false).to_string(),
        Kind::Choice(options) => match value {
            Value::Null => options[0].0.to_string(),
            other => plain(other),
        },
        Kind::Words => {
            let list = value.as_array().into_iter().flatten();
            list.map(plain).collect::<Vec<_>>().join(", ")
        }
        Kind::Amounts | Kind::Fields => pairs(value),
        Kind::Point | Kind::Millimetres | Kind::GridPoint => point(value),
        Kind::Points => {
            let list = value.as_array().into_iter().flatten();
            list.map(point).collect::<Vec<_>>().join("; ")
        }
        Kind::Relations => {
            let list = value.as_array().into_iter().flatten();
            list.map(|r| {
                format!(
                    "{} {} {}",
                    plain(&r["to"]),
                    plain(&r["relation"]),
                    plain(&r["value"])
                )
            })
            .collect::<Vec<_>>()
            .join(", ")
        }
        Kind::Json if value.is_null() => String::new(),
        Kind::Json => value.to_string(),
        _ => plain(value),
    }
}

fn parts(raw: &str) -> impl Iterator<Item = &str> {
    raw.split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
}

fn whole(label: &str, raw: &str) -> Result<Value, String> {
    raw.trim()
        .parse::<i64>()
        .map(Value::from)
        .map_err(|_| format!("{label} takes a whole number"))
}

fn three(label: &str, raw: &str) -> Result<Value, String> {
    let list: Vec<f32> = raw
        .split(',')
        .map(|n| n.trim().parse().ok().filter(|n: &f32| n.is_finite()))
        .collect::<Option<_>>()
        .ok_or_else(|| format!("{label} takes points like 10, 0, -4"))?;
    match list[..] {
        [x, y] => Ok(json!([x, y, 0.0])),
        [x, y, z] => Ok(json!([x, y, z])),
        _ => Err(format!("{label} takes points like 10, 0, -4")),
    }
}

/// `tools 2` as its name and the rest.
fn pair<'a>(label: &str, part: &'a str, like: &str) -> Result<(&'a str, &'a str), String> {
    part.split_once(char::is_whitespace)
        .map(|(name, rest)| (name, rest.trim()))
        .ok_or_else(|| format!("{label} is written like {like}"))
}

/// Writes a field from text. Nothing written is the field's usual value.
pub(super) fn write(item: &mut Value, slot: &Slot, raw: &str) -> Result<(), String> {
    let raw = raw.trim();
    let label = slot.label;
    if slot.path.is_empty() {
        *item = json!(raw);
        return Ok(());
    }
    let value = match slot.kind {
        Kind::Toggle | Kind::ToggleOn => json!(raw == "true"),
        Kind::Choice(_) if raw == "true" || raw == "false" => json!(raw == "true"),
        _ if raw.is_empty() => Value::Null,
        Kind::Number | Kind::Endpoint | Kind::Substeps => whole(label, raw)?,
        Kind::Millimetres | Kind::GridPoint => {
            let parsed = raw
                .split(',')
                .map(|n| n.trim().parse::<i32>())
                .collect::<Result<Vec<_>, _>>();
            match parsed {
                Ok(v) if v.len() == 3 => json!(v),
                _ if matches!(slot.kind, Kind::GridPoint) => {
                    return Err(format!(
                        "{label} needs three whole numbers: enter X, Y, Z in cells"
                    ));
                }
                _ => {
                    return Err(format!(
                        "{label} needs three whole numbers: enter X, Y, Z in mm"
                    ));
                }
            }
        }
        Kind::Decimal => raw
            .parse::<f32>()
            .ok()
            .filter(|n| n.is_finite())
            .map(|n| json!(n))
            .ok_or_else(|| format!("{label} takes a number"))?,
        Kind::Words => parts(raw).map(Value::from).collect(),
        Kind::Amounts => {
            let mut map = Map::new();
            for part in parts(raw) {
                let (name, n) = pair(label, part, "grain 40, tools 2")?;
                map.insert(name.to_string(), whole(label, n)?);
            }
            Value::Object(map)
        }
        Kind::Fields => {
            let mut map = Map::new();
            for part in parts(raw) {
                let (name, rest) = pair(label, part, "sky clear, price 2")?;
                let value = rest
                    .parse::<i64>()
                    .map_or_else(|_| json!(rest), |n| json!(n));
                map.insert(name.to_string(), value);
            }
            Value::Object(map)
        }
        Kind::Point => three(label, raw)?,
        Kind::Points => raw
            .split(';')
            .filter(|part| !part.trim().is_empty())
            .map(|part| three(label, part))
            .collect::<Result<_, _>>()?,
        Kind::Relations => parts(raw)
            .map(|part| {
                let words: Vec<&str> = part.split_whitespace().collect();
                let [to, relation, value] = words[..] else {
                    return Err(format!("{label} are written like odo friend 5"));
                };
                Ok(json!({"to": to, "relation": relation, "value": whole(label, value)?}))
            })
            .collect::<Result<_, _>>()?,
        Kind::Json => {
            serde_json::from_str(raw).map_err(|why| format!("{label} aren't JSON: {why}"))?
        }
        Kind::Text | Kind::Choice(_) | Kind::Of(_) | Kind::Actor | Kind::ActorId | Kind::Scene => {
            json!(raw)
        }
    };
    // Another trigger has other fields.
    if slot.path == "trigger.on" {
        if at(item, slot.path) != raw {
            item["trigger"] = new_trigger(raw);
        }
        return Ok(());
    }
    let (parents, key) = slot.path.rsplit_once('.').unwrap_or(("", slot.path));
    let mut here = item;
    for parent in parents.split('.').filter(|p| !p.is_empty()) {
        here = &mut here[parent];
    }
    let Some(map) = here.as_object_mut() else {
        return Err("That isn't there any more: pick it again".into());
    };
    if value.is_null()
        && matches!(
            slot.kind,
            Kind::Text | Kind::Of(_) | Kind::Actor | Kind::ActorId | Kind::Scene
        )
        && map.get(key).is_some()
        && REQUIRED.contains(&key)
    {
        map.insert(key.to_string(), json!(""));
    } else if value.is_null() {
        map.remove(key);
    } else {
        map.insert(key.to_string(), value);
    }
    Ok(())
}

/// Words that stay in the document when they are empty, for the check to
/// speak about.
const REQUIRED: &[&str] = &[
    "id", "kind", "home", "from", "to", "resource", "amount", "signal", "rate", "field", "value",
    "route", "relation", "by", "message", "text",
];

fn new_trigger(on: &str) -> Value {
    match on {
        "signal" => json!({"on": "signal", "signal": "go"}),
        "arrival" => json!({"on": "arrival"}),
        "stock" => json!({"on": "stock", "resource": "", "amount": 10}),
        "random" => json!({"on": "random", "rate": "1000"}),
        _ => json!({"on": "every", "ticks": 60}),
    }
}

/// A step with everything it can't do without.
pub(super) fn new_step(does: &str, spec: &Value) -> Value {
    let first = |group: Group| first(spec, group, 0);
    let resource = first(Group::Resources);
    match does {
        "make" | "use" => json!({"do": does, "resource": resource, "amount": "1"}),
        "move" => {
            json!({"do": does, "resource": resource, "amount": "1", "to": first(Group::People)})
        }
        "send" => {
            json!({"do": does, "resource": resource, "amount": "1", "to": first(Group::Regions)})
        }
        "travel" => json!({"do": does, "to": first(Group::Regions)}),
        "set" => json!({"do": does, "field": "mood", "value": "1"}),
        "signal" | "cancel" => json!({"do": does, "signal": "go"}),
        "recall" => json!({"do": does, "who": first(Group::People)}),
        "hold" => json!({"do": does, "ticks": "10"}),
        "route" => json!({"do": does, "route": first(Group::Routes), "open": false}),
        "spawn" => json!({"do": does, "kind": first(Group::Kinds)}),
        "retire" => json!({"do": does}),
        "relate" => {
            json!({"do": does, "to": first(Group::People), "relation": "friend", "by": "1"})
        }
        "learn" => json!({"do": does, "field": "mood"}),
        "tell" => json!({"do": does, "message": "news"}),
        _ => json!({"do": "note", "text": "It happened"}),
    }
}

fn first(spec: &Value, group: Group, at: usize) -> String {
    let key = if group == Group::Crowds {
        "resource"
    } else {
        "id"
    };
    plain(&group.items(spec)[at][key])
}

/// A new thing for a list, ready to run where that is possible.
pub(super) fn new_item(spec: &Value, group: Group) -> Value {
    let taken: Vec<String> = ids(spec, group);
    let base = match group {
        Group::World => "",
        Group::People => "somebody",
        _ => group.place(),
    };
    let id = (1..)
        .map(|n| {
            if n == 1 {
                base.to_string()
            } else {
                format!("{base}_{n}")
            }
        })
        .find(|id| !taken.contains(id))
        .unwrap_or_default();
    match group {
        Group::World | Group::Materials => Value::Null,
        Group::Cells => json!({"id":id, "capacity":1000}),
        Group::Terrain => json!(""),
        Group::Sites => json!({"cell":first(spec,Group::Cells,0),"valve":"",
            "from":[0,1,0],"to":[1,1,0],"before":1,"after":1}),
        Group::Links => json!({"from":0,"to":1,"rate":10,"diffuse":125}),
        Group::Bindings => {
            json!({"cell": first(spec, Group::Cells, 0), "property":"water", "full":1000, "travel_mm":[0,1000,0]})
        }
        Group::Resources | Group::Kinds => json!({"id": id}),
        Group::Regions => {
            json!({"id": id, "center": [0.0, 0.0, 0.0], "radius": 0.0, "spread": 5.0})
        }
        Group::Routes => json!({
            "id": id, "from": first(spec, Group::Regions, 0), "to": first(spec, Group::Regions, 1),
            "ticks": 60,
        }),
        Group::People => json!({
            "id": id, "kind": first(spec, Group::Kinds, 0), "home": first(spec, Group::Regions, 0),
        }),
        Group::Crowds => json!({
            "resource": first(spec, Group::Resources, 0), "actor": "", "each": 1, "most": 8,
        }),
        Group::Rules => json!({
            "id": id, "trigger": new_trigger("every"), "phase": Phase::default().word(),
            "steps": [new_step("note", spec)],
        }),
    }
}

pub(super) fn ids(spec: &Value, group: Group) -> Vec<String> {
    let list = group.items(spec).as_array().map_or(0, Vec::len);
    (0..list).map(|at| first(spec, group, at)).collect()
}

/// What one of a list is called there.
pub(super) fn title(item: &Value, group: Group) -> String {
    let word = |key: &str| item[key].as_str().unwrap_or_default().trim().to_string();
    if group == Group::Crowds {
        let (resource, actor) = (word("resource"), word("actor"));
        return format!("{resource} as {actor}");
    }
    match (word("name"), word("id")) {
        (name, _) if !name.is_empty() => name,
        (_, id) if !id.is_empty() => id,
        _ => "No id yet".into(),
    }
}

/// The document as the project would hold it, or why it can't.
pub(super) fn parse(spec: &Value) -> Result<LivingSpec, String> {
    serde_json::from_value(spec.clone()).map_err(|why| why.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use blockloom_core::living::rules::check;
    use blockloom_core::physics::sample;
    use blockloom_core::scene::Mode;

    fn samples() -> Vec<Value> {
        [
            ("two-villages", Mode::ThreeD),
            ("wild-meadows", Mode::TwoD),
            ("thaw-valley", Mode::TwoD),
        ]
        .map(|(name, mode)| {
            serde_json::to_value(sample::build(name, "T", mode).unwrap().living).unwrap()
        })
        .to_vec()
    }

    /// Every field of every part, with its steps, and nothing left without
    /// a field.
    #[test]
    fn every_field_reads_and_writes_back_the_same() {
        for spec in samples() {
            let whole = parse(&spec).unwrap();
            let mut again = spec.clone();
            for slot in slots(Group::World, &spec) {
                let raw = text(&again, &slot);
                write(&mut again, &slot, &raw).unwrap();
            }
            for group in Group::LISTS {
                let list = again.get_mut(group.key()).and_then(Value::as_array_mut);
                for item in list.into_iter().flatten() {
                    let mut seen: Vec<&str> = vec![];
                    for slot in slots(group, item) {
                        let raw = text(item, &slot);
                        write(item, &slot, &raw).unwrap_or_else(|why| panic!("{why}: {raw}"));
                        seen.push(slot.path.split('.').next().unwrap());
                    }
                    seen.extend(["steps", "else"]);
                    for key in item.as_object().unwrap().keys() {
                        assert!(seen.contains(&key.as_str()), "{key} has no field");
                    }
                    if group != Group::Rules {
                        continue;
                    }
                    for branch in ["steps", "else"] {
                        let steps = item.get_mut(branch).and_then(Value::as_array_mut);
                        for one in steps.into_iter().flatten() {
                            let does = one["do"].as_str().unwrap().to_string();
                            let mut seen = vec!["do"];
                            for slot in step(&does) {
                                let raw = text(one, slot);
                                write(one, slot, &raw).unwrap();
                                seen.push(slot.path);
                            }
                            for key in one.as_object().unwrap().keys() {
                                assert!(seen.contains(&key.as_str()), "{does}: {key}");
                            }
                        }
                    }
                }
            }
            assert_eq!(parse(&again).unwrap(), whole);
        }
    }

    /// A new one of anything is in order in a world that has what it names,
    /// and so is every step.
    #[test]
    fn whatever_is_added_runs() {
        let mut spec = samples().remove(0);
        for group in Group::LISTS {
            for _ in 0..2 {
                let mut item = new_item(&spec, group);
                if group == Group::Crowds {
                    // The one thing only a project can name.
                    item["actor"] = json!("Farmer");
                }
                if spec[group.key()].is_null() {
                    spec[group.key()] = json!([]);
                }
                spec[group.key()].as_array_mut().unwrap().push(item);
            }
        }
        for (does, _) in STEPS {
            let mut rule = new_item(&spec, Group::Rules);
            rule["each"] = json!("farmer");
            rule["steps"] = json!([new_step(does, &spec)]);
            spec["rules"].as_array_mut().unwrap().push(rule);
        }
        let faults: Vec<_> = check(&parse(&spec).unwrap())
            .into_iter()
            .filter(|p| !p.warning)
            .collect();
        assert!(faults.is_empty(), "{faults:?}");
    }

    #[test]
    fn a_field_says_how_it_is_written() {
        let mut region = json!({"id": "brook"});
        let of = |label: &str| {
            slots(Group::Regions, &Value::Null)
                .into_iter()
                .find(|slot| slot.label == label)
                .unwrap()
        };
        for (label, bad) in [
            ("Stock", "grain"),
            ("Stock", "grain lots"),
            ("Center", "1, 2, 3, 4"),
            ("Radius", "wide"),
        ] {
            assert!(write(&mut region, &of(label), bad).is_err(), "{label}");
        }
        write(&mut region, &of("Stock"), " grain 40 , tools 2,").unwrap();
        write(&mut region, &of("Fields"), "sky dark clouds, price -3").unwrap();
        write(&mut region, &of("Tags"), "coast, farmland").unwrap();
        assert_eq!(
            region,
            json!({"id": "brook", "stock": {"grain": 40, "tools": 2},
                "fields": {"sky": "dark clouds", "price": -3}, "tags": ["coast", "farmland"]})
        );
        write(&mut region, &of("Stock"), "").unwrap();
        assert!(region.get("stock").is_none());
    }

    #[test]
    fn another_trigger_starts_over() {
        let on = RULE[4];
        let mut rule = json!({"id": "r", "trigger": {"on": "every", "ticks": 7}});
        write(&mut rule, &on, "every").unwrap();
        assert_eq!(rule["trigger"]["ticks"], 7);
        write(&mut rule, &on, "random").unwrap();
        assert_eq!(rule["trigger"], json!({"on": "random", "rate": "1000"}));
    }
}
