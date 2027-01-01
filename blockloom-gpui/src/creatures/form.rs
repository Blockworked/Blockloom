//! What the Creatures panel's fields read and write: a family's document as
//! JSON, and rows of fields that each name a place in it. No drawing here.
use blockloom_core::creature::mind::{Cue, Does, Mood, Until};
use blockloom_core::creature::propose::Measure;
use blockloom_core::creature::recipe::{
    Family, Founders, Gene, HoldKind, KitRef, Num, PartSpec, Recipe, Role, Slot, Solid, Wears,
};
use serde_json::{Map, Value, json};

/// The lists of a family, and what is said about all of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Group {
    Family,
    Parts,
    Genes,
    Moods,
    Starts,
}

impl Group {
    pub const LISTS: [Group; 4] = [Group::Parts, Group::Genes, Group::Moods, Group::Starts];

    pub fn path(self) -> &'static str {
        match self {
            Group::Family => "",
            Group::Parts => "/recipe/parts",
            Group::Genes => "/recipe/genes",
            Group::Moods => "/recipe/mind/moods",
            Group::Starts => "/starts",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Group::Family => "The whole family",
            Group::Parts => "Parts",
            Group::Genes => "Genes",
            Group::Moods => "Moods",
            Group::Starts => "Begin with",
        }
    }

    pub fn add(self) -> &'static str {
        match self {
            Group::Family => "",
            Group::Parts => "Add a part",
            Group::Genes => "Add a gene",
            Group::Moods => "Add a mood",
            Group::Starts => "Add some to begin with",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Group::Family => {
                "Everybody keeps the recipe they were born under, and hands it to their young. An edit is for newcomers from now on."
            }
            Group::Parts => {
                "Sizes are in millimetres. Type a gene's id instead of a number and each one has its own."
            }
            Group::Genes => "A number that is inherited and changes a little now and then.",
            Group::Moods => {
                "What it does, and what makes it do something else. The first is how it begins."
            }
            Group::Starts => "Who is there when the world begins.",
        }
    }
}

pub(super) type Options = Vec<(String, String)>;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Kind {
    Text,
    Whole,
    /// A whole number or a gene's id.
    Num,
    /// Three whole numbers, or genes when `genes`.
    Three {
        genes: bool,
    },
    /// Ids with commas between.
    Names,
    /// `nectar 3, shell 1`.
    Amounts,
    Toggle,
    /// The recipe's kit, as the reference that the kit's editor copies.
    Kit,
    /// A slot or a function of the kit. A reference that names a part says
    /// both at once.
    Worn,
    /// One of these: what is written, what is shown.
    Choice(Options),
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Field {
    /// A JSON pointer into the document.
    pub path: String,
    pub label: &'static str,
    pub kind: Kind,
    pub value: String,
    pub empty: &'static str,
}

/// Something a button does to the document.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Act {
    Push(String, Value),
    Cut(String, usize),
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Row {
    Head(String),
    Field(Field),
    /// Rows that belong together and can go.
    Card(Vec<Row>, Act),
    Do(&'static str, Act),
}

/// What the project has that a family may name.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Around {
    pub regions: Options,
    pub actors: Vec<String>,
}

pub(super) fn open(family: &Family) -> Value {
    serde_json::to_value(family).unwrap_or_default()
}

pub(super) fn parse(doc: &Value) -> Result<Family, String> {
    serde_json::from_value(doc.clone()).map_err(|e| format!("That can't be read: {e}"))
}

fn say(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        Value::Array(all) => all.iter().map(say).collect::<Vec<_>>().join(", "),
        Value::Object(all) => (all.iter())
            .map(|(key, n)| format!("{key} {}", say(n)))
            .collect::<Vec<_>>()
            .join(", "),
        other => other.to_string(),
    }
}

fn read(doc: &Value, path: &str) -> String {
    doc.pointer(path).map(say).unwrap_or_default()
}

fn whole(label: &str, raw: &str) -> Result<i64, String> {
    let raw = if raw.is_empty() { "0" } else { raw };
    raw.parse()
        .map_err(|_| format!("{label}: write a whole number"))
}

const REFERENCE: &str = "paste the reference that the kit's editor copies";

