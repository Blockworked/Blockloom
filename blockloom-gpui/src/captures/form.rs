//! What of a capture's document can be changed by hand, as rows of fields,
//! and the changes they make. Nothing here draws.
use serde_json::{Value, json};

pub(super) type Options = Vec<(String, String)>;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Kind {
    Text,
    Number,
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
    pub empty: String,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Row {
    Head(String),
    Say(String),
    Warn(String),
    Field(Field),
    /// Several numbers side by side.
    Numbers(&'static str, Vec<Field>),
    /// A button that lays a change over the document.
    Do(&'static str, Value),
}

/// What is picked: the capture itself, or one thing in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Pick {
    Whole,
    Shot(String),
    Mark(String),
    Piece(String),
}

pub(super) fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_string()
}

pub(super) fn number(value: &Value) -> String {
    let Some(n) = value.as_f64() else {
        return String::new();
    };
    // To a tenth of a millimetre, without a tail of noughts.
    let said = format!("{n:.4}");
    let said = said.trim_end_matches('0').trim_end_matches('.');
    if said.parse() == Ok(0.0) && n != 0.0 {
        return n.to_string();
    }
    if said == "-0" { "0" } else { said }.to_string()
}

fn read(doc: &Value, path: &str) -> String {
    match doc.pointer(path) {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Bool(on)) => on.to_string(),
        Some(value) => number(value),
        None => String::new(),
    }
}

fn pairs(list: &[(&str, &str)]) -> Options {
    list.iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect()
}

fn field(doc: &Value, path: String, label: &'static str, kind: Kind, empty: &str) -> Field {
    let mut value = read(doc, &path);
    if value.is_empty() {
        value = match &kind {
            Kind::Toggle => "false".into(),
            Kind::Choice(options) => options.first().map(|o| o.0.clone()).unwrap_or_default(),
            _ => value,
        };
    }
    let empty = empty.into();
    Field {
        path,
        label,
        kind,
        value,
        empty,
    }
}

fn numbers(doc: &Value, path: &str, label: &'static str, names: &[&'static str]) -> Row {
    let one = |(n, name): (usize, &&'static str)| {
        let mut one = field(doc, format!("{path}/{n}"), name, Kind::Number, "0");
        if one.value.is_empty() {
            one.value = "0".into();
        }
        one
    };
    Row::Numbers(label, names.iter().enumerate().map(one).collect())
}

/// Where a list has the thing with this id.
pub(super) fn at(doc: &Value, list: &str, id: &str) -> Option<usize> {
    doc[list].as_array()?.iter().position(|v| v["id"] == id)
}

/// The change that writes what was typed at a field's place. A list is
/// always written whole.
pub(super) fn write(doc: &Value, field: &Field, raw: &str) -> Result<Value, String> {
    let raw = raw.trim();
    let value = match field.kind {
        _ if raw.is_empty() => Value::Null,
        Kind::Text | Kind::Choice(_) => json!(raw),
        Kind::Toggle => json!(raw == "true"),
        Kind::Number => {
            let n: Option<f64> = raw.replace(',', ".").parse().ok();
            let n = n.filter(|n: &f64| n.is_finite());
            json!(n.ok_or_else(|| format!("{}: write a number, such as 1.5", field.label))?)
        }
    };
    let keys: Vec<&str> = field.path.split('/').skip(1).collect();
    Ok(lay(doc, &keys, value))
}

fn lay(doc: &Value, keys: &[&str], value: Value) -> Value {
    let Some((key, rest)) = keys.split_first() else {
        return value;
    };
    let list = rest.first().is_some_and(|k| k.parse::<usize>().is_ok());
    if !list {
        return json!({*key: lay(&doc[*key], rest, value)});
    }
    let mut whole = match &doc[*key] {
        Value::Array(all) => all.clone(),
        // One that is only written down when it isn't nothing.
        _ => vec![json!(0.0); 3],
    };
    if let Some(one) = rest[0].parse().ok().and_then(|n: usize| whole.get_mut(n)) {
        put(one, &rest[1..], value);
    }
    json!({*key: whole})
}

