//! What the Machines panel's fields read and write: a machine's document as
//! JSON, and rows of fields that each name a place in it. No drawing here.
use blockloom_core::machine::MachineSpec;
use blockloom_core::machine::check::{PortType, goes_round, ports, states};
use blockloom_core::machine::spec::*;
use serde_json::{Value, json};

/// The lists of a machine, and what is said about all of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Group {
    Machine,
    Parts,
    Wires,
    Rules,
    Places,
    Ways,
    Cargo,
}

impl Group {
    pub const LISTS: [Group; 6] = [
        Group::Parts,
        Group::Wires,
        Group::Rules,
        Group::Places,
        Group::Ways,
        Group::Cargo,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Group::Machine => "",
            Group::Parts => "parts",
            Group::Wires => "wires",
            Group::Rules => "rules",
            Group::Places => "places",
            Group::Ways => "ways",
            Group::Cargo => "cargo",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Group::Machine => "The whole machine",
            Group::Parts => "Parts",
            Group::Wires => "Wires",
            Group::Rules => "Never together",
            Group::Places => "Places",
            Group::Ways => "Ways",
            Group::Cargo => "Crates",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Group::Machine => {
                "Where a player begins, what counts as getting through, and what must stay so."
            }
            Group::Parts => "",
            Group::Wires => "Carries one part's signal, turning or stock to another.",
            Group::Rules => {
                "Whatever would make all of these so at once is held back until it wouldn't."
            }
            Group::Places => "Somewhere a person can stand, marked by an actor.",
            Group::Ways => {
                "How one gets from one place to another, and what has to be so for that."
            }
            Group::Cargo => "Something people carry about, for plates that ask for it.",
        }
    }
}

/// An actor of the open scene, as far as a machine cares.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct ActorInfo {
    pub id: String,
    pub name: String,
    /// Its hinges and sliders, by the name they go by.
    pub joints: Vec<String>,
    pub corridor: bool,
    pub machine: bool,
}

pub(super) fn actors(project: &Value) -> Vec<ActorInfo> {
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    let mut out: Vec<ActorInfo> = Vec::new();
    for actor in project["actors"].as_array().into_iter().flatten() {
        let mut info = ActorInfo {
            id: text(&actor["id"]),
            name: text(&actor["name"]),
            ..Default::default()
        };
        let mut joints = 0;
        for c in actor["components"].as_array().into_iter().flatten() {
            match c["component"].as_str() {
                Some("Constraint") => {
                    joints += 1;
                    let name = text(&c["constraint"]["name"]);
                    let name = match name.trim() {
                        "" => joints.to_string(),
                        name => name.to_string(),
                    };
                    info.joints.push(name);
                }
                Some("Corridor") => info.corridor = true,
                Some("Machine") => info.machine = true,
                _ => {}
            }
        }
        out.push(info);
    }
    out.sort_by_key(|a| a.name.to_lowercase());
    out
}

/// The machine's document as the panel works on it, with every list there.
pub(super) fn open(spec: &MachineSpec) -> Value {
    let mut doc = serde_json::to_value(spec).unwrap_or_default();
    for key in Group::LISTS
        .map(Group::key)
        .into_iter()
        .chain(["goal", "wants"])
    {
        if doc[key].is_null() {
            doc[key] = json!([]);
        }
    }
    // Numbers that are only written down when they are something.
    for part in doc["parts"].as_array_mut().into_iter().flatten() {
        if part["does"]["kind"] == "mover" && part["does"]["cost"].is_null() {
            part["does"]["cost"] = json!({"amount": 0});
        }
    }
    for wire in doc["wires"].as_array_mut().into_iter().flatten() {
        if wire["ratio"].is_null() {
            wire["ratio"] = json!(1.0);
        }
    }
    doc
}

pub(super) fn parse(doc: &Value) -> Result<MachineSpec, String> {
    serde_json::from_value(doc.clone()).map_err(|e| format!("That can't be read: {e}"))
}