/// A copied reference: `{"kit": {...}, "part": {"path", "function"}}`, or
/// only what is in `kit`.
fn reference(raw: &str) -> Result<(KitRef, Option<Wears>), String> {
    let not = |_| format!("That is no reference to a kit: {REFERENCE}");
    let value: Value = serde_json::from_str(raw).map_err(not)?;
    let kit = value.get("kit").unwrap_or(&value).clone();
    let kit: KitRef = serde_json::from_value(kit).map_err(not)?;
    if kit.digest.is_empty() {
        return Err(format!("That reference names no edition: {REFERENCE}"));
    }
    let word = |key: &str| Some(value.get("part")?.get(key)?.as_str()?.to_string());
    let part = word("path").map(|slot| Wears {
        slot,
        function: word("function").unwrap_or_default(),
    });
    Ok((kit, part))
}

/// Sets something a recipe leaves out when it has none.
fn set(doc: &mut Value, above: &str, key: &str, value: Option<Value>) -> Result<(), String> {
    let above = doc.pointer_mut(above).and_then(Value::as_object_mut);
    let above = above.ok_or("That is gone already")?;
    match value {
        Some(value) => above.insert(key.into(), value),
        None => above.remove(key),
    };
    Ok(())
}

/// Writes what a part wears. Without a slot and a function it wears nothing.
fn wear(doc: &mut Value, path: &str, raw: &str) -> Result<(), String> {
    let (part, key) = path.rsplit_once("/wears/").ok_or("That field is nowhere")?;
    let old = doc.pointer(&format!("{part}/wears")).cloned();
    let mut wears = old.unwrap_or_else(|| json!(Wears::default()));
    if raw.starts_with('{') {
        let (kit, worn) = reference(raw)?;
        let worn = worn.ok_or("That reference names no part: copy it with one picked")?;
        match doc.pointer("/recipe/kit") {
            Some(own) if *own != json!(kit) => {
                return Err(
                    "That part is of another kit or edition: give the whole family that one first"
                        .into(),
                );
            }
            _ => set(doc, "/recipe", "kit", Some(json!(kit)))?,
        }
        wears = json!(worn);
    } else {
        wears[key] = json!(raw);
    }
    let bare = wears == json!(Wears::default());
    set(doc, part, "wears", (!bare).then_some(wears))
}

/// Writes what was typed or picked at a field's place.
pub(super) fn write(doc: &mut Value, field: &Field, raw: &str) -> Result<(), String> {
    let (raw, label) = (raw.trim(), field.label);
    let split = || raw.split(',').map(str::trim).filter(|t| !t.is_empty());
    let num = |text: &str| json!(Num::parse(text));
    let value = match &field.kind {
        Kind::Kit => {
            let kit = match raw {
                "" => None,
                raw => Some(json!(reference(raw)?.0)),
            };
            return set(doc, "/recipe", "kit", kit);
        }
        Kind::Worn => return wear(doc, &field.path, raw),
        Kind::Text | Kind::Choice(_) => json!(raw),
        Kind::Toggle => json!(raw == "true"),
        Kind::Whole => json!(whole(label, raw)?),
        Kind::Num => num(raw),
        Kind::Three { genes } => {
            let all: Vec<Value> = if *genes {
                split().map(num).collect()
            } else {
                split()
                    .map(|n| whole(label, n).map(|n| json!(n)))
                    .collect::<Result<_, _>>()?
            };
            // Empty is no turn and no way along, as the field says.
            let all = if all.is_empty() {
                vec![json!(0); 3]
            } else {
                all
            };
            if all.len() != 3 {
                return Err(format!("{label}: write three numbers, such as 0, 100, 0"));
            }
            json!(all)
        }
        Kind::Names => json!(split().collect::<Vec<_>>()),
        Kind::Amounts => {
            let mut out = Map::new();
            for one in split() {
                let (name, n) = one.rsplit_once(' ').ok_or_else(|| {
                    format!("{label}: write a name and a number, such as nectar 3")
                })?;
                out.insert(name.trim().to_string(), json!(whole(label, n)?));
            }
            Value::Object(out)
        }
    };
    let (above, key) = field.path.rsplit_once('/').ok_or("That field is nowhere")?;
    let above = doc.pointer_mut(above).ok_or("That is gone already")?;
    // Another shape, doing or cue has other settings.
    let anew = match key {
        "is" => Some(json!(solid(raw))),
        "do" => Some(json!(does(raw))),
        "on" => Some(json!(cue(raw))),
        _ => None,
    };
    if let Some(anew) = anew {
        if above[key] != json!(raw) {
            *above = anew;
        }
        return Ok(());
    }
    above[key] = value;
    Ok(())
}