fn put(over: &mut Value, keys: &[&str], value: Value) {
    let Some((key, rest)) = keys.split_first() else {
        *over = if value.is_null() { json!(0.0) } else { value };
        return;
    };
    let next = match over {
        Value::Array(all) => key.parse().ok().and_then(|n: usize| all.get_mut(n)),
        Value::Object(all) if rest.is_empty() && value.is_null() => {
            all.remove(*key);
            None
        }
        Value::Object(all) => Some(all.entry(key.to_string()).or_insert(Value::Null)),
        _ => None,
    };
    if let Some(next) = next {
        put(next, rest, value);
    }
}

/// A change that takes the thing with this id out of a list.
fn without(doc: &Value, list: &str, id: &str) -> Value {
    let all = doc[list].as_array().into_iter().flatten();
    let left: Vec<&Value> = all.filter(|v| v["id"] != id).collect();
    json!({list: left})
}

/// A change that adds one to a list.
pub(super) fn with(doc: &Value, list: &str, one: Value) -> Value {
    let mut all = doc[list].as_array().cloned().unwrap_or_default();
    all.push(one);
    json!({list: all})
}

/// An id nothing in the document has.
pub(super) fn fresh(doc: &Value, word: &str) -> String {
    let lists = ["shots", "marks", "lenses", "scans", "rulers", "added"];
    let taken = |id: &str| {
        lists.iter().any(|list| at(doc, list, id).is_some()) || !doc["known"][id].is_null()
    };
    let all = (1..).map(|n| format!("{word}-{n}"));
    all.into_iter().find(|id| !taken(id)).unwrap_or_default()
}

pub(super) const BASES: &[(&str, &str)] = &[
    ("Unsaid", "Nobody said yet"),
    ("Own", "I made it, and may use the place"),
    ("Allowed", "Somebody allowed me to"),
    ("Synthetic", "It is made up, no real place"),
];

const ROLES: &[(&str, &str)] = &[
    ("Unsaid", "Not said"),
    ("Building", "Floor, wall or ceiling"),
    ("Fixture", "Stays where it is"),
    ("Loose", "Can be pushed or carried"),
    ("Land", "Open land"),
];

const FORMS: &[(&str, &str)] = &[
    ("", "As worked out"),
    ("AsSeen", "Only what was seen"),
    ("Slab", "Flat, with straight edges"),
    ("Box", "A box"),
    ("Post", "A post"),
];

const SOLIDS: &[(&str, &str)] = &[
    ("Shape", "What suits its shape"),
    ("Surface", "Its own surface"),
    ("Hull", "A tight wrap around it"),
    ("None", "Nothing, one walks through"),
];

/// The rows for the capture as a whole.
pub(super) fn whole(read: &Value, report: &Value) -> Vec<Row> {
    let doc = &read["document"];
    let said = &read["calibration"];
    let one = |path: &str, label, kind, empty: &str| {
        Row::Field(field(doc, path.into(), label, kind, empty))
    };
    let mut rows = vec![
        one("/name", "Name", Kind::Text, "Capture"),
        one("/leave/basis", "Whose is it", Kind::Choice(pairs(BASES)), ""),
        one("/leave/note", "By whose leave", Kind::Text, "Who allowed it, and for what"),
        one("/leave/share", "May be in shared games", Kind::Toggle, ""),
        Row::Say("Photos, depth maps and scans stay in references, which no game ever carries. Only what you adopt does, and only with this ticked.".into()),
        Row::Head("How big, and which way up".into()),
        one(
            "/size_from",
            "Size comes from",
            Kind::Choice(pairs(&[
                ("Rulers", "Lengths I measured"),
                ("Author", "The files, I trust them"),
            ])),
            "",
        ),
    ];
    for claim in ["size", "up"] {
        let why = text(&said[claim]["why"]);
        if !why.is_empty() {
            rows.push(match said[claim]["holds"] == true {
                true => Row::Say(why),
                false => Row::Warn(why),
            });
        }
    }
    if doc["level"]["from"] != "Marks" {
        rows.push(Row::Say("The files say which way is up. Tick On level ground at three marks or more to go by those.".into()));
    } else {
        let given = json!({"level": {"from": "Given", "up": [0.0, 1.0, 0.0], "marks": null}});
        rows.push(Row::Do("Let the files say which way is up", given));
    }
    rows.push(one("/heading", "Turned by, degrees", Kind::Number, "0"));
    rows.push(Row::Head("How it is worked out".into()));
    rows.push(one("/cell", "Detail, metres", Kind::Number, "0.03"));
    rows.push(one("/land", "Open land", Kind::Toggle, ""));
    rows.push(one("/stereo", "Depth from photos alone", Kind::Toggle, ""));
    if doc["region"].is_object() {
        rows.push(numbers(doc, "/region/lo", "Only from", &["x", "y", "z"]));
        rows.push(numbers(doc, "/region/hi", "Only up to", &["x", "y", "z"]));
        rows.push(Row::Do("Work on all of it", json!({"region": null})));
    } else if report["region"].is_object() {
        rows.push(Row::Do(
            "Work on a part only",
            json!({"region": report["region"]}),
        ));
    }
    for waiting in said["waiting"].as_array().into_iter().flatten() {
        rows.push(Row::Warn(format!(
            "{} has no place yet: bring in a camera list that has it, or give it a pose",
            text(waiting)
        )));
    }
    for gone in read["missing"].as_array().into_iter().flatten() {
        rows.push(Row::Warn(format!("{} is gone: put it back", text(gone))));
    }
    rows
}

