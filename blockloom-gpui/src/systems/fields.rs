//! What can be set about a star system, by where it is in its document. The
//! panel draws these, and the same paths go to `change_star_system`.

use crate::planets::fields as shared;
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Kind {
    Text,
    /// A number and what it counts, shown times `scale`.
    Number {
        unit: &'static str,
        scale: f64,
    },
    Color,
    Flag,
    Choice(&'static [(&'static str, &'static str)]),
    /// A whole part that is there or not, and begins with its usual numbers.
    Part,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Field {
    pub at: &'static str,
    pub label: &'static str,
    pub kind: Kind,
}

const fn field(at: &'static str, label: &'static str, kind: Kind) -> Field {
    Field { at, label, kind }
}

const fn number(at: &'static str, label: &'static str, unit: &'static str) -> Field {
    field(at, label, Kind::Number { unit, scale: 1.0 })
}

const fn share(at: &'static str, label: &'static str) -> Field {
    let kind = Kind::Number {
        unit: "%",
        scale: 100.0,
    };
    field(at, label, kind)
}

pub(super) const SYSTEM: &[Field] = &[
    field("name", "Name", Kind::Text),
    number("speed", "Speed, times play", ""),
    number("beat", "A beat lasts", "s"),
    number("brightness", "Starlight on screen, times", ""),
    field(
        "touch",
        "When two bodies meet",
        Kind::Choice(&[
            ("hold", "Stand still and say so"),
            ("merge", "The smaller goes into the larger"),
        ]),
    ),
    field("saves", "Goes on where the save was", Kind::Flag),
    field("calendar", "The living world goes by its time", Kind::Flag),
    field("centered", "The center of mass stays put", Kind::Flag),
];
pub(super) const EVEN: &[Field] = &[number("solver.even.seconds", "One step", "s")];
pub(super) const BODY: &[Field] = &[
    field("name", "Name", Kind::Text),
    number("mass", "Mass", "kg"),
];
pub(super) const PLAIN: &[Field] = &[
    number("radius", "Radius", "m"),
    field("color", "Color", Kind::Color),
];
pub(super) const ORBIT: &[Field] = &[
    number("start.orbit.size", "Orbit size, its mean radius", "m"),
    number("start.orbit.stretch", "Stretch, 0 for a circle", ""),
    number("start.orbit.tilt", "Tilt", "°"),
    number("start.orbit.node", "Tilt climbs north at", "°"),
    number("start.orbit.nearest", "Nearest point, on from there", "°"),
    share("start.orbit.along", "Gone round already"),
];
pub(super) const PLACED: &[Field] = &[
    number("start.placed.at.0", "Right in the picture", "m"),
    number("start.placed.at.1", "Up out of the picture", "m"),
    number("start.placed.at.2", "Down in the picture", "m"),
    number("start.placed.velocity.0", "Speed right", "m/s"),
    number("start.placed.velocity.1", "Speed out of the picture", "m/s"),
    number(
        "start.placed.velocity.2",
        "Speed down in the picture",
        "m/s",
    ),
];
pub(super) const SPIN: &[Field] = &[
    number("spin.day", "One turn takes, 0 for none", "s"),
    number("spin.lean", "Its north leans", "°"),
    number("spin.towards", "Leans towards", "°"),
    share("spin.start", "Turned already"),
    number(
        "spin.inertia",
        "Spread of its mass, 0.4 for an even ball",
        "",
    ),
];
/// Parts a body may have: where each is, its mark, and what is in it.
pub(super) const PARTS: &[(&str, Field, &[Field])] = &[
    (
        "star",
        field("star", "It is a star", Kind::Part),
        &[
            number("star.power", "Power", "W"),
            number("star.heat", "Heat of its surface, colors it", "K"),
        ],
    ),
    (
        "tide",
        field("tide", "Others raise a tide in it", Kind::Part),
        &[
            number("tide.gives", "How much it gives, 0 to 1.5", ""),
            number("tide.late", "Its tide comes late by", "s"),
        ],
    ),
    (
        "climate",
        field("climate", "It has a climate", Kind::Part),
        &[
            number("climate.bands", "Bands from south to north", ""),
            number("climate.start", "Warm at the start", "°C"),
            number("climate.holds", "Heat to warm a square metre 1 °C", "J"),
            share("climate.reflects", "Light it sends back"),
            share("climate.iceReflects", "The same with ice"),
            number("climate.freezes", "Ice comes under", "°C"),
            number("climate.thaws", "Ice goes over", "°C"),
            number("climate.sends", "Sends out at 0 °C", "W/m²"),
            number("climate.sendsMore", "More for each degree", "W/m²"),
            number("climate.passes", "Passes on for each degree", "W/m²"),
        ],
    ),
];
pub(super) const LIFE: &[Field] = &[
    number("star.life.age", "Age at the start", "s"),
    field("star.life.stays", "Stays as in its last row", Kind::Flag),
];
const PHASE: &[Field] = &[
    field("name", "Name", Kind::Text),
    number("age", "Age", "s"),
    number("power", "Power", "W"),
    number("radius", "Radius", "m"),
    number("heat", "Heat", "K"),
];
pub(super) const POST: &[Field] = &[
    field("name", "Name", Kind::Text),
    number("at.0", "Latitude", "°"),
    number("at.1", "Longitude", "°"),
];
pub(super) const REGION: &[Field] = &[
    field("light", "Field for light, in J/m²", Kind::Text),
    field("warmth", "Field for warmth, in 0.01 °C", Kind::Text),
    field("shade", "Field for shade, 0 to 1000", Kind::Text),
];

/// The field a whole path ends in.
pub(super) fn find(path: &str) -> Option<&'static Field> {
    if let Some((_, rest)) = path.split_once(".star.life.phases.") {
        let name = rest.rsplit('.').next()?;
        return PHASE.iter().find(|f| f.at == name);
    }
    let mut parts = path.splitn(3, '.');
    let (list, _, rest) = (parts.next()?, parts.next(), parts.next());
    let inner = PARTS
        .iter()
        .flat_map(|(_, part, inside)| std::iter::once(part).chain(*inside));
    match (list, rest) {
        ("bodies", Some(rest)) => [BODY, PLAIN, ORBIT, PLACED, SPIN, LIFE]
            .into_iter()
            .flatten()
            .chain(inner)
            .find(|f| f.at == rest),
        ("posts", Some(rest)) => POST.iter().find(|f| f.at == rest),
        ("regions", Some(rest)) => REGION.iter().find(|f| f.at == rest),
        _ => SYSTEM.iter().chain(EVEN).find(|f| f.at == path),
    }
}

/// A value in the document by its path, things in lists by id or place.
pub(super) fn at<'a>(system: &'a Value, path: &str) -> &'a Value {
    path.split('.').fold(system, |here, name| match here {
        Value::Array(list) => (list.iter())
            .find(|v| v["id"] == name || v["region"] == name)
            .or_else(|| list.get(name.parse::<usize>().ok()?))
            .unwrap_or(&Value::Null),
        here => &here[name],
    })
}