pub(super) fn act(doc: &mut Value, act: &Act) {
    match act {
        Act::Push(path, item) => {
            let Some((above, key)) = path.rsplit_once('/') else {
                return;
            };
            if let Some(above) = doc.pointer_mut(above) {
                if above[key].is_null() {
                    above[key] = json!([]);
                }
                if let Some(list) = above[key].as_array_mut() {
                    list.push(item.clone());
                }
            }
        }
        Act::Cut(path, at) => {
            if let Some(list) = doc.pointer_mut(path).and_then(Value::as_array_mut)
                && *at < list.len()
            {
                list.remove(*at);
            }
        }
    }
}

fn solid(is: &str) -> Solid {
    match is {
        "capsule" => Solid::Capsule {
            radius: 60.into(),
            length: 300.into(),
        },
        "ball" => Solid::Ball { radius: 80.into() },
        _ => Solid::default(),
    }
}

fn does(name: &str) -> Does {
    match name {
        "wander" => Does::Wander { reach: 8 },
        "go" => Does::Go {
            to: "Feeder".into(),
        },
        "flee" => Does::Flee {
            from: "Player".into(),
        },
        "gather" => Does::Gather,
        "home" => Does::Home,
        _ => Does::Rest,
    }
}

fn cue(name: &str) -> Cue {
    let resource = || "nectar".to_string();
    let who = || "Player".to_string();
    match name {
        "arrived" => Cue::Arrived,
        "stuck" => Cue::Stuck { seconds: 4 },
        "near" => Cue::Near {
            who: who(),
            within: 4,
        },
        "clear" => Cue::Clear {
            who: who(),
            within: 8,
        },
        "short" => Cue::Short {
            resource: resource(),
            below: 20,
        },
        "full" => Cue::Full {
            resource: resource(),
            amount: 40,
        },
        "hurt" => Cue::Hurt,
        "without" => Cue::Without { role: Role::Foot },
        _ => Cue::After { seconds: 5 },
    }
}

fn options(list: &[(&str, &str)]) -> Options {
    let own = |(a, b): &(&str, &str)| (a.to_string(), b.to_string());
    list.iter().map(own).collect()
}

const DOES: [(&str, &str); 6] = [
    ("rest", "Stands still"),
    ("wander", "Wanders about"),
    ("go", "Goes to the nearest"),
    ("flee", "Gets away from the nearest"),
    ("gather", "Goes to its own kind"),
    ("home", "Goes home"),
];

const CUES: [(&str, &str); 9] = [
    ("after", "After some seconds"),
    ("arrived", "When it gets there"),
    ("stuck", "When it is stuck"),
    ("near", "When somebody is near"),
    ("clear", "When nobody is near"),
    ("short", "When it runs low"),
    ("full", "When it has enough"),
    ("hurt", "When it lost a part"),
    ("without", "When it has none left"),
];

pub(super) fn count(family: &Family, group: Group) -> usize {
    match group {
        Group::Family => 1,
        Group::Parts => family.recipe.parts.len(),
        Group::Genes => family.recipe.genes.len(),
        Group::Moods => family.recipe.mind.moods.len(),
        Group::Starts => family.starts.len(),
    }
}

pub(super) fn title(family: &Family, group: Group, at: usize) -> String {
    let recipe = &family.recipe;
    let own = match group {
        Group::Family => Some(group.title().to_string()),
        Group::Parts => recipe.parts.get(at).map(|p| p.title().to_string()),
        Group::Genes => (recipe.genes.get(at)).map(|g| format!("{} {}", g.title(), g.value)),
        Group::Moods => recipe.mind.moods.get(at).map(|m| m.id.clone()),
        Group::Starts => (family.starts.get(at)).map(|s| format!("{} in {}", s.count, s.region)),
    };
    own.unwrap_or_default()
}

fn fresh(taken: Vec<&str>, wish: &str) -> String {
    (1..)
        .map(|n| format!("{wish}_{n}"))
        .find(|id| !taken.contains(&id.as_str()))
        .expect("some number is free")
}