pub(super) fn shot(read: &Value, id: &str) -> Vec<Row> {
    let doc = &read["document"];
    let Some(n) = at(doc, "shots", id) else {
        return vec![];
    };
    let one =
        |path: String, label, kind, empty: &str| Row::Field(field(doc, path, label, kind, empty));
    let mut rows = vec![
        one(
            format!("/shots/{n}/held"),
            "Keep it to check with",
            Kind::Toggle,
            "",
        ),
        one(format!("/shots/{n}/off"), "Leave it out", Kind::Toggle, ""),
        one(
            format!("/shots/{n}/pass"),
            "Taken in one go with",
            Kind::Text,
            "A name for that walk",
        ),
    ];
    let own = &doc["shots"][n];
    if own["pose"].is_null() {
        rows.push(Row::Warn(
            "Nothing says where it was taken from, so it isn't used yet.".into(),
        ));
    }
    if own["depth"].is_object() {
        rows.push(Row::Head("Its depth map".into()));
        for (key, label) in [
            ("step", "Metres in one step"),
            ("off", "Off by, a metre away"),
            ("far", "Trusted up to, metres"),
        ] {
            rows.push(one(
                format!("/shots/{n}/depth/{key}"),
                label,
                Kind::Number,
                "0",
            ));
        }
        let kinds = [
            ("Ahead", "Along the camera's way"),
            ("Range", "Straight to the spot"),
        ];
        rows.push(one(
            format!("/shots/{n}/depth/kind"),
            "It is measured",
            Kind::Choice(pairs(&kinds)),
            "",
        ));
    }
    if let Some(n) = at(doc, "lenses", own["lens"].as_str().unwrap_or_default()) {
        rows.push(Row::Head("Its lens, shared with others like it".into()));
        rows.push(numbers(
            doc,
            &format!("/lenses/{n}/focal"),
            "Focal length, pixels",
            &["across", "down"],
        ));
        rows.push(numbers(
            doc,
            &format!("/lenses/{n}/centre"),
            "Middle, pixels",
            &["across", "down"],
        ));
        if doc["lenses"][n]["bend"].is_array() {
            rows.push(numbers(
                doc,
                &format!("/lenses/{n}/bend"),
                "Bends lines by",
                &["k1", "k2", "p1", "p2", "k3"],
            ));
        }
    }
    rows
}