/// A number as somebody would write it, large ones as powers of ten.
pub(super) fn short(v: f64) -> String {
    if v != 0.0 && !(1e-3..1e7).contains(&v.abs()) {
        let text = format!("{v:.4e}");
        let (digits, power) = text.split_once('e').unwrap_or((&text, "0"));
        let digits = digits.trim_end_matches('0').trim_end_matches('.');
        return format!("{digits}e{power}");
    }
    shared::short(v)
}

/// What a field's value looks like in its box.
pub(super) fn show(kind: Kind, value: &Value) -> String {
    match kind {
        Kind::Text | Kind::Choice(_) => value.as_str().unwrap_or_default().into(),
        Kind::Number { scale, .. } => short(value.as_f64().unwrap_or_default() * scale),
        Kind::Flag => (value == &json!(true)).to_string(),
        Kind::Part => (!value.is_null()).to_string(),
        Kind::Color => shared::show(shared::Kind::Color, value),
    }
}

/// And back to what the document holds.
pub(super) fn read(field: &Field, text: &str) -> Result<Value, String> {
    let text = text.trim();
    match field.kind {
        Kind::Text | Kind::Choice(_) => Ok(json!(text)),
        Kind::Flag => Ok(json!(text == "true")),
        Kind::Part if text == "true" => Ok(json!({})),
        Kind::Part => Ok(Value::Null),
        Kind::Number { unit, scale } => {
            let bare = text
                .strip_suffix(unit)
                .unwrap_or(text)
                .trim()
                .replace(',', "");
            let v = bare.parse::<f64>().ok().filter(|v| v.is_finite());
            let v = v
                .ok_or_else(|| format!("{}: write a number, like 1200 or 6e19", field.label))?
                / scale;
            if matches!(field.at, "speed" | "climate.bands") {
                if v < 0.0 || v.fract() != 0.0 || v > 1e6 {
                    return Err(format!("{}: write a whole number, 0 or more", field.label));
                }
                return Ok(json!(v as u64));
            }
            Ok(json!(v))
        }
        Kind::Color => {
            let color = shared::Field {
                at: field.at,
                label: field.label,
                kind: shared::Kind::Color,
            };
            shared::read(&color, text)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blockloom_core::celestial::kernel::edit::{Edit, edit};
    use blockloom_core::celestial::kernel::starter::{Ground, around};
    use blockloom_core::celestial::{System, kernel::doc};

    fn system() -> System {
        let mut system = around(&[Ground {
            body: "home".into(),
            name: "Home".into(),
            radius: 2000.0,
            surface: 9.81,
            day: 1200.0,
            lean: 10.0,
        }]);
        let sun = system.bodies[0].id.clone();
        for change in [
            Edit::Phase { body: sun },
            Edit::Region {
                region: doc::Region {
                    region: "coast".into(),
                    post: system.posts[0].id.clone(),
                    light: "light".into(),
                    warmth: "warmth".into(),
                    shade: "shade".into(),
                },
            },
            Edit::Set {
                at: "bodies.home.tide".into(),
                to: json!({}),
            },
        ] {
            system = edit(&system, &change).unwrap().0;
        }
        system
    }

    /// Every field the panel can show is one that the document has, and what
    /// its box says is read back as the same.
    #[test]
    fn every_field_is_one_the_system_has_and_goes_there_and_back() {
        let system = system();
        let value = serde_json::to_value(&system).unwrap();
        let sun = format!("bodies.{}.", system.bodies[0].id);
        let inner = PARTS.iter().flat_map(|(_, part, inside)| {
            std::iter::once(part)
                .chain(*inside)
                .filter(|f| f.at.starts_with(part.at))
        });
        let mut all: Vec<(String, &Field)> = (SYSTEM.iter()).map(|f| (f.at.into(), f)).collect();
        for field in inner {
            let of = if field.at.starts_with("star") {
                sun.as_str()
            } else {
                "bodies.home."
            };
            all.push((format!("{of}{}", field.at), field));
        }
        for field in [BODY, PLAIN, ORBIT, SPIN].into_iter().flatten() {
            all.push((format!("bodies.home.{}", field.at), field));
        }
        all.extend(LIFE.iter().map(|f| (format!("{sun}{}", f.at), f)));
        all.extend(
            PHASE[1..]
                .iter()
                .map(|f| (format!("{sun}star.life.phases.0.rows.1.{}", f.at), f)),
        );
        all.extend(
            POST.iter()
                .map(|f| (format!("posts.{}.{}", system.posts[0].id, f.at), f)),
        );
        all.extend(
            REGION
                .iter()
                .map(|f| (format!("regions.coast.{}", f.at), f)),
        );
        assert!(all.len() > 50);
        for (path, field) in all {
            assert_eq!(find(&path).map(|f| f.at), Some(field.at), "{path}");
            let there = at(&value, &path);
            assert!(!there.is_null(), "{path}");
            let shown = show(field.kind, there);
            let back = read(field, &shown).unwrap();
            if field.kind != Kind::Part {
                assert_eq!(show(field.kind, &back), shown, "{path}");
            }
            let change = Edit::Set {
                at: path.clone(),
                to: back,
            };
            edit(&system, &change).unwrap_or_else(|e| panic!("{path}: {e}"));
        }
    }

    #[test]
    fn large_numbers_are_written_as_powers() {
        assert_eq!(short(6.0e19), "6e19");
        assert_eq!(short(5.8794e17), "5.8794e17");
        assert_eq!(short(340_000.0), "340000");
        assert_eq!(short(0.3), "0.3");
        assert_eq!(read(&BODY[1], "6e19 kg").unwrap(), json!(6e19));
    }
}