pub(super) type Options = Vec<(String, String)>;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Kind {
    Text,
    Number,
    Whole,
    Toggle,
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
    /// Adds to the list at a pointer.
    Push(String, Value),
    /// Takes one out of the list at a pointer.
    Cut(String, usize),
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Row {
    Head(String),
    Field(Field),
    /// What an input gets: the wire it has, and what it could have. Choosing
    /// nothing takes the wire out.
    Feed {
        label: String,
        to: End,
        wire: Option<String>,
        value: String,
        options: Options,
    },
    /// Rows that belong together and can go.
    Card(Vec<Row>, Act),
    Do(&'static str, Act),
    /// Another part to go to.
    Go(String, usize),
}

fn number(value: &Value) -> String {
    match value.as_f64() {
        // The document holds single floats, so say 0.1 and not 0.10000000149.
        Some(n) if value.is_f64() => (n as f32).to_string(),
        Some(n) => n.to_string(),
        None => String::new(),
    }
}

fn read(doc: &Value, path: &str) -> String {
    match doc.pointer(path) {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Bool(on)) => on.to_string(),
        Some(value) => number(value),
        None => String::new(),
    }
}

/// Writes what was typed or picked at a field's place.
pub(super) fn write(doc: &mut Value, field: &Field, raw: &str) -> Result<(), String> {
    let raw = raw.trim();
    let value = match field.kind {
        Kind::Text | Kind::Choice(_) => json!(raw),
        Kind::Toggle => json!(raw == "true"),
        Kind::Whole => {
            let n: Result<u32, _> = raw.parse();
            json!(n.map_err(|_| format!("{}: write a whole number, 0 or more", field.label))?)
        }
        Kind::Number => {
            let n: Option<f32> = raw.parse().ok().filter(|n: &f32| n.is_finite());
            json!(n.ok_or_else(|| format!("{}: write a number, such as 1.5", field.label))?)
        }
    };
    let (above, key) = field.path.rsplit_once('/').ok_or("That field is nowhere")?;
    let above = doc.pointer_mut(above).ok_or("That is gone already")?;
    // Another way of moving has other settings.
    if key == "by" {
        *above = match raw {
            "joint" => json!({"by": raw, "constraint": ""}),
            "rail" => json!({"by": raw, "corridor": "", "up": 0.0}),
            _ => json!({"by": raw, "axis": [0.0, 1.0, 0.0]}),
        };
        return Ok(());
    }
    if let Some(axis) = value.as_str().filter(|_| key == "axis") {
        let axis: Vec<f32> = axis.split(' ').filter_map(|n| n.parse().ok()).collect();
        above[key] = json!(axis);
        return Ok(());
    }
    match above {
        Value::Array(list) => {
            let at: usize = key.parse().map_err(|_| "That field is nowhere")?;
            *list.get_mut(at).ok_or("That is gone already")? = value;
        }
        _ => above[key] = value,
    }
    Ok(())
}

pub(super) fn act(doc: &mut Value, act: &Act) {
    match act {
        Act::Push(path, item) => {
            if let Some((above, key)) = path.rsplit_once('/')
                && let Some(above) = doc.pointer_mut(above)
            {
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

/// Gives an input what `from` says (`part.port`), or nothing, in place of
/// the wire it had there.
pub(super) fn feed(
    doc: &mut Value,
    to: &End,
    wire: Option<&str>,
    from: &str,
) -> Result<(), String> {
    let mut spec = parse(doc)?;
    let old = wire.and_then(|id| spec.wires.iter().position(|w| w.id == id));
    match from.split_once('.') {
        None => {
            if let Some(old) = old {
                spec.wires.remove(old);
            }
        }
        Some((part, port)) => {
            let from = End::new(part, port);
            if spec.wires.iter().any(|w| w.from == from && w.to == *to) {
                return Err("Those two are joined already".into());
            }
            let at = match old {
                Some(old) => {
                    spec.wires[old].from = from;
                    old
                }
                None => {
                    spec.wire((part, port), (&to.part, &to.port));
                    spec.wires.len() - 1
                }
            };
            if goes_round(&spec, &spec.wires[at]) {
                return Err(
                    "That goes round in a circle: put a Delay or a Latch in between".into(),
                );
            }
        }
    }
    *doc = open(&spec);
    Ok(())
}

/// Removes one thing of a list and whatever speaks of it.
pub(super) fn remove(doc: &mut Value, group: Group, at: usize) -> Result<(), String> {
    let mut spec = parse(doc)?;
    let gone = match group {
        Group::Machine => return Ok(()),
        Group::Parts => (at < spec.parts.len()).then(|| spec.parts.remove(at).id),
        Group::Wires => (at < spec.wires.len()).then(|| spec.wires.remove(at).id),
        Group::Rules => (at < spec.rules.len()).then(|| spec.rules.remove(at).id),
        Group::Places => (at < spec.places.len()).then(|| spec.places.remove(at).id),
        Group::Ways => (at < spec.ways.len()).then(|| spec.ways.remove(at).id),
        Group::Cargo => (at < spec.cargo.len()).then(|| spec.cargo.remove(at).id),
    };
    if let Some(id) = gone.filter(|_| group != Group::Wires) {
        spec.forget(&id);
        spec.ways.retain(|w| w.from != id && w.to != id);
        if spec.start == id {
            spec.start.clear();
        }
        let clear = |place: &mut String| {
            if *place == id {
                place.clear();
            }
        };
        for part in &mut spec.parts {
            match &mut part.does {
                Does::Control(c) => clear(&mut c.place),
                Does::Plate(p) => clear(&mut p.place),
                _ => {}
            }
        }
        spec.cargo.iter_mut().for_each(|c| clear(&mut c.place));
    }
    *doc = open(&spec);
    Ok(())
}

/// Something new for a list, or nothing when it needs more said first.
pub(super) fn new_item(doc: &Value, group: Group) -> Option<Value> {
    let spec = parse(doc).ok()?;
    let id = |wish: &str| spec.fresh_id(wish);
    let place = |n: usize| spec.places.get(n).map(|p| p.id.clone()).unwrap_or_default();
    Some(match group {
        Group::Rules => {
            json!({"id": id("rule"), "never": [{"part": "", "is": ""}, {"part": "", "is": ""}]})
        }
        Group::Places => {
            let id = id("place");
            json!({"id": id, "label": format!("Place {}", spec.places.len() + 1)})
        }
        Group::Ways => {
            json!({"id": id("way"), "from": place(0), "to": place(1), "both": true, "while": []})
        }
        Group::Cargo => {
            json!({"id": id("crate"), "label": "Crate", "actor": "", "place": spec.start})
        }
        _ => return None,
    })
}

/// The parts that are nowhere in the world, for the list of what to add.
pub(super) const LOOSE: [(&str, &str); 9] = [
    ("all", "All of several signals"),
    ("any", "Any of several signals"),
    ("not", "The other way round"),
    ("latch", "Latch: stays on until reset"),
    ("delay", "Delay"),
    ("order", "Signals in the right order"),
    ("store", "Store of a resource"),
    ("spring", "Store that never runs out"),
    ("flow", "Flow between stores"),
];

pub(super) fn loose(which: &str) -> Value {
    match which {
        "store" => json!({"kind": "store"}),
        "spring" => json!({"kind": "store", "endless": true}),
        "flow" => json!({"kind": "flow"}),
        op => json!({"kind": "logic", "op": op}),
    }
}

/// How one of a list is called.
pub(super) fn title(spec: &MachineSpec, group: Group, at: usize) -> String {
    let or = |label: &str, id: &str| {
        let label = label.trim();
        if label.is_empty() { id } else { label }.to_string()
    };
    match group {
        Group::Machine => Some(group.title().to_string()),
        Group::Parts => spec.parts.get(at).map(|p| p.title().to_string()),
        Group::Wires => spec.wires.get(at).map(|w| {
            let (from, to) = (spec.title(&w.from.part), spec.title(&w.to.part));
            format!("{from} to {to}{}", if w.cut { " (cut)" } else { "" })
        }),
        Group::Rules => spec.rules.get(at).map(|r| match r.label.trim() {
            "" => r
                .never
                .iter()
                .map(|t| say(spec, t))
                .collect::<Vec<_>>()
                .join(" and "),
            label => label.to_string(),
        }),
        Group::Places => spec.places.get(at).map(|p| or(&p.label, &p.id)),
        Group::Ways => spec.ways.get(at).map(|w| {
            let word = if w.both { "and" } else { "to" };
            format!("{} {word} {}", spec.title(&w.from), spec.title(&w.to))
        }),
        Group::Cargo => spec.cargo.get(at).map(|c| or(&c.label, &c.id)),
    }
    .unwrap_or_default()
}

fn say(spec: &MachineSpec, term: &Term) -> String {
    if term.part.is_empty() {
        return "?".into();
    }
    let not = if term.not { "not " } else { "" };
    format!("{} {not}{}", spec.title(&term.part), term.is)
}

pub(super) fn id_of(spec: &MachineSpec, group: Group, at: usize) -> &str {
    match group {
        Group::Machine => None,
        Group::Parts => spec.parts.get(at).map(|p| &p.id),
        Group::Wires => spec.wires.get(at).map(|p| &p.id),
        Group::Rules => spec.rules.get(at).map(|p| &p.id),
        Group::Places => spec.places.get(at).map(|p| &p.id),
        Group::Ways => spec.ways.get(at).map(|p| &p.id),
        Group::Cargo => spec.cargo.get(at).map(|p| &p.id),
    }
    .map_or("", String::as_str)
}

/// Finds what an id is, to jump to it from a message.
pub(super) fn find(spec: &MachineSpec, id: &str) -> Option<(Group, usize)> {
    Group::LISTS.into_iter().find_map(|group| {
        (0..count(spec, group))
            .find(|at| !id.is_empty() && id_of(spec, group, *at) == id)
            .map(|at| (group, at))
    })
}

pub(super) fn count(spec: &MachineSpec, group: Group) -> usize {
    match group {
        Group::Machine => 1,
        Group::Parts => spec.parts.len(),
        Group::Wires => spec.wires.len(),
        Group::Rules => spec.rules.len(),
        Group::Places => spec.places.len(),
        Group::Ways => spec.ways.len(),
        Group::Cargo => spec.cargo.len(),
    }
}

fn pairs(list: &[(&str, &str)]) -> Options {
    let own = |(a, b): &(&str, &str)| (a.to_string(), b.to_string());
    list.iter().map(own).collect()
}

/// Draws up the rows of one thing.
struct Sheet<'a> {
    doc: &'a Value,
    spec: &'a MachineSpec,
    actors: &'a [ActorInfo],
}

impl Sheet<'_> {
    fn field(&self, path: String, label: &'static str, kind: Kind, empty: &'static str) -> Row {
        let mut value = read(self.doc, &path);
        if let (true, Some(axis)) = (path.ends_with("/axis"), self.doc.pointer(&path)) {
            let axis = axis.as_array().into_iter().flatten();
            value = axis.map(number).collect::<Vec<_>>().join(" ");
        }
        Row::Field(Field {
            path,
            label,
            kind,
            value,
            empty,
        })
    }

    fn choice(&self, path: String, label: &'static str, options: &[(&str, &str)]) -> Row {
        self.field(path, label, Kind::Choice(pairs(options)), "")
    }

    /// Actors by id. One the document has by name reads as that actor.
    fn actor(&self, path: String, label: &'static str, none: &str, corridor: bool) -> Row {
        let mut options = vec![(String::new(), none.to_string())];
        let fits = self.actors.iter().filter(|a| !corridor || a.corridor);
        options.extend(fits.map(|a| (a.id.clone(), a.name.clone())));
        let mut row = self.field(path, label, Kind::Choice(options), "");
        if let Row::Field(field) = &mut row
            && let Some(actor) = self.actors.iter().find(|a| a.name == field.value)
        {
            field.value = actor.id.clone();
        }
        row
    }

    fn place(&self, path: String, label: &'static str, none: &str) -> Row {
        let mut options = vec![(String::new(), none.to_string())];
        let all = self.spec.places.iter();
        options.extend(all.map(|p| (p.id.clone(), self.spec.title(&p.id).to_string())));
        self.field(path, label, Kind::Choice(options), "")
    }

    /// One thing that is so: a part or place, a state, and whether not.
    fn term(&self, path: &str) -> Vec<Row> {
        let mut who = vec![(String::new(), "Pick a part or a place".to_string())];
        for part in &self.spec.parts {
            if !states(&part.does).is_empty() {
                who.push((part.id.clone(), part.title().to_string()));
            }
        }
        for place in &self.spec.places {
            let title = self.spec.title(&place.id);
            who.push((place.id.clone(), format!("Someone at {title}")));
        }
        let part = read(self.doc, &format!("{path}/part"));
        let mut is: Options = vec![(String::new(), "Pick a state".into())];
        match self.spec.part(&part) {
            Some(part) => is.extend(states(&part.does).into_iter().map(|s| (s.clone(), s))),
            None if !part.is_empty() => is.push(("here".into(), "here".into())),
            None => {}
        }
        vec![
            self.field(format!("{path}/part"), "What", Kind::Choice(who), ""),
            self.field(format!("{path}/is"), "Is", Kind::Choice(is), ""),
            self.field(format!("{path}/not"), "Not", Kind::Toggle, ""),
        ]
    }

    fn terms(&self, path: &str, add: &'static str) -> Vec<Row> {
        let count = self.doc.pointer(path).and_then(Value::as_array);
        let mut rows: Vec<Row> = (0..count.map_or(0, Vec::len))
            .map(|n| Row::Card(self.term(&format!("{path}/{n}")), Act::Cut(path.into(), n)))
            .collect();
        let empty = json!({"part": "", "is": ""});
        rows.push(Row::Do(add, Act::Push(path.into(), empty)));
        rows
    }

    /// What each input of a part gets, chosen from what can go there.
    fn feeds(&self, part: &Part) -> Vec<Row> {
        let mut rows = Vec::new();
        for port in ports(&part.does).into_iter().filter(|p| !p.output) {
            let mut options = vec![(String::new(), "Nothing".to_string())];
            for other in &self.spec.parts {
                for out in ports(&other.does) {
                    let itself = other.id == part.id && port.kind != PortType::Signal;
                    if out.output && out.kind == port.kind && !itself {
                        let value = format!("{}.{}", other.id, out.name);
                        options.push((value, format!("{}: {}", other.title(), put(&out.name))));
                    }
                }
            }
            let to = End::new(&part.id, &port.name);
            let mut has: Vec<(Option<String>, String)> = (self.spec.wires.iter())
                .filter(|w| w.to == to)
                .map(|w| {
                    (
                        Some(w.id.clone()),
                        format!("{}.{}", w.from.part, w.from.port),
                    )
                })
                .collect();
            if port.many || has.is_empty() {
                has.push((None, String::new()));
            }
            for (wire, value) in has {
                rows.push(Row::Feed {
                    label: takes(&port.name),
                    to: to.clone(),
                    wire,
                    value,
                    options: options.clone(),
                });
            }
        }
        rows
    }
}

/// An output in words.
fn put(port: &str) -> String {
    match port {
        "out" => "its answer".into(),
        "take" => "what is in it".into(),
        "to" => "what it moves".into(),
        "shaft" => "its shaft".into(),
        other => match other.strip_prefix("at:") {
            Some(stop) => format!("at {stop}"),
            None => other.into(),
        },
    }
}

/// An input in words.
fn takes(port: &str) -> String {
    match port {
        "allow" => "May go while",
        "drive" => "At its last stop while",
        "power" => "Uses up",
        "follow" => "Turned by",
        "in" => "Goes by",
        "set" => "On from",
        "reset" => "Off from",
        "run" => "Runs while",
        "from" => "Takes from",
        "fill" => "Filled by",
        other => {
            let stop = other.strip_prefix("go:").unwrap_or(other);
            return format!("Goes to {stop} on");
        }
    }
    .into()
}

/// Every row to show for what is picked.
pub(super) fn rows(
    doc: &Value,
    spec: &MachineSpec,
    actors: &[ActorInfo],
    group: Group,
    at: usize,
) -> Vec<Row> {
    let sheet = Sheet { doc, spec, actors };
    let own = |key: &str| format!("/{}/{at}/{key}", group.key());
    use Kind::{Number, Text, Toggle, Whole};
    let mut out = Vec::new();
    match group {
        Group::Machine => {
            out.push(sheet.field("/enabled".into(), "Runs", Toggle, ""));
            out.push(sheet.field("/saves".into(), "Kept in the save", Toggle, ""));
            out.push(sheet.field("/live_wires".into(), "Wires change in play", Toggle, ""));
            out.push(sheet.field("/who".into(), "Who may command it", Text, "Anyone"));
            out.push(sheet.place("/start".into(), "A player begins at", "Not said"));
            out.push(Row::Head("Getting through means".into()));
            out.extend(sheet.terms("/goal", "Add to the goal"));
            out.push(Row::Head("Checks and repairs always keep".into()));
            for (n, want) in spec.wants.iter().enumerate() {
                let path = format!("/wants/{n}");
                let rows = match want {
                    Want::NeverStuck => {
                        vec![Row::Head("Nobody can get stuck for good".into())]
                    }
                    Want::Needs { .. } => {
                        let parts = spec.parts.iter();
                        let options = parts.map(|p| (p.id.clone(), p.title().to_string()));
                        let kind = Kind::Choice(options.collect());
                        let path = format!("{path}/part");
                        vec![sheet.field(path, "Nobody gets by without", kind, "")]
                    }
                    Want::Before { .. } => {
                        let mut rows = vec![Row::Head("First".into())];
                        rows.extend(sheet.term(&format!("{path}/first")));
                        rows.push(Row::Head("And only then".into()));
                        rows.extend(sheet.term(&format!("{path}/then")));
                        rows
                    }
                    Want::AtLeast { .. } => {
                        vec![sheet.field(format!("{path}/steps"), "Steps at least", Whole, "")]
                    }
                    Want::Keep { steps } => {
                        vec![Row::Head(format!(
                            "One way through, {} steps long",
                            steps.len()
                        ))]
                    }
                };
                out.push(Row::Card(rows, Act::Cut("/wants".into(), n)));
            }
            let first = spec.parts.first().map_or("", |p| p.id.as_str());
            let term = json!({"part": "", "is": ""});
            for (label, want) in [
                ("Nobody gets stuck", json!({"want": "never_stuck"})),
                ("A part is needed", json!({"want": "needs", "part": first})),
                (
                    "One thing before another",
                    json!({"want": "before", "first": term, "then": term}),
                ),
                (
                    "It takes some steps",
                    json!({"want": "at_least", "steps": 3}),
                ),
            ] {
                out.push(Row::Do(label, Act::Push("/wants".into(), want)));
            }
        }
        Group::Parts => {
            let Some(part) = spec.parts.get(at) else {
                return out;
            };
            out.push(sheet.field(own("label"), "Name", Text, ""));
            let does = |key: &str| own(&format!("does/{key}"));
            if !matches!(part.does, Does::Logic(_) | Does::Flow(_)) {
                let none = match part.does {
                    Does::Store(_) => "Nowhere in the world",
                    _ => "Pick one",
                };
                out.push(sheet.actor(own("actor"), "Actor", none, false));
            }
            match &part.does {
                Does::Control(control) => {
                    out.push(sheet.choice(
                        does("press"),
                        "When worked",
                        &[
                            ("toggle", "On, then off"),
                            ("once", "On for good"),
                            ("pulse", "On for a while"),
                        ],
                    ));
                    if control.press == Press::Pulse {
                        out.push(sheet.field(does("seconds"), "Seconds on", Number, ""));
                    }
                    out.push(sheet.field(does("reach"), "Reach (m, 0 is any)", Number, ""));
                    out.push(sheet.field(does("who"), "Who may work it", Text, "Anyone"));
                    out.push(sheet.place(does("place"), "Worked from", "Not said"));
                }
                Does::Plate(_) => {
                    out.push(sheet.field(does("takes"), "What counts", Text, "Anything loose"));
                    out.push(sheet.field(does("count"), "How many", Whole, ""));
                    out.push(sheet.place(does("place"), "Reached from", "Not said"));
                }
                Does::Mover(mover) => {
                    out.push(sheet.choice(
                        does("drive/by"),
                        "Moved by",
                        &[
                            ("joint", "Its hinge or slider"),
                            ("slide", "Sliding along"),
                            ("turn", "Turning round"),
                            ("rail", "Running on a corridor"),
                        ],
                    ));
                    match &mover.drive {
                        Drive::Joint { .. } => {
                            let actor = actors
                                .iter()
                                .find(|a| a.id == part.actor || a.name == part.actor);
                            let mut options = vec![(String::new(), "Pick one".to_string())];
                            let joints = actor.into_iter().flat_map(|a| &a.joints);
                            options.extend(joints.map(|j| (j.clone(), j.clone())));
                            let kind = Kind::Choice(options);
                            out.push(sheet.field(does("drive/constraint"), "Constraint", kind, ""));
                        }
                        Drive::Slide { .. } | Drive::Turn { .. } => out.push(sheet.choice(
                            does("drive/axis"),
                            "Axis",
                            &[
                                ("1 0 0", "Across (x)"),
                                ("0 1 0", "Up (y)"),
                                ("0 0 1", "Through (z)"),
                            ],
                        )),
                        Drive::Rail { .. } => {
                            out.push(sheet.actor(
                                does("drive/corridor"),
                                "Corridor",
                                "Pick one",
                                true,
                            ));
                            out.push(sheet.field(
                                does("drive/up"),
                                "Above the lane (m)",
                                Number,
                                "0",
                            ));
                        }
                    }
                    let stops = mover.stops.iter().map(|s| (s.id.clone(), s.id.clone()));
                    let begins = Kind::Choice(stops.collect());
                    out.push(sheet.field(does("start"), "Begins at", begins, ""));
                    let turns = matches!(mover.drive, Drive::Turn { .. });
                    out.push(sheet.field(
                        does("speed"),
                        if turns { "Degrees a second" } else { "Speed" },
                        Number,
                        "",
                    ));
                    out.push(sheet.field(does("patience"), "Gives in after (s)", Number, ""));
                    out.push(sheet.choice(
                        does("stuck"),
                        "When held up",
                        &[
                            ("go_back", "Goes back"),
                            ("stop", "Stops until reset"),
                            ("let_go", "Lets go until reset"),
                        ],
                    ));
                    out.push(sheet.field(does("cost/amount"), "Uses up each go", Whole, ""));
                    out.push(Row::Head("Stops".into()));
                    for n in 0..mover.stops.len() {
                        let stop = |key: &str| does(&format!("stops/{n}/{key}"));
                        let rows = vec![
                            sheet.field(stop("id"), "Called", Text, ""),
                            sheet.field(stop("at"), "At", Number, ""),
                        ];
                        out.push(Row::Card(rows, Act::Cut(does("stops"), n)));
                    }
                    let last = mover.stops.last().map_or(0.0, |s| s.at);
                    let name = format!("stop {}", mover.stops.len() + 1);
                    let stop = json!({"id": name, "at": last + 1.0});
                    out.push(Row::Do("Add a stop", Act::Push(does("stops"), stop)));
                }
                Does::Logic(logic) => {
                    out.push(sheet.choice(
                        does("op"),
                        "On when",
                        &[
                            ("all", "All of them are"),
                            ("any", "Any of them is"),
                            ("not", "The other is off"),
                            ("latch", "Set, until reset"),
                            ("delay", "The other was a while"),
                            ("order", "They came in order"),
                        ],
                    ));
                    if logic.op == LogicOp::Delay {
                        out.push(sheet.field(does("seconds"), "Seconds", Number, ""));
                    }
                }
                Does::Light(_) => {
                    out.push(sheet.field(does("on"), "Color on", Text, "#7BD88F"));
                    out.push(sheet.field(does("off"), "Color off", Text, "#5B6470"));
                    out.push(sheet.field(does("unknown"), "Color unknown", Text, "#E5A33D"));
                }
                Does::Store(store) => {
                    out.push(sheet.field(does("resource"), "Holds", Text, "charge"));
                    out.push(sheet.field(does("endless"), "Never runs out", Toggle, ""));
                    if !store.endless {
                        out.push(sheet.field(does("amount"), "Begins with", Whole, ""));
                        out.push(sheet.field(does("capacity"), "Room for", Whole, ""));
                    }
                }
                Does::Flow(_) => {
                    out.push(sheet.field(does("amount"), "Moves at a time", Whole, ""));
                    out.push(sheet.field(does("seconds"), "Every (s)", Number, ""));
                }
            }
            out.push(sheet.field(own("tell"), "Broadcasts on change", Text, "Nothing"));
            let feeds = sheet.feeds(part);
            if !feeds.is_empty() {
                out.push(Row::Head("Wired to".into()));
                out.extend(feeds);
            }
            let fed: Vec<Row> = (spec.wires.iter().filter(|w| w.from.part == part.id))
                .filter_map(|wire| {
                    let at = spec.parts.iter().position(|p| p.id == wire.to.part)?;
                    let title = spec.parts[at].title();
                    let words = format!("{title}: {}", takes(&wire.to.port).to_lowercase());
                    Some(Row::Go(words, at))
                })
                .collect();
            if !fed.is_empty() {
                out.push(Row::Head("Goes on to".into()));
                out.extend(fed);
            }
        }
        Group::Wires => {
            let Some(wire) = spec.wires.get(at) else {
                return out;
            };
            if let Some(part) = spec.part(&wire.to.part) {
                let mine =
                    |row: &Row| matches!(row, Row::Feed { wire: Some(id), .. } if *id == wire.id);
                out.extend(sheet.feeds(part).into_iter().find(mine));
            }
            out.push(sheet.field(own("cut"), "Cut", Toggle, ""));
            if wire.to.port == "follow" {
                out.push(sheet.field(own("ratio"), "Turns for each turn", Number, "1"));
            }
        }
        Group::Rules => {
            out.push(sheet.field(own("label"), "Name", Text, ""));
            out.push(Row::Head("Never all at once".into()));
            out.extend(sheet.terms(&own("never"), "Add another"));
        }
        Group::Places => {
            out.push(sheet.field(own("label"), "Name", Text, ""));
            out.push(sheet.actor(own("actor"), "Marked by", "Pick one", false));
            let mut movers = vec![(String::new(), "Nothing".to_string())];
            for part in &spec.parts {
                if matches!(part.does, Does::Mover(_)) {
                    movers.push((part.id.clone(), part.title().to_string()));
                }
            }
            out.push(sheet.field(own("on"), "Goes along with", Kind::Choice(movers), ""));
        }
        Group::Ways => {
            out.push(sheet.place(own("from"), "From", "Pick one"));
            out.push(sheet.place(own("to"), "To", "Pick one"));
            out.push(sheet.field(own("both"), "Both ways", Toggle, ""));
            out.push(sheet.field(own("no_cargo"), "Too tight for crates", Toggle, ""));
            out.push(Row::Head("Open while".into()));
            out.extend(sheet.terms(&own("while"), "Add a condition"));
        }
        Group::Cargo => {
            out.push(sheet.field(own("label"), "Name", Text, ""));
            out.push(sheet.actor(own("actor"), "Actor", "Pick one", false));
            out.push(sheet.place(own("place"), "Begins at", "Not said"));
            out.push(sheet.field(own("counts_as"), "Counts as", Text, "Its actor's name"));
        }
    }
    out
}

/// Every field in some rows, the ones in cards too.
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

#[cfg(test)]
mod tests {
    use super::*;

    fn gate() -> Value {
        let mut spec = MachineSpec::default();
        let mover = Mover {
            stops: ["closed", "open"]
                .map(|id| Stop {
                    id: id.into(),
                    at: 0.0,
                })
                .to_vec(),
            start: "closed".into(),
            ..Mover::default()
        };
        spec.parts = vec![
            Part::new("lever", "Lever", "a", Does::Control(Control::default())),
            Part::new("gate", "Gate", "b", Does::Mover(Box::new(mover))),
            Part::new(
                "not",
                "",
                "",
                Does::Logic(Logic {
                    op: LogicOp::Not,
                    ..Logic::default()
                }),
            ),
        ];
        spec.places = vec![Place {
            id: "hall".into(),
            ..Place::default()
        }];
        spec.start = "hall".into();
        spec.wire(("lever", "on"), ("gate", "drive"));
        open(&spec)
    }

    fn all(doc: &Value) -> Vec<(Group, usize, Vec<Row>)> {
        let spec = parse(doc).unwrap();
        let picks = [Group::Machine].into_iter().chain(Group::LISTS);
        picks
            .flat_map(|g| (0..count(&spec, g)).map(move |at| (g, at)))
            .map(|(g, at)| (g, at, rows(doc, &spec, &[], g, at)))
            .collect()
    }

    #[test]
    fn every_field_writes_back_what_it_reads() {
        let doc = gate();
        let mut seen = 0;
        for (group, at, rows) in all(&doc) {
            for field in fields(&rows) {
                let mut next = doc.clone();
                let done = write(&mut next, field, &field.value);
                done.unwrap_or_else(|e| panic!("{group:?} {at} {}: {e}", field.path));
                let (was, is) = (parse(&doc).unwrap(), parse(&next).unwrap());
                assert_eq!(was, is, "{} changed by itself", field.path);
                seen += 1;
            }
        }
        assert!(seen > 25, "{seen}");
    }

    #[test]
    fn a_wrong_number_is_refused_in_words() {
        let mut doc = gate();
        let spec = parse(&doc).unwrap();
        let rows = rows(&doc, &spec, &[], Group::Parts, 1);
        let speed = fields(&rows)
            .into_iter()
            .find(|f| f.label == "Speed")
            .unwrap()
            .clone();
        let why = write(&mut doc, &speed, "fast").unwrap_err();
        assert!(why.contains("Speed") && why.contains("1.5"), "{why}");
        write(&mut doc, &speed, "2.5").unwrap();
        let spec = parse(&doc).unwrap();
        assert!(matches!(&spec.parts[1].does, Does::Mover(m) if m.speed == 2.5));
    }

    #[test]
    fn inputs_are_only_offered_what_goes_in_them() {
        let doc = gate();
        let spec = parse(&doc).unwrap();
        let rows = rows(&doc, &spec, &[], Group::Parts, 1);
        let offered = |port: &str| -> Vec<String> {
            let row = rows.iter().find_map(|row| match row {
                Row::Feed { to, options, .. } if to.port == port => Some(options.clone()),
                _ => None,
            });
            row.unwrap().into_iter().map(|(value, _)| value).collect()
        };
        assert!(offered("drive").contains(&"lever.on".to_string()));
        assert!(offered("drive").contains(&"not.out".to_string()));
        // Only its own shaft is there, and it can't turn itself.
        assert_eq!(offered("follow"), vec![String::new()]);
    }

    #[test]
    fn a_part_says_what_it_goes_on_to() {
        let doc = gate();
        let spec = parse(&doc).unwrap();
        let from = &spec.wires[0].from.part;
        let at = spec.parts.iter().position(|p| p.id == *from).unwrap();
        let to = spec
            .parts
            .iter()
            .position(|p| p.id == spec.wires[0].to.part);
        let rows = rows(&doc, &spec, &[], Group::Parts, at);
        let mut goes = rows.iter().filter_map(|row| match row {
            Row::Go(_, at) => Some(*at),
            _ => None,
        });
        assert_eq!(goes.next(), to);
    }

    #[test]
    fn a_wire_is_swapped_taken_out_and_never_a_circle() {
        let mut doc = gate();
        let drive = End::new("gate", "drive");
        let id = parse(&doc).unwrap().wires[0].id.clone();
        feed(&mut doc, &drive, Some(&id), "not.out").unwrap();
        let wires = parse(&doc).unwrap().wires;
        assert_eq!((wires.len(), wires[0].from.part.as_str()), (1, "not"));
        let same = doc.clone();
        let why = feed(&mut doc, &End::new("not", "in"), None, "not.out").unwrap_err();
        assert!(why.contains("circle"), "{why}");
        assert_eq!(doc, same);
        feed(&mut doc, &drive, Some(&id), "").unwrap();
        assert!(parse(&doc).unwrap().wires.is_empty());
    }

    #[test]
    fn what_goes_takes_what_speaks_of_it_along() {
        let mut doc = gate();
        remove(&mut doc, Group::Parts, 0).unwrap();
        remove(&mut doc, Group::Places, 0).unwrap();
        let spec = parse(&doc).unwrap();
        assert!(spec.wires.is_empty() && spec.start.is_empty());
    }

    #[test]
    fn another_way_of_moving_brings_its_own_settings() {
        let mut doc = gate();
        let spec = parse(&doc).unwrap();
        let rows = rows(&doc, &spec, &[], Group::Parts, 1);
        let by = fields(&rows)
            .into_iter()
            .find(|f| f.path.ends_with("/by"))
            .unwrap()
            .clone();
        write(&mut doc, &by, "joint").unwrap();
        let spec = parse(&doc).unwrap();
        assert!(
            matches!(&spec.parts[1].does, Does::Mover(m) if matches!(m.drive, Drive::Joint { .. }))
        );
    }
}
