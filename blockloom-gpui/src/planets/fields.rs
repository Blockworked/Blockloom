//! What can be set about a planet, by where it is in its document. The
//! panel draws these, and the same paths go to `change_planet`.

use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Page {
    Shape,
    Colors,
    Sky,
    Pull,
    Places,
    Look,
}

impl Page {
    pub(super) const ALL: [(Self, &'static str, &'static str, &'static str); 6] = [
        (Self::Shape, "planets-shape", "Land", "mountain"),
        (Self::Colors, "planets-colors", "Ground colors", "palette"),
        (Self::Sky, "planets-sky", "Water and sky", "cloud"),
        (Self::Pull, "planets-pull", "Gravity and motion", "orbit"),
        (Self::Places, "planets-places", "Landmarks", "map-pin"),
        (Self::Look, "planets-look", "Look it over", "list-checks"),
    ];
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Kind {
    Text,
    /// A number and what it counts, shown times `scale`.
    Number {
        unit: &'static str,
        scale: f64,
    },
    Color,
    Choice(&'static [(&'static str, &'static str)]),
    /// A whole part that is there or not, and what it begins as.
    Part,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Field {
    pub at: &'static str,
    pub label: &'static str,
    pub kind: Kind,
}

const fn metres(at: &'static str, label: &'static str) -> Field {
    Field {
        at,
        label,
        kind: Kind::Number {
            unit: "m",
            scale: 1.0,
        },
    }
}
const fn share(at: &'static str, label: &'static str) -> Field {
    Field {
        at,
        label,
        kind: Kind::Number {
            unit: "%",
            scale: 100.0,
        },
    }
}
const fn number(at: &'static str, label: &'static str, unit: &'static str) -> Field {
    Field {
        at,
        label,
        kind: Kind::Number { unit, scale: 1.0 },
    }
}
const fn color(at: &'static str, label: &'static str) -> Field {
    Field {
        at,
        label,
        kind: Kind::Color,
    }
}
const fn part(at: &'static str, label: &'static str) -> Field {
    Field {
        at,
        label,
        kind: Kind::Part,
    }
}

const PULLS: &[(&str, &str)] = &[
    ("Even", "The same at every height"),
    ("Falling", "Less with distance"),
    ("None", "Leave it to the scene"),
];

pub(super) const KINDS: &[(&str, &str)] = &[
    ("Peak", "Mountain"),
    ("Ridge", "Ridge or headland"),
    ("Stack", "Sea stack or mesa"),
    ("Plain", "Level ground"),
    ("Basin", "Bay or lake bed"),
    ("Island", "Island or land"),
    ("Crater", "Crater"),
];

/// The fields of a page, under headings.
pub(super) fn of(page: Page) -> &'static [(&'static str, &'static [Field])] {
    match page {
        Page::Shape => {
            const {
                &[
                    (
                        "The whole planet",
                        &[
                            Field {
                                at: "name",
                                label: "Name",
                                kind: Kind::Text,
                            },
                            metres("radius", "Radius"),
                            number("seed", "Seed", ""),
                            metres("cell", "Finest ground cell"),
                        ],
                    ),
                    (
                        "Seas and land",
                        &[
                            share("land.low", "Share below sea level"),
                            metres("land.continentSize", "Size of continents"),
                            metres("land.continentHeight", "Height of continents"),
                            metres("land.basinDepth", "Depth of basins"),
                            share("land.cliffs", "Cliffs on shores"),
                            metres("land.cliffHeight", "Cliff height"),
                        ],
                    ),
                    (
                        "Mountains and hills",
                        &[
                            share("land.mountains", "Land with mountains"),
                            metres("land.mountainSize", "Mountain size"),
                            metres("land.mountainHeight", "Mountain height"),
                            metres("land.hillSize", "Hill size"),
                            metres("land.hillHeight", "Hill height"),
                            metres("land.roughSize", "Bump size"),
                            metres("land.roughHeight", "Bump height"),
                        ],
                    ),
                    (
                        "Craters",
                        &[
                            share("land.craters", "How full of craters"),
                            metres("land.craterSize", "Crater size"),
                            metres("land.craterDepth", "Crater depth"),
                        ],
                    ),
                ]
            }
        }
        Page::Colors => {
            const {
                &[
                    (
                        "Ground",
                        &[
                            color("looks.shore", "Shore"),
                            color("looks.low", "Low land"),
                            color("looks.lush", "Wet land"),
                            color("looks.dry", "Dry land"),
                            color("looks.rock", "Rock"),
                            color("looks.snow", "Snow"),
                            color("looks.bed", "Under water"),
                        ],
                    ),
                    (
                        "Where it lies",
                        &[
                            metres("looks.snowHeight", "Snow above"),
                            number("looks.snowLatitude", "Snow past latitude", "degrees"),
                            metres("looks.shoreHeight", "Height of the shore strip"),
                        ],
                    ),
                ]
            }
        }
        Page::Sky => {
            const {
                &[
                    (
                        "Sea",
                        &[
                            part("sea", "Has a sea"),
                            metres("sea.height", "Sea level"),
                            color("sea.shallow", "Shallow water"),
                            color("sea.deep", "Deep water"),
                            metres("sea.clear", "See down"),
                            metres("sea.waveHeight", "Wave height"),
                            metres("sea.waveSize", "Wave size"),
                            share("sea.foam", "Foam"),
                        ],
                    ),
                    (
                        "Air",
                        &[
                            part("air", "Has air"),
                            metres("air.height", "Ends at"),
                            metres("air.thinning", "Thins over"),
                            share("air.thickness", "Thickness"),
                            color("air.color", "What it scatters"),
                            share("air.haze", "Haze"),
                            metres("air.hazeThinning", "Haze thins over"),
                            share("air.glow", "Glow round the sun"),
                        ],
                    ),
                    (
                        "Clouds",
                        &[
                            part("clouds", "Has clouds"),
                            metres("clouds.low", "From"),
                            metres("clouds.high", "To"),
                            share("clouds.cover", "Cover"),
                            metres("clouds.size", "Size"),
                            share("clouds.density", "Thickness"),
                            color("clouds.color", "Color"),
                            number("clouds.drift", "Drift", "degrees a second"),
                        ],
                    ),
                ]
            }
        }
        Page::Pull => {
            const {
                &[
                    (
                        "Gravity",
                        &[
                            Field {
                                at: "gravity.pull",
                                label: "Pulls",
                                kind: Kind::Choice(PULLS),
                            },
                            number("gravity.surface", "At sea level", "m/s²"),
                            metres("gravity.reach", "Reaches up to"),
                            metres("gravity.edge", "Dies away over the last"),
                        ],
                    ),
                    (
                        "Turning",
                        &[
                            number("motion.day", "Length of a day", "seconds"),
                            number("motion.lean", "Axis leans", "degrees"),
                            share("motion.start", "Starts at, of a day"),
                        ],
                    ),
                    (
                        "Its way round",
                        &[
                            number("motion.year", "Once round in", "seconds"),
                            metres("motion.distance", "Distance"),
                            share("motion.along", "Starts at, of the way"),
                            number("motion.slant", "Path slants", "degrees"),
                        ],
                    ),
                ]
            }
        }
        Page::Places | Page::Look => &[],
    }
}

pub(super) const FEATURE: &[Field] = &[
    Field {
        at: "name",
        label: "Name",
        kind: Kind::Text,
    },
    Field {
        at: "kind",
        label: "Kind",
        kind: Kind::Choice(KINDS),
    },
    metres("size", "Size"),
    metres("height", "Height"),
    number("turn", "Turned from north", "degrees"),
    number("long", "Long against wide", "times"),
];

pub(super) const SITE: &[Field] = &[
    Field {
        at: "name",
        label: "Name",
        kind: Kind::Text,
    },
    number("cells", "Cells along a side", ""),
    metres("down", "Goes down"),
    metres("up", "Goes up"),
];

/// A value in the document by its path, features and sites by id.
pub(super) fn at<'a>(planet: &'a Value, path: &str) -> &'a Value {
    path.split('.').fold(planet, |here, name| match here {
        Value::Array(list) => (list.iter().find(|v| v["id"] == name)).unwrap_or(&Value::Null),
        here => &here[name],
    })
}

fn srgb(v: f64) -> f64 {
    if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

fn linear(v: f64) -> f64 {
    if v <= 0.040_45 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

/// A number as somebody would write it.
pub(crate) fn short(v: f64) -> String {
    let places = if v.abs() >= 100.0 { 1 } else { 4 };
    let text = format!("{v:.places$}");
    let text = if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        text
    };
    if text == "-0" { "0".into() } else { text }
}

/// What a field's value looks like in its box.
pub(crate) fn show(kind: Kind, value: &Value) -> String {
    match kind {
        Kind::Text | Kind::Choice(_) => value.as_str().unwrap_or_default().into(),
        Kind::Number { scale, .. } => short(value.as_f64().unwrap_or_default() * scale),
        Kind::Part => (!value.is_null()).to_string(),
        Kind::Color => {
            let part = |k: usize| {
                let v = srgb(value[k].as_f64().unwrap_or_default().clamp(0.0, 1.0));
                (v * 255.0).round() as u8
            };
            format!("#{:02x}{:02x}{:02x}", part(0), part(1), part(2))
        }
    }
}

/// And back to what the document holds.
pub(crate) fn read(field: &Field, text: &str) -> Result<Value, String> {
    let text = text.trim();
    match field.kind {
        Kind::Text | Kind::Choice(_) => Ok(json!(text)),
        Kind::Number { unit, scale } => {
            let bare = text.strip_suffix(unit).unwrap_or(text).trim();
            let v = bare
                .replace(',', "")
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite());
            let v = v.ok_or_else(|| format!("{}: write a number", field.label))? / scale;
            let whole = matches!(field.at, "seed" | "cells");
            if whole && (v < 0.0 || v.fract() != 0.0) {
                return Err(format!("{}: write a whole number, 0 or more", field.label));
            }
            Ok(if whole { json!(v as u64) } else { json!(v) })
        }
        Kind::Part => Ok(if text == "true" {
            json!({})
        } else {
            Value::Null
        }),
        Kind::Color => {
            let hex = text.trim_start_matches('#');
            let all = (hex.len() == 6)
                .then(|| u32::from_str_radix(hex, 16).ok())
                .flatten();
            let all = all.ok_or_else(|| format!("{}: write a color like #3a7f4c", field.label))?;
            let part = |shift: u32| {
                let v = linear(f64::from(all >> shift & 255) / 255.0);
                (v * 1e5).round() / 1e5
            };
            Ok(json!([part(16), part(8), part(0)]))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blockloom_core::planet::kernel::edit::{Change, change};
    use blockloom_core::planet::kernel::starter::Starter;

    #[test]
    fn every_field_is_one_the_planet_has_and_goes_there_and_back() {
        let mut planet = Starter::Temperate.planet("New", 2000.0, 1);
        planet.body = "b".into();
        let value = serde_json::to_value(&planet).unwrap();
        let mut count = 0;
        for (page, ..) in Page::ALL {
            for field in of(page).iter().flat_map(|(_, fields)| *fields) {
                let there = at(&value, field.at);
                assert!(!there.is_null(), "{}", field.at);
                let shown = show(field.kind, there);
                let back = read(field, &shown).unwrap();
                let change_it = Change::Set {
                    at: field.at.into(),
                    to: back.clone(),
                };
                change(&planet, change_it).unwrap_or_else(|e| panic!("{}: {e}", field.at));
                if field.kind != Kind::Part {
                    assert_eq!(show(field.kind, &back), shown, "{}", field.at);
                }
                count += 1;
            }
        }
        assert!(count > 50);
    }

    #[test]
    fn a_part_can_be_taken_off_and_put_back() {
        let mut planet = Starter::Temperate.planet("New", 2000.0, 1);
        planet.body = "b".into();
        let sea = of(Page::Sky)[0].1[0];
        let to = |text| Change::Set {
            at: "sea".into(),
            to: read(&sea, text).unwrap(),
        };
        let (dry, _) = change(&planet, to("false")).unwrap();
        assert!(dry.sea.is_none());
        let (wet, _) = change(&dry, to("true")).unwrap();
        assert!(wet.sea.is_some());
    }

    #[test]
    fn nonsense_is_turned_down_in_words() {
        let radius = of(Page::Shape)[0].1[1];
        assert!(read(&radius, "big").unwrap_err().contains("Radius"));
        let rock = of(Page::Colors)[0].1[4];
        assert!(read(&rock, "red").unwrap_err().contains('#'));
    }
}