/// One more of a list, with an id of its own.
pub(super) fn new_item(family: &Family, group: Group, around: &Around) -> Option<Value> {
    let recipe = &family.recipe;
    Some(match group {
        Group::Family => return None,
        Group::Parts => json!(PartSpec {
            id: fresh(recipe.parts.iter().map(|p| p.id.as_str()).collect(), "part"),
            role: Role::Mark,
            solid: solid("ball"),
            ..Default::default()
        }),
        Group::Genes => json!(Gene {
            id: fresh(recipe.genes.iter().map(|g| g.id.as_str()).collect(), "gene"),
            value: 50,
            ..Default::default()
        }),
        Group::Moods => json!(Mood {
            id: fresh(
                recipe.mind.moods.iter().map(|m| m.id.as_str()).collect(),
                "mood"
            ),
            ..Default::default()
        }),
        Group::Starts => json!(Founders {
            id: fresh(
                family.starts.iter().map(|s| s.id.as_str()).collect(),
                "start"
            ),
            region: around
                .regions
                .first()
                .map(|(id, _)| id.clone())
                .unwrap_or_default(),
            count: 1,
            ..Default::default()
        }),
    })
}

/// Takes one thing of a list out, and what speaks of it.
pub(super) fn remove(doc: &mut Value, group: Group, at: usize) -> Result<(), String> {
    let mut family = parse(doc)?;
    let recipe = &mut family.recipe;
    if group == Group::Family || at >= count_of(recipe, &family.starts, group) {
        return Ok(());
    }
    match group {
        Group::Family => {}
        Group::Parts => {
            let gone = recipe.parts[at].id.clone();
            if gone == recipe.root {
                return Err("Everything else hangs off its first part: make another the first, then take this out".into());
            }
            recipe.parts.remove(at);
            for part in &mut recipe.parts {
                for slot in &mut part.slots {
                    slot.grows.retain(|id| *id != gone);
                }
                part.slots.retain(|slot| !slot.grows.is_empty());
            }
        }
        Group::Genes => {
            // What read it keeps the value it had.
            let gene = recipe.genes.remove(at);
            let settle = |num: &mut Num| {
                if *num == Num::Gene(gene.id.clone()) {
                    *num = Num::Is(gene.value);
                }
            };
            for part in &mut recipe.parts {
                match &mut part.solid {
                    Solid::Box { size } => size.iter_mut().for_each(settle),
                    Solid::Capsule { radius, length } => {
                        settle(radius);
                        settle(length);
                    }
                    Solid::Ball { radius } => settle(radius),
                }
                for slot in &mut part.slots {
                    settle(&mut slot.count);
                    slot.turn.iter_mut().chain(&mut slot.bend).for_each(settle);
                    if slot.pick == gene.id {
                        slot.pick.clear();
                    }
                }
            }
        }
        Group::Moods => {
            let gone = recipe.mind.moods.remove(at).id;
            for mood in &mut recipe.mind.moods {
                mood.until.retain(|u| u.then != gone);
            }
        }
        Group::Starts => {
            family.starts.remove(at);
        }
    }
    *doc = open(&family);
    Ok(())
}

fn count_of(recipe: &Recipe, starts: &[Founders], group: Group) -> usize {
    match group {
        Group::Family => 1,
        Group::Parts => recipe.parts.len(),
        Group::Genes => recipe.genes.len(),
        Group::Moods => recipe.mind.moods.len(),
        Group::Starts => starts.len(),
    }
}

/// Every field among some rows, those inside cards too.
pub(super) fn fields(rows: &[Row]) -> Vec<&Field> {
    let mut out = Vec::new();
    for row in rows {
        match row {
            Row::Field(field) => out.push(field),
            Row::Card(rows, _) => out.extend(fields(rows)),
            _ => {}
        }
    }
    out
}

