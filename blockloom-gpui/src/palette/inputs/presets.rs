//! Named presets for number codes and structured data. A typed value or a
//! reporter still works in each of these slots.
use super::{Choice, Names, choice, options, text};
use serde_json::{Value, json};

fn switch() -> Vec<Choice> {
    vec![choice("1", "On"), choice("0", "Off")]
}

fn levels() -> Vec<Choice> {
    ["0", "0.25", "0.5", "0.75", "1"]
        .iter()
        .zip(["0%", "25%", "50%", "75%", "100%"])
        .map(|(n, p)| choice(n, p))
        .collect()
}

pub(super) fn layers(mask: bool, names: &[String]) -> Vec<Choice> {
    let mut rows = if mask {
        vec![choice("255", "All layers"), choice("0", "No layers")]
    } else {
        vec![]
    };
    for i in 1..=8 {
        let value: i32 = if mask { 1 << (i - 1) } else { i };
        let mut label = crate::palette::layer_label(names, i as u8);
        if mask {
            label = if label == format!("Layer {i}") {
                format!("Only layer {i}")
            } else {
                format!("Only {label}")
            };
        }
        rows.push(choice(&value.to_string(), &label));
    }
    rows
}

pub(super) fn for_slot(field: &str, owner: &Value, names: &Names) -> Vec<Choice> {
    let dial = text(&owner["dial"]);
    let property = text(&owner["property"]);
    match field {
        "TriggerLayer" => layers(false, &names.layers),
        "TriggerMask" => layers(true, &names.layers),
        "LetterboxBars" => switch(),
        "ControllerValue" => match property {
            "Enabled" | "DetectCollisions" | "OverlapRecovery" | "SlideOnSteep" => switch(),
            "MaxJumps" => vec![
                choice("1", "Single jump"),
                choice("2", "Double jump"),
                choice("3", "Triple jump"),
            ],
            _ => vec![],
        },
        "SpriteValue" if matches!(dial, "FlipX" | "FlipY" | "YSort") => switch(),
        "Look2dValue" => match dial {
            "LockX" | "LockY" | "PixelSnap" => switch(),
            "CoverKind" => options(&["fade", "circle", "iris", "wipe"]),
            "FlashColor" | "CoverColor" | "AmbientColor" => super::colors(),
            "Cover" => levels(),
            _ => vec![],
        },
        "UiPropValue" => {
            let key = match text(&owner["type"]) {
                "BindUi" => "Bind",
                "SetUiItems" => "Items",
                _ => text(&owner["prop"]),
            };
            match key {
                "Opacity" => levels(),
                "Bind" => bindings(names),
                "Items" => vec![
                    choice("[]", "Empty list"),
                    choice(r#"["Play","Settings","Quit"]"#, "Play, Settings, Quit"),
                    choice(r#"["Easy","Normal","Hard"]"#, "Easy, Normal, Hard"),
                    choice(r#"["Yes","No"]"#, "Yes, No"),
                ],
                "Layout" => vec![
                    choice("{}", "Default"),
                    choice(r#"{"gap":0,"padding":[0,0,0,0]}"#, "No gaps"),
                    choice(r#"{"gap":12,"padding":[12,12,12,12]}"#, "Roomy"),
                    choice(r#"{"width":{"Percent":100}}"#, "Full width"),
                    choice(r#"{"columns":3}"#, "Three columns"),
                ],
                "Style" => vec![
                    choice("{}", "Default"),
                    choice(
                        r##"{"normal":{"background":"#4C97FF","text_color":"#FFFFFF","radius":8}}"##,
                        "Rounded blue button",
                    ),
                    choice(
                        r##"{"normal":{"text_size":24,"text_color":"#FFFFFF"}}"##,
                        "Large white text",
                    ),
                    choice(
                        r##"{"normal":{"border_color":"#4C97FF","border_width":2,"radius":4}}"##,
                        "Blue outline",
                    ),
                ],
                _ => vec![],
            }
        }
        "MoistureValue" | "VolumeWeight" | "PrecipitationValue" => levels(),
        "CloudLayerValue" if matches!(property, "Coverage" | "Opacity") => levels(),
        "CloudValue" if property == "Coverage" => levels(),
        "TimeScale" => vec![
            choice("0.25", "Quarter speed"),
            choice("0.5", "Half speed"),
            choice("1", "Normal speed"),
            choice("2", "Double speed"),
        ],
        "TimeOfDay" => vec![
            choice("0", "Midnight"),
            choice("6", "6 am"),
            choice("12", "Noon"),
            choice("18", "6 pm"),
        ],
        "LoadJsonIntoListText" => vec![
            choice("[]", "Empty list"),
            choice("[1,2,3]", "1, 2, 3"),
            choice(r#"["red","blue"]"#, "red, blue"),
        ],
        "LoadJsonIntoDictText" => vec![
            choice("{}", "Empty dictionary"),
            choice(r#"{"score":0,"lives":3}"#, "Score and lives"),
        ],
        _ => vec![],
    }
}

fn bindings(names: &Names) -> Vec<Choice> {
    let mut out = vec![choice("[]", "No binding")];
    for ((id, name), caption) in &names.variables {
        for (property, verb) in [("Text", "Show"), ("Value", "Use value of")] {
            let value =
                json!([{"property":property,"source":{"Variable":{"actor":id,"name":name}}}]);
            out.push(choice(&value.to_string(), &format!("{verb} {caption}")));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use blockloom_core::ui::{UiBinding, UiLayout, UiSource, UiStyles};

    #[test]
    fn every_ui_preset_loads_as_the_requested_property() {
        let mut names = Names::default();
        names.variables.insert(
            ("hero".into(), r#"a "score""#.into()),
            "Player score".into(),
        );
        for prop in ["Items", "Style", "Layout", "Bind"] {
            let choices = for_slot(
                "UiPropValue",
                &json!({"type":"SetUiProp","prop":prop}),
                &names,
            );
            assert!(choices.len() > 1, "{prop}");
            for pick in choices {
                let value = &pick.value;
                match prop {
                    "Items" => {
                        serde_json::from_str::<Vec<String>>(value).unwrap();
                    }
                    "Style" => {
                        serde_json::from_str::<UiStyles>(value).unwrap();
                    }
                    "Layout" => {
                        serde_json::from_str::<UiLayout>(value).unwrap();
                    }
                    _ => {
                        for b in serde_json::from_str::<Vec<UiBinding>>(value).unwrap() {
                            assert_eq!(
                                b.source,
                                UiSource::Variable {
                                    actor: "hero".into(),
                                    name: r#"a "score""#.into()
                                }
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn mask_presets_follow_the_collision_layer_numbering() {
        let masks = layers(true, &[]);
        assert_eq!(masks[0].value, "255");
        assert_eq!(masks[1].value, "0");
        for (i, c) in masks[2..].iter().enumerate() {
            assert_eq!(c.value, (1 << i).to_string());
        }
    }
}