pub(super) fn mark(read: &Value, id: &str) -> Vec<Row> {
    let doc = &read["document"];
    let Some(n) = at(doc, "marks", id) else {
        return vec![];
    };
    let mut rows = vec![Row::Field(field(
        doc,
        format!("/marks/{n}/name"),
        "Name",
        Kind::Text,
        id,
    ))];
    let level = &doc["level"]["marks"];
    let on = level
        .as_array()
        .is_some_and(|all| all.iter().any(|m| m == id));
    let mut ground: Vec<Value> = level.as_array().cloned().unwrap_or_default();
    match on {
        true => ground.retain(|m| m != id),
        false => ground.push(json!(id)),
    }
    let next = json!({"level": {"from": "Marks", "marks": ground, "up": null}});
    rows.push(Row::Do(
        if on {
            "Not on level ground"
        } else {
            "On level ground"
        },
        next,
    ));
    let seen = doc["marks"][n]["seen"].as_array().map_or(0, Vec::len);
    rows.push(Row::Say(format!(
        "Seen in {seen} {}. Pick a photo and click it there to add one or to move it.",
        if seen == 1 { "shot" } else { "shots" }
    )));
    let mut said = read["calibration"]["marks"]
        .as_array()
        .into_iter()
        .flatten();
    if let Some(said) = said.find(|m| m["id"] == id) {
        let off = said["off"].as_f64().unwrap_or_default() * 1000.0;
        rows.push(Row::Say(format!("Its place is known to {off:.0} mm.")));
        for astray in said["astray"].as_array().into_iter().flatten() {
            rows.push(Row::Warn(format!(
                "In {} it isn't where the others say",
                text(astray)
            )));
        }
    }
    let marks = doc["marks"].as_array().into_iter().flatten();
    let marks: Options = marks
        .map(|m| (text(&m["id"]), title(&m["name"], &m["id"])))
        .collect();
    let others: Options = marks.into_iter().filter(|(m, _)| m != id).collect();
    let said = read["calibration"]["rulers"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    for (r, ruler) in doc["rulers"].as_array().into_iter().flatten().enumerate() {
        if ruler["from"] != id && ruler["to"] != id {
            continue;
        }
        let one = |key: &str, label, kind| {
            Row::Field(field(doc, format!("/rulers/{r}/{key}"), label, kind, ""))
        };
        rows.push(Row::Head("Measured".into()));
        // The end that isn't this mark.
        let end = if ruler["from"] == id { "to" } else { "from" };
        rows.push(one(end, "To", Kind::Choice(others.clone())));
        rows.push(one("metres", "Metres", Kind::Number));
        rows.push(one("off", "Off by at most", Kind::Number));
        rows.push(one("check", "Only to check with", Kind::Toggle));
        if let Some(said) = said.iter().find(|s| s["id"] == ruler["id"]) {
            let line = format!("The capture says {} m", number(&said["measured"]));
            rows.push(if said["fits"] == true {
                Row::Say(line)
            } else {
                Row::Warn(line)
            });
        }
        rows.push(Row::Do(
            "Take this length away",
            without(doc, "rulers", &text(&ruler["id"])),
        ));
    }
    if let Some((other, _)) = others.first() {
        let ruler = json!({"id": fresh(doc, "ruler"), "from": id, "to": other, "metres": 1.0});
        rows.push(Row::Do(
            "Add a length I measured",
            with(doc, "rulers", ruler),
        ));
    }
    let mut gone = without(doc, "marks", id);
    let rulers = doc["rulers"].as_array().into_iter().flatten();
    let rulers: Vec<&Value> = rulers
        .filter(|r| r["from"] != id && r["to"] != id)
        .collect();
    gone["rulers"] = json!(rulers);
    if on {
        gone["level"] = match ground.is_empty() {
            true => json!({"from": "Given", "up": [0.0, 1.0, 0.0], "marks": null}),
            false => json!({"from": "Marks", "marks": ground}),
        };
    }
    rows.push(Row::Do("Take this mark away", gone));
    rows
}

pub(super) fn title(name: &Value, id: &Value) -> String {
    match name.as_str() {
        Some(name) if !name.is_empty() => name.into(),
        _ => text(id),
    }
}

/// What a piece rests on, in a line.
pub(super) fn rests(piece: &Value) -> String {
    let share = |key: &str| piece[key].as_f64().unwrap_or_default();
    let (seen, word) = (share("seen"), share("word"));
    let mut out = format!("{seen:.2} square metres seen");
    if word > 0.005 {
        out += &format!(", {word:.2} added without being seen");
    }
    let spread = share("spread") * 1000.0;
    if spread >= 1.0 {
        out += &format!(", off by {spread:.0} mm");
    }
    out
}

pub(super) fn piece(read: &Value, report: &Value, id: &str) -> Vec<Row> {
    let doc = &read["document"];
    let all = report["pieces"].as_array().cloned().unwrap_or_default();
    let Some(own) = all.iter().find(|p| p["id"] == id) else {
        return vec![];
    };
    let one = |key: &str, label, kind, empty: &str| {
        Row::Field(field(
            doc,
            format!("/decisions/{id}/{key}"),
            label,
            kind,
            empty,
        ))
    };
    let mut rows = vec![];
    if let Some(like) = own["unsure"].as_array() {
        let like: Vec<String> = like.iter().map(text).collect();
        rows.push(Row::Warn(format!(
            "It could be {} of before.",
            like.join(" or ")
        )));
    }
    rows.push(Row::Say(rests(own)));
    rows.extend(
        own["notes"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|n| Row::Say(text(n))),
    );
    if let Some(n) = at(doc, "added", id) {
        rows.push(Row::Field(field(
            doc,
            format!("/added/{n}/name"),
            "Name",
            Kind::Text,
            id,
        )));
        rows.push(numbers(
            doc,
            &format!("/added/{n}/at"),
            "Middle",
            &["x", "y", "z"],
        ));
        rows.push(numbers(
            doc,
            &format!("/added/{n}/size"),
            "Size",
            &["x", "y", "z"],
        ));
        let one = |key: &str, label, kind, empty: &str| {
            Row::Field(field(doc, format!("/added/{n}/{key}"), label, kind, empty))
        };
        rows.push(one("turn", "Turned by, degrees", Kind::Number, "0"));
        rows.push(one("role", "It is", Kind::Choice(pairs(ROLES)), ""));
        rows.push(one(
            "solid",
            "Stops a body by",
            Kind::Choice(pairs(SOLIDS)),
            "",
        ));
        rows.push(one("color", "Color", Kind::Text, "#b8b2a6"));
        rows.push(Row::Do("Take it away", without(doc, "added", id)));
        return rows;
    }
    rows.push(one(
        "name",
        "Name",
        Kind::Text,
        own["name"].as_str().unwrap_or_default(),
    ));
    let guessed = &own["role"];
    let mut roles = pairs(ROLES);
    if doc["decisions"][id]["role"].is_null() {
        // What its shape says, until somebody says otherwise.
        let guess = roles.iter().find(|r| *guessed == r.0.as_str());
        roles[0].1 = guess.map_or("Not said".into(), |g| format!("{} (a guess)", g.1));
    }
    rows.push(one("role", "It is", Kind::Choice(roles), ""));
    rows.push(one("form", "Its shape is", Kind::Choice(pairs(FORMS)), ""));
    rows.push(one(
        "solid",
        "Stops a body by",
        Kind::Choice(pairs(SOLIDS)),
        "",
    ));
    rows.push(one("skip", "Leave it out", Kind::Toggle, ""));
    rows.push(one("fill", "Close what nobody saw", Kind::Toggle, ""));
    if *guessed == "Loose" {
        rows.push(Row::Head("What a player does with it".into()));
        rows.push(one(
            "mass",
            "Weighs, kilograms",
            Kind::Number,
            "By its size",
        ));
        rows.push(one("grab", "Can be picked up", Kind::Toggle, ""));
    }
    rows.push(Row::Head("Put right by hand, metres".into()));
    let axes = ["x", "y", "z"];
    rows.push(numbers(
        doc,
        &format!("/decisions/{id}/shift"),
        "Moved by",
        &axes,
    ));
    rows.push(numbers(
        doc,
        &format!("/decisions/{id}/grow"),
        "Bigger by",
        &axes,
    ));
    let mut into = vec![(String::new(), "On its own".to_string())];
    into.extend(
        all.iter()
            .filter(|p| {
                p["id"] != id && at(doc, "added", p["id"].as_str().unwrap_or_default()).is_none()
            })
            .map(|p| (text(&p["id"]), title(&p["name"], &p["id"]))),
    );
    rows.push(one("into", "Is part of", Kind::Choice(into), ""));
    for (other, said) in doc["decisions"].as_object().into_iter().flatten() {
        if said["into"] == id {
            rows.push(Row::Say(format!(
                "{} is part of it.",
                title(&said["name"], &json!(other))
            )));
            rows.push(Row::Do(
                "Take that out again",
                json!({"decisions": {other: {"into": null}}}),
            ));
        }
    }
    rows.push(Row::Head("Its surface".into()));
    rows.push(one(
        "paint",
        "One plain color",
        Kind::Text,
        "#rrggbb, or empty for the photos",
    ));
    rows.push(one("rough", "Rough, 0 to 1", Kind::Number, "0.85"));
    rows.push(one("metal", "Metal, 0 to 1", Kind::Number, "0"));
    for (n, hole) in own["openings"].as_array().into_iter().flatten().enumerate() {
        let size = [0, 1].map(|a| hole["clear"][a].as_f64().unwrap_or_default());
        rows.push(Row::Head(format!("Opening {}", n + 1)));
        rows.push(Row::Say(format!(
            "{:.2} by {:.2} m clear{}{}",
            size[0],
            size[1],
            if hole["toFloor"] == true {
                ", down to the floor"
            } else {
                ""
            },
            if hole["authored"] == true {
                ", by your word"
            } else {
                ""
            },
        )));
    }
    for (n, added) in doc["added"].as_array().into_iter().flatten().enumerate() {
        if added["shape"] == "Opening" && added["piece"] == id {
            rows.push(Row::Head("An opening you cut".into()));
            let ends = ["along", "up"];
            rows.push(numbers(
                doc,
                &format!("/added/{n}/at"),
                "Its lowest corner",
                &ends,
            ));
            rows.push(numbers(doc, &format!("/added/{n}/size"), "Its size", &ends));
            rows.push(Row::Do(
                "Close it again",
                without(doc, "added", &text(&added["id"])),
            ));
        }
    }
    rows
}

pub(super) fn rows(read: &Value, report: &Value, pick: &Pick) -> Vec<Row> {
    match pick {
        Pick::Whole => whole(read, report),
        Pick::Shot(id) => shot(read, id),
        Pick::Mark(id) => mark(read, id),
        Pick::Piece(id) => piece(read, report, id),
    }
}

pub(super) fn fields(rows: &[Row]) -> impl Iterator<Item = &Field> {
    rows.iter().flat_map(|row| match row {
        Row::Field(field) => std::slice::from_ref(field),
        Row::Numbers(_, fields) => fields,
        _ => &[],
    })
}

/// The change that says a mark is here in a shot: a new mark, or the picked
/// one added to this shot or moved in it.
pub(super) fn click(doc: &Value, pick: &Pick, shot: &str, px: [f64; 2]) -> (String, Value) {
    let px = px.map(|v| (v * 10.0).round() / 10.0);
    if let Pick::Mark(id) = pick
        && let Some(n) = at(doc, "marks", id)
    {
        let mut marks = doc["marks"].clone();
        let mut seen: Vec<Value> = marks[n]["seen"].as_array().cloned().unwrap_or_default();
        seen.retain(|s| s[0] != shot);
        seen.push(json!([shot, px]));
        marks[n]["seen"] = json!(seen);
        return (id.clone(), json!({"marks": marks}));
    }
    let id = fresh(doc, "mark");
    let one = json!({"id": id, "name": "", "seen": [[shot, px]]});
    (id, with(doc, "marks", one))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read() -> Value {
        json!({
            "document": {
                "name": "Yard",
                "leave": {"basis": "Own", "note": "", "share": false},
                "lenses": [{"id": "l", "size": [64, 48], "focal": [50.0, 50.0], "centre": [32.0, 24.0]}],
                "shots": [{"id": "s", "lens": "l", "held": false, "off": false, "pass": "", "pose": null,
                    "depth": {"file": "depth/s.png", "sha256": "", "step": 0.001, "kind": "Ahead", "off": 0.004, "far": 0.0}}],
                "marks": [{"id": "a", "name": "", "seen": [["s", [1.0, 2.0]]]}, {"id": "b", "name": "Post", "seen": []}],
                "rulers": [{"id": "r", "from": "a", "to": "b", "metres": 1.0, "off": 0.003, "check": false}],
                "level": {"from": "Given", "up": [0.0, 1.0, 0.0]},
                "decisions": {"crate": {"role": "Loose", "into": null}, "lid": {"into": "crate"}},
                "added": [
                    {"id": "box-1", "shape": "Box", "at": [0.0, 1.0, 0.0], "size": [1.0, 1.0, 1.0]},
                    {"id": "cut-1", "shape": "Opening", "piece": "wall", "at": [0.5, 0.0], "size": [0.9, 2.0]},
                ],
                "region": {"lo": [0.0, 0.0, 0.0], "hi": [1.0, 1.0, 1.0]},
                "cell": 0.03, "heading": 0.0,
            },
            "calibration": {"size": {"why": "No ruler", "holds": false}, "waiting": ["s"]},
        })
    }

    fn report() -> Value {
        json!({"pieces": [
            {"id": "crate", "name": "Crate", "role": "Loose", "seen": 1.5, "word": 0.0, "notes": []},
            {"id": "wall", "name": "Wall", "role": "Building", "seen": 9.0, "word": 0.5, "notes": ["n"],
                "openings": [{"clear": [0.9, 2.0], "toFloor": true, "authored": true}]},
            {"id": "box-1", "name": "Box", "role": "Fixture", "seen": 0.0, "word": 6.0, "notes": []},
        ]})
    }

    /// Lays a change over a document as the editor does.
    fn over(doc: &mut Value, change: &Value) {
        match (doc, change) {
            (Value::Object(doc), Value::Object(change)) => {
                for (key, value) in change {
                    match value.is_null() {
                        true => drop(doc.remove(key)),
                        false => over(doc.entry(key.clone()).or_insert(Value::Null), value),
                    }
                }
            }
            (doc, change) => *doc = change.clone(),
        }
    }

    #[test]
    fn every_field_writes_what_it_reads() {
        let (read, report) = (read(), report());
        let picks = [
            Pick::Whole,
            Pick::Shot("s".into()),
            Pick::Mark("a".into()),
            Pick::Piece("crate".into()),
            Pick::Piece("wall".into()),
            Pick::Piece("box-1".into()),
        ];
        let mut count = 0;
        for pick in &picks {
            let all = rows(&read, &report, pick);
            for field in fields(&all) {
                let raw = match &field.kind {
                    Kind::Text => "something".to_string(),
                    Kind::Number => "2.5".into(),
                    Kind::Toggle => (field.value != "true").to_string(),
                    Kind::Choice(options) => options.last().unwrap().0.clone(),
                };
                let mut next = read.clone();
                over(
                    &mut next["document"],
                    &write(&read["document"], field, &raw).unwrap(),
                );
                let again = rows(&next, &report, pick);
                let again = fields(&again).find(|f| f.path == field.path);
                assert_eq!(again.map(|f| f.value.clone()), Some(raw), "{}", field.path);
                count += 1;
            }
        }
        assert!(count > 50, "{count}");
    }

    #[test]
    fn a_list_is_written_whole_and_a_wrong_number_is_refused_in_words() {
        let read = read();
        let doc = &read["document"];
        let all = shot(&read, "s");
        let step = fields(&all).find(|f| f.path.ends_with("step")).unwrap();
        let change = write(doc, step, "0,002").unwrap();
        assert_eq!(change["shots"][0]["depth"]["step"], 0.002);
        assert_eq!(change["shots"][0]["depth"]["file"], "depth/s.png");
        assert!(
            write(doc, step, "two")
                .unwrap_err()
                .contains("write a number")
        );
        let all = piece(&read, &report(), "crate");
        let up = fields(&all)
            .find(|f| f.path == "/decisions/crate/shift/1")
            .unwrap();
        let change = write(doc, up, "0.1").unwrap();
        assert_eq!(
            change,
            json!({"decisions": {"crate": {"shift": [0.0, 0.1, 0.0]}}})
        );
    }

    #[test]
    fn clicks_make_marks_and_a_mark_goes_with_its_lengths() {
        let mut read = read();
        let (id, change) = click(&read["document"], &Pick::Whole, "s", [3.04, 4.0]);
        over(&mut read["document"], &change);
        assert_eq!(
            (id.as_str(), &read["document"]["marks"][2]["seen"]),
            ("mark-1", &json!([["s", [3.0, 4.0]]]))
        );
        let (_, change) = click(&read["document"], &Pick::Mark("a".into()), "s", [9.0, 9.0]);
        over(&mut read["document"], &change);
        assert_eq!(
            read["document"]["marks"][0]["seen"],
            json!([["s", [9.0, 9.0]]])
        );
        let rows = mark(&read, "a");
        let gone = rows.iter().find_map(|r| match r {
            Row::Do("Take this mark away", change) => Some(change.clone()),
            _ => None,
        });
        over(&mut read["document"], &gone.unwrap());
        assert_eq!(read["document"]["rulers"], json!([]));
        assert_eq!(read["document"]["marks"].as_array().unwrap().len(), 2);
    }
}