/// What there is to say about the `at`th of a list.
pub(super) fn rows(
    doc: &Value,
    family: &Family,
    around: &Around,
    group: Group,
    at: usize,
) -> Vec<Row> {
    let recipe = &family.recipe;
    let base = match group {
        Group::Family => String::new(),
        _ => format!("{}/{at}", group.path()),
    };
    let one = |path: &str, label: &'static str, kind: Kind, empty: &'static str| {
        let path = format!("{base}/{path}");
        Row::Field(Field {
            value: read(doc, &path),
            path,
            label,
            kind,
            empty,
        })
    };
    let head = |text: &str| Row::Head(text.to_string());
    let gene_choice = || {
        let mut all = options(&[("", "The first of them")]);
        all.extend(
            (recipe.genes.iter()).map(|g| (g.id.clone(), format!("What {} says", g.title()))),
        );
        Kind::Choice(all)
    };
    let mood_choice = || {
        Kind::Choice(
            (recipe.mind.moods.iter())
                .map(|m| (m.id.clone(), m.id.clone()))
                .collect(),
        )
    };
    let role_choice = || {
        let all = Role::ALL
            .iter()
            .map(|r| (r.word().to_string(), r.word().to_string()));
        Kind::Choice(all.collect())
    };
    let three = |genes| Kind::Three { genes };
    match group {
        Group::Family => {
            let parts = (recipe.parts.iter()).map(|p| (p.id.clone(), p.title().to_string()));
            vec![
                one("name", "Name", Kind::Text, "Its id is used"),
                one(
                    "body",
                    "Being born and growing",
                    Kind::Choice(options(&[
                        ("record", "Happens anywhere"),
                        ("real", "Waits until physics holds the body"),
                    ])),
                    "",
                ),
                one("most", "Most at once", Kind::Whole, ""),
                one(
                    "recipe/root",
                    "First part",
                    Kind::Choice(parts.collect()),
                    "",
                ),
                Row::Field(Field {
                    path: "/recipe/kit".into(),
                    label: "Wears the kit",
                    kind: Kind::Kit,
                    value: recipe
                        .kit
                        .as_ref()
                        .map_or_else(String::new, |k| json!(k).to_string()),
                    empty: "Paste a kit's reference",
                }),
                head("Having young"),
                one(
                    "recipe/breeding/parents",
                    "Parents (1 or 2)",
                    Kind::Whole,
                    "",
                ),
                one(
                    "recipe/breeding/grown",
                    "Percent grown first",
                    Kind::Whole,
                    "",
                ),
                one(
                    "recipe/breeding/rest",
                    "Ticks between young",
                    Kind::Whole,
                    "",
                ),
                one(
                    "recipe/breeding/change",
                    "Changes, of 1000 genes",
                    Kind::Whole,
                    "",
                ),
            ]
        }
        Group::Parts => {
            let Some(part) = recipe.parts.get(at) else {
                return Vec::new();
            };
            let mut looks = options(&[("", "Its own shape")]);
            looks.extend(around.actors.iter().map(|a| (a.clone(), a.clone())));
            let shapes = [("box", "Box"), ("capsule", "Capsule"), ("ball", "Ball")];
            let mut out = vec![
                one("name", "Name", Kind::Text, "Its id is used"),
                one("role", "Works as a", role_choice(), ""),
                one("solid/is", "Solid", Kind::Choice(options(&shapes)), ""),
            ];
            match part.solid {
                Solid::Box { .. } => {
                    out.push(one(
                        "solid/size",
                        "Wide, long, deep",
                        three(true),
                        "400, 400, 400",
                    ));
                }
                Solid::Capsule { .. } => {
                    out.push(one("solid/radius", "Radius", Kind::Num, ""));
                    out.push(one("solid/length", "Length", Kind::Num, ""));
                }
                Solid::Ball { .. } => out.push(one("solid/radius", "Radius", Kind::Num, "")),
            }
            out.extend([
                one("color", "Color", Kind::Text, "#RRGGBB"),
                one("look", "Looks like", Kind::Choice(looks), ""),
                one("wears/slot", "Or wears the kit's", Kind::Worn, "part/1"),
                one("wears/function", "Which is its", Kind::Worn, "Support"),
                one("density", "Kilograms a cubic metre", Kind::Whole, ""),
            ]);
            if part.id != recipe.root {
                out.push(one(
                    "hold/joint",
                    "Held by",
                    Kind::Choice(options(&[
                        ("fixed", "A stiff joint"),
                        ("hinge", "A hinge with a muscle"),
                    ])),
                    "",
                ));
                if part.hold.joint == HoldKind::Hinge {
                    out.push(one("hold/swing", "Swings, degrees", Kind::Whole, ""));
                }
                out.push(one(
                    "hold/strength",
                    "Strength, newton metres",
                    Kind::Whole,
                    "",
                ));
            }
            out.extend([
                head("Growing and losing it"),
                one("cost", "Takes", Kind::Amounts, "nectar 3, shell 1"),
                one("gives", "Gives", Kind::Amounts, "speed 150"),
                one("health", "Health", Kind::Whole, ""),
                one("regrows", "Times it grows back", Kind::Whole, "0"),
                head("What grows on it"),
            ]);
            for (n, slot) in part.slots.iter().enumerate() {
                let own = |path: &str, label, kind, empty| {
                    one(&format!("slots/{n}/{path}"), label, kind, empty)
                };
                let mut card = vec![
                    own("grows", "Grows", Kind::Names, "leg"),
                    own("count", "How many", Kind::Num, "1"),
                ];
                if slot.grows.len() > 1 {
                    card.push(own("pick", "Which of them", gene_choice(), ""));
                }
                card.push(own(
                    "at",
                    "Where, percent from the middle",
                    three(false),
                    "0, 100, 0",
                ));
                card.push(if slot.chain {
                    own("bend", "Each next one bent by", three(true), "0, 0, 0")
                } else {
                    let label = "Each next one further by";
                    own("step", label, three(false), "0, 0, 0")
                });
                card.extend([
                    own("turn", "Turned, degrees", three(true), "0, 0, 0"),
                    own("mirror", "One on each side", Kind::Toggle, ""),
                    own("chain", "Each on the one before", Kind::Toggle, ""),
                    own("order", "Grows later when higher", Kind::Whole, "0"),
                    own("when", "Only while", Kind::Text, "field.light >= 20"),
                ]);
                out.push(Row::Card(card, Act::Cut(format!("{base}/slots"), n)));
            }
            let taken = part.slots.iter().map(|s| s.id.as_str()).collect();
            let first = recipe
                .parts
                .iter()
                .find(|p| p.id != part.id && p.id != recipe.root);
            let slot = Slot {
                id: fresh(taken, "slot"),
                grows: first.map(|p| p.id.clone()).into_iter().collect(),
                ..Default::default()
            };
            out.push(Row::Do(
                "Add something that grows on it",
                Act::Push(format!("{base}/slots"), json!(slot)),
            ));
            out
        }
        Group::Genes => vec![
            one("name", "Name", Kind::Text, "Its id is used"),
            one("value", "Begins at", Kind::Whole, ""),
            one("least", "Least", Kind::Whole, ""),
            one("most", "Most", Kind::Whole, ""),
            one("step", "Changes by up to", Kind::Whole, ""),
            one("locked", "Never changes", Kind::Toggle, ""),
        ],
        Group::Moods => {
            let Some(mood) = recipe.mind.moods.get(at) else {
                return Vec::new();
            };
            let mut out = vec![one("does/do", "It", Kind::Choice(options(&DOES)), "")];
            match mood.does {
                Does::Wander { .. } => {
                    out.push(one("does/reach", "Metres from home", Kind::Whole, ""))
                }
                Does::Go { .. } => out.push(one("does/to", "Name or tag", Kind::Text, "Feeder")),
                Does::Flee { .. } => {
                    out.push(one("does/from", "Name or tag", Kind::Text, "Player"))
                }
                _ => {}
            }
            if mood.does.walks() {
                out.push(one("speed", "Percent of its speed", Kind::Whole, ""));
            }
            out.push(head("Until"));
            for (n, until) in mood.until.iter().enumerate() {
                let own = |path: &str, label, kind, empty| {
                    one(&format!("until/{n}/{path}"), label, kind, empty)
                };
                let mut card = vec![own("cue/on", "When", Kind::Choice(options(&CUES)), "")];
                match until.cue {
                    Cue::After { .. } | Cue::Stuck { .. } => {
                        card.push(own("cue/seconds", "Seconds", Kind::Whole, ""));
                    }
                    Cue::Near { .. } | Cue::Clear { .. } => card.extend([
                        own("cue/who", "Name or tag", Kind::Text, "Player"),
                        own("cue/within", "Metres", Kind::Whole, ""),
                    ]),
                    Cue::Short { .. } => card.extend([
                        own("cue/resource", "Of", Kind::Text, "nectar"),
                        own("cue/below", "Less than", Kind::Whole, ""),
                    ]),
                    Cue::Full { .. } => card.extend([
                        own("cue/resource", "Of", Kind::Text, "nectar"),
                        own("cue/amount", "At least", Kind::Whole, ""),
                    ]),
                    Cue::Without { .. } => card.push(own("cue/role", "No more", role_choice(), "")),
                    Cue::Arrived | Cue::Hurt => {}
                }
                card.push(own("then", "Turns to", mood_choice(), ""));
                card.push(own("tell", "Signals its region", Kind::Text, "Nothing"));
                out.push(Row::Card(card, Act::Cut(format!("{base}/until"), n)));
            }
            let until = Until {
                then: recipe
                    .mind
                    .moods
                    .iter()
                    .find(|m| m.id != mood.id)
                    .unwrap_or(mood)
                    .id
                    .clone(),
                ..Default::default()
            };
            out.push(Row::Do(
                "Add a way out",
                Act::Push(format!("{base}/until"), json!(until)),
            ));
            out
        }
        Group::Starts => vec![
            one("region", "Region", Kind::Choice(around.regions.clone()), ""),
            one("count", "How many", Kind::Whole, ""),
            one("grown", "Parts grown already", Kind::Whole, ""),
            one("stock", "Each holds", Kind::Amounts, "nectar 60"),
            one("varied", "Each a little different", Kind::Toggle, ""),
        ],
    }
}

/// What a body measures, the way one would say it.
pub(super) fn measured(measures: &Value) -> String {
    let all = Measure::ALL.into_iter().filter_map(|measure| {
        let n = measures[measure.word()].as_i64()?;
        let metres = n as f64 / 1000.0;
        Some(match measure {
            Measure::Leaves | Measure::Eyes if n == 0 => return None,
            Measure::Height => format!("{metres:.2} m high"),
            Measure::Width => format!("{metres:.2} m wide"),
            Measure::Length => format!("{metres:.2} m long"),
            Measure::Grams => format!("{metres:.1} kg"),
            Measure::Speed => format!("walks {metres:.2} m a second"),
            Measure::Cost => format!("takes {n} to grow"),
            Measure::Parts | Measure::Feet | Measure::Eyes | Measure::Leaves => {
                format!("{n} {}", measure.word())
            }
        })
    });
    all.collect::<Vec<_>>().join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use blockloom_core::creature::starters::{Starter, Stuff};

    fn family() -> Family {
        let mut family = Starter::Crawler.family("moss", "moss", &Stuff::default());
        family.starts = vec![Founders::default()];
        family
    }

    fn all(doc: &Value, family: &Family) -> Vec<Field> {
        let around = Around::default();
        let mut out = Vec::new();
        for group in [Group::Family].into_iter().chain(Group::LISTS) {
            for at in 0..count(family, group) {
                let rows = rows(doc, family, &around, group, at);
                out.extend(fields(&rows).into_iter().cloned());
            }
        }
        out
    }

    #[test]
    fn writing_what_a_field_says_changes_nothing() {
        for starter in Starter::ALL {
            let family = starter.family("one", "one", &Stuff::default());
            let doc = open(&family);
            let found = all(&doc, &family);
            assert!(found.len() > 100, "{}", found.len());
            for field in found {
                let mut next = doc.clone();
                write(&mut next, &field, &field.value).unwrap_or_else(|e| panic!("{field:?}: {e}"));
                assert_eq!(parse(&next).unwrap(), family, "{field:?}");
            }
        }
    }

    #[test]
    fn numbers_take_genes_and_lists_take_names() {
        let family = family();
        let mut doc = open(&family);
        let field = |doc: &Value, path: &str| {
            let family = parse(doc).unwrap();
            let found = all(doc, &family).into_iter().find(|f| f.path == path);
            found.unwrap_or_else(|| panic!("no {path}"))
        };
        let leg = family.recipe.part("leg").unwrap();
        let radius = format!("/recipe/parts/{leg}/solid/radius");
        let at = field(&doc, &radius);
        write(&mut doc, &at, "width").unwrap();
        let cost = field(&doc, &format!("/recipe/parts/{leg}/cost"));
        write(&mut doc, &cost, "nectar 5, shell 2").unwrap();
        assert!(write(&mut doc, &cost, "nectar").is_err());
        let place = field(&doc, &format!("/recipe/parts/{leg}/slots/0/at"));
        write(&mut doc, &place, "0, 50, 10").unwrap();
        assert!(
            write(&mut doc, &place, "0, 50")
                .unwrap_err()
                .contains("three numbers")
        );
        let next = parse(&doc).unwrap();
        let part = &next.recipe.parts[leg];
        assert_eq!(part.cost["shell"], 2);
        assert_eq!(part.slots[0].at, [0, 50, 10]);
        assert!(matches!(&part.solid, Solid::Capsule { radius: Num::Gene(g), .. } if g == "width"));
        assert_eq!(next.recipe.check(), []);
        // Another solid has other sides.
        let is = field(&doc, &format!("/recipe/parts/{leg}/solid/is"));
        write(&mut doc, &is, "ball").unwrap();
        assert!(matches!(
            parse(&doc).unwrap().recipe.parts[leg].solid,
            Solid::Ball { .. }
        ));
    }

    #[test]
    fn a_kit_is_pasted_worn_and_taken_off_again() {
        let family = family();
        let mut doc = open(&family);
        let field = |doc: &Value, path: &str| {
            let family = parse(doc).unwrap();
            let found = all(doc, &family).into_iter().find(|f| f.path == path);
            found.unwrap_or_else(|| panic!("no {path}"))
        };
        let foot = family.recipe.part("foot").unwrap();
        let (kit, slot, function) = (
            "/recipe/kit",
            format!("/recipe/parts/{foot}/wears/slot"),
            format!("/recipe/parts/{foot}/wears/function"),
        );
        let copied = |digit: &str| {
            json!({
                "kit": {"family": "marsh", "profile": "Smooth", "digest": digit.repeat(64)},
                "part": {"family": "marsh", "path": "part/1", "function": "Support"},
            })
            .to_string()
        };
        // Pasted on a part it gives the family its kit as well.
        let at = field(&doc, &slot);
        write(&mut doc, &at, &copied("a")).unwrap();
        let next = parse(&doc).unwrap().recipe;
        assert_eq!(next.check(), []);
        assert_eq!(next.kit.as_ref().unwrap().digest, "a".repeat(64));
        let worn = next.parts[foot].wears.as_ref().unwrap();
        assert_eq!((&*worn.slot, &*worn.function), ("part/1", "Support"));
        for path in [kit, &*slot, &*function] {
            let (at, mut same) = (field(&doc, path), doc.clone());
            write(&mut same, &at, &at.value).unwrap();
            assert_eq!(same, doc, "{path}");
        }
        // A part of another edition doesn't change the family's.
        let refused = write(&mut doc, &at, &copied("b")).unwrap_err();
        assert!(refused.contains("another kit or edition"), "{refused}");
        let of = field(&doc, kit);
        write(&mut doc, &of, &copied("b")).unwrap();
        assert_eq!(
            parse(&doc).unwrap().recipe.kit.unwrap().digest,
            "b".repeat(64)
        );
        assert!(write(&mut doc, &of, "marsh").unwrap_err().contains("paste"));
        // Taken off, the recipe is what it was.
        for path in [&*slot, &*function, kit] {
            let at = field(&doc, path);
            write(&mut doc, &at, "").unwrap();
        }
        assert_eq!(doc, open(&family));
        assert_eq!(parse(&doc).unwrap().recipe.digest(), family.recipe.digest());
    }

    #[test]
    fn taking_something_out_leaves_a_family_that_works() {
        let family = family();
        for (group, at) in [
            (Group::Parts, family.recipe.part("spike").unwrap()),
            (Group::Genes, 0),
            (Group::Genes, 1),
            (Group::Moods, 1),
        ] {
            let mut doc = open(&family);
            remove(&mut doc, group, at).unwrap();
            let next = parse(&doc).unwrap();
            assert_eq!(count(&next, group), count(&family, group) - 1);
            assert_eq!(next.recipe.check(), [], "{group:?} {at}");
        }
        let mut doc = open(&family);
        assert!(
            remove(&mut doc, Group::Parts, 0)
                .unwrap_err()
                .contains("first part")
        );
    }

    #[test]
    fn everything_new_is_sound() {
        let mut doc = open(&family());
        for group in Group::LISTS {
            for _ in 0..2 {
                let family = parse(&doc).unwrap();
                let item = new_item(&family, group, &Around::default()).unwrap();
                act(&mut doc, &Act::Push(group.path().into(), item));
            }
        }
        let family = parse(&doc).unwrap();
        assert_eq!(family.recipe.check(), []);
        for (n, part) in family.recipe.parts.iter().enumerate() {
            let rows = rows(&doc, &family, &Around::default(), Group::Parts, n);
            let push = rows.iter().rev().find_map(|r| match r {
                Row::Do(_, act) => Some(act.clone()),
                _ => None,
            });
            let mut next = doc.clone();
            act(&mut next, &push.unwrap());
            assert_eq!(
                parse(&next).unwrap().recipe.parts[n].slots.len(),
                part.slots.len() + 1
            );
        }
    }

    #[test]
    fn measures_read_like_words() {
        let said = measured(&json!({
            "parts": 19, "feet": 6, "eyes": 0, "height": 721, "grams": 21144, "speed": 1140, "cost": 50,
        }));
        assert_eq!(
            said,
            "19 parts, 6 feet, 0.72 m high, 21.1 kg, walks 1.14 m a second, takes 50 to grow"
        );
    }
}
