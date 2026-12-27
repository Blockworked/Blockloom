//! Exact requests that imply a particular setting. The normal draft is
//! still available from categories and from a search for the block's name.
use blockstitch_view::rows::Registry;
use serde_json::{Value, json};
use std::{collections::HashMap, sync::LazyLock};

type Goals = HashMap<String, Value>;
static FLAT: LazyLock<Goals> = LazyLock::new(|| build(false));
static SPACE: LazyLock<Goals> = LazyLock::new(|| build(true));

pub(super) fn presets(three_d: bool) -> &'static Goals {
    if three_d { &SPACE } else { &FLAT }
}

pub(super) fn register(registry: &mut Registry) {
    for (phrase, patch) in presets(false) {
        let name = patch["type"]
            .as_str()
            .or_else(|| patch["op"].as_str())
            .unwrap();
        let aliases = registry.aliases.entry(name.into()).or_default();
        if !aliases.contains(phrase) {
            aliases.push(phrase.clone());
        }
    }
}

fn build(three_d: bool) -> Goals {
    let mut goals = Goals::new();
    let mut offer = |words: &[&str], patch: Value| {
        for phrase in words {
            assert!(
                goals.insert((*phrase).into(), patch.clone()).is_none(),
                "Duplicate preset for {phrase}"
            );
        }
    };
    let number = |n: f64| json!({"kind":"Number","value":n});
    let text = |s: &str| json!({"kind":"Text","value":s});
    for (direction, axis, sign) in [
        ("left", "X", -1.),
        ("right", "X", 1.),
        ("down", "Y", -1.),
        ("up", "Y", 1.),
    ] {
        let distance = sign * if three_d { 1. } else { 10. };
        offer(
            &[
                &format!("move {direction}"),
                &format!("go {direction}"),
                &format!("move player {direction}"),
                &format!("move actor {direction}"),
                &format!("move my character {direction}"),
            ],
            json!({"type":"ChangePosition","axis":axis,"by":number(distance)}),
        );
        let key = format!("{direction} arrow");
        offer(&[&key], json!({"type":"WhenKeyPressed","key":key}));
        offer(
            &[&format!("hold {direction}")],
            json!({"op":"KeyDown","args":[text(&key)]}),
        );
    }
    // Use the same keys as the picker, including digits and modifiers.
    // Search phrases fill the draft but never add unsupported key codes.
    let keys = super::reporter("KeyDown")
        .unwrap()
        .enum_arg
        .unwrap()
        .options;
    for option in &keys {
        let key = option.value.as_str();
        let names: &[&str] = match key {
            "space" => &["space", "spacebar", "space bar"],
            "control" => &["control", "ctrl"],
            "escape" => &["escape", "esc"],
            "enter" => &["enter", "return"],
            _ => &[key],
        };
        for name in names {
            offer(
                &[
                    &format!("when {name}"),
                    &format!("when i press {name}"),
                    &format!("when i press the {name} key"),
                    &format!("when {name} pressed"),
                    &format!("when {name} is pressed"),
                    &format!("when {name} key is pressed"),
                    &format!("when {name} key pressed"),
                    &format!("press {name}"),
                    &format!("{name} key"),
                    &format!("{name} pressed"),
                ],
                json!({"type":"WhenKeyPressed","key":key}),
            );
            offer(
                &[
                    &format!("hold {name}"),
                    &format!("holding {name}"),
                    &format!("while {name} is held"),
                    &format!("{name} held"),
                ],
                json!({"op":"KeyDown","args":[text(key)]}),
            );
        }
    }
    for (direction, angle) in [("left", 15.), ("right", -15.)] {
        offer(
            &[&format!("turn {direction}"), &format!("rotate {direction}")],
            json!({"type":"Turn","axis":if three_d {"Y"} else {"Z"},"degrees":number(angle)}),
        );
        offer(
            &[
                &format!("{direction} click"),
                &format!("{direction} mouse button"),
            ],
            json!({"op":"MouseButtonDown","args":[text(direction)]}),
        );
    }
    offer(
        &["change y", "move y"],
        json!({"type":"ChangePosition","axis":"Y"}),
    );
    for (words, visible) in [
        (&["hide", "hide actor", "invisible", "disappear"][..], false),
        (&["show", "show actor", "visible", "appear"][..], true),
    ] {
        offer(words, json!({"type":"SetVisible","visible":visible}));
    }
    offer(
        &["shrink", "make smaller", "half size"],
        json!({"type":"SetScale","factor":number(0.5)}),
    );
    offer(
        &["grow", "make bigger", "double size"],
        json!({"type":"SetScale","factor":number(2.)}),
    );
    offer(
        &["reset size"],
        json!({"type":"SetScale","factor":number(1.)}),
    );
    for option in super::inputs::colors() {
        let name = option
            .label
            .split_whitespace()
            .next()
            .unwrap()
            .to_lowercase();
        offer(
            &[
                &format!("turn {name}"),
                &format!("make {name}"),
                &format!("change color to {name}"),
                &format!("change colour to {name}"),
            ],
            json!({"type":"SetColor","color":text(&option.value)}),
        );
    }
    for (word, action) in [
        ("sprint", "SprintOn"),
        ("stop sprinting", "SprintOff"),
        ("crouch", "CrouchOn"),
        ("stand up", "CrouchOff"),
        ("release jump", "JumpRelease"),
        ("stop moving", "Stop"),
        ("jump", "Jump"),
    ] {
        offer(&[word], json!({"type":"MotorAct","action":action}));
    }
    offer(
        &["jump height", "jump higher"],
        json!({"type":"SetMotor","property":"JumpHeight","value":number(if three_d { 2. } else { 96. })}),
    );
    offer(
        &["double jump"],
        json!({"type":"SetMotor","property":"MaxJumps","value":number(2.)}),
    );
    offer(
        &["no gravity", "turn off gravity"],
        json!({"type":"SetGravity","y":number(0.)}),
    );
    offer(
        &["night", "midnight"],
        json!({"type":"SetTimeOfDay","time":number(0.)}),
    );
    offer(
        &["day", "noon"],
        json!({"type":"SetTimeOfDay","time":number(12.)}),
    );
    offer(
        &["stop touching", "when i stop touching"],
        json!({"type":"WhenCollision","phase":"Exit"}),
    );
    offer(
        &["keep touching", "while touching"],
        json!({"type":"WhenCollision","phase":"Stay"}),
    );
    for (words, event) in [
        (
            &["when i jump", "when player jumps", "when jumping"][..],
            "Jump",
        ),
        (
            &["when i land", "when player lands", "on landing"][..],
            "Land",
        ),
        (
            &["when i leave the ground", "walk off a ledge"][..],
            "LeftGround",
        ),
    ] {
        offer(words, json!({"type":"WhenMotor","event":event}));
    }
    for (words, kind) in [
        (&["fixed body", "static body", "make a wall"][..], "Static"),
        (
            &["dynamic body", "make it fall", "make me fall"][..],
            "Dynamic",
        ),
        (&["kinematic body"][..], "Kinematic"),
        (&["remove physics", "no body"][..], "None"),
    ] {
        offer(words, json!({"type":"SetBody","body":kind}));
    }
    offer(
        &["trigger", "make a trigger", "pass through"],
        json!({"type":"SetTrigger","trigger":true}),
    );
    offer(
        &["when i enter a trigger", "when i touch a trigger"],
        json!({"type":"WhenCollision","phase":"Enter","scope":"Trigger"}),
    );
    offer(
        &["turn on gravity", "reset gravity"],
        json!({"type":"SetGravity","y":number(if three_d { -9.81 } else { -981. })}),
    );
    for (word, kind) in [("rain", "Rain"), ("snow", "Snow")] {
        offer(
            &[word, &format!("make it {word}"), &format!("start {word}")],
            json!({"type":"SetPrecipitation","property":kind,"value":number(0.5)}),
        );
        offer(
            &[&format!("stop {word}"), &format!("no {word}")],
            json!({"type":"SetPrecipitation","property":kind,"value":number(0.)}),
        );
    }
    offer(
        &["play music", "music", "background music"],
        json!({"type":"PlaySound","bus":"Music"}),
    );
    offer(
        &["loop music", "repeat music", "loop background music"],
        json!({"type":"PlaySound","bus":"Music","loop":true}),
    );
    offer(
        &["loop sound", "repeat sound"],
        json!({"type":"PlaySound","loop":true}),
    );
    for (words, bus, volume) in [
        (&["mute music", "turn off music"][..], "Music", 0.),
        (&["unmute music", "turn on music"][..], "Music", 100.),
        (&["mute", "mute all"][..], "Master", 0.),
        (&["unmute", "unmute all"][..], "Master", 100.),
    ] {
        offer(
            words,
            json!({"type":"SetBusVolume","bus":bus,"volume":number(volume)}),
        );
    }
    offer(
        &["half a second"],
        json!({"type":"Wait","duration":number(0.5)}),
    );
    goals
}

#[cfg(test)]
mod tests {
    use super::*;
    use blockloom_core::{blocks::Instruction, wire};
    use blockstitch_gpui::canvas::Document;
    use blockstitch_view::palette::Palette;

    #[test]
    fn mix_button_reflects_the_current_sound_draft() {
        let inputs = super::super::Inputs::default();
        for (id, ty) in [
            ("palette-PlaySound", "PlaySound"),
            ("placed", "PlaySoundAt"),
        ] {
            let draft = json!({"id":id,"type":ty,"bus":"Music","loop":true,
                "volume":{"kind":"Number","value":100},"pitch":{"kind":"Number","value":1}});
            for desired in [false, true, false] {
                let row = super::super::resolve(ty, &draft, &inputs).unwrap();
                let button = row
                    .head
                    .iter()
                    .find_map(|p| match p {
                        blockstitch_view::rows::Piece::Button {
                            action: Some(name), ..
                        } => Some(name),
                        _ => None,
                    })
                    .unwrap();
                assert_eq!(super::super::mix_request(button), Some((ty, desired)));
                inputs.set_mix(id, desired);
            }
        }
    }

    #[test]
    fn goal_phrases_select_the_right_block_and_keep_valid_arguments() {
        for three_d in [false, true] {
            let inputs = super::super::Inputs::default();
            inputs.sync(
                &json!({"world":{"mode":if three_d {"ThreeD"} else {"TwoD"}}}),
                "",
            );
            let registry = crate::actor::registry_for(inputs);
            let config = super::super::config(&registry, &Document::default(), three_d);
            let palette = Palette {
                registry: &registry,
                config: &config,
            };
            let presets = config.search_presets.as_ref();
            assert_eq!(presets["when e pressed"]["key"], "e");
            assert_eq!(presets["when e is pressed"]["key"], "e");
            assert_eq!(presets["when i press the space key"]["key"], "space");
            assert_eq!(
                presets["when right arrow key is pressed"]["key"],
                "right arrow"
            );
            assert_eq!(presets["while ctrl is held"]["args"][0]["value"], "control");
            assert_eq!(presets["press 3"]["key"], "3");
            assert_eq!(presets["when ctrl"]["key"], "control");
            assert_eq!(presets["holding spacebar"]["args"][0]["value"], "space");
            assert_eq!(
                presets["turn left"]["axis"],
                if three_d { "Y" } else { "Z" }
            );
            assert!(presets["move left"]["by"]["value"].as_f64().unwrap() < 0.);
            assert_eq!(presets["move down"]["axis"], "Y");
            assert_eq!(presets["hide"]["visible"], false);
            assert_eq!(presets["crouch"]["action"], "CrouchOn");
            let mut errors = vec![];
            for (phrase, patch) in presets {
                let target = patch["type"]
                    .as_str()
                    .or_else(|| patch["op"].as_str())
                    .unwrap();
                let matches = palette.results(&palette.search(phrase));
                let first = matches.iter().flat_map(|s| &s.items).next();
                if first.map(|item| item.name.as_str()) != Some(target) {
                    errors.push(format!(
                        "{phrase}: expected {target}, got {:?}",
                        first.map(|item| &item.name)
                    ));
                    continue;
                }
                let operator = patch["op"].is_string();
                let mut base = if operator {
                    config.operator_prefabs[target].clone()
                } else {
                    palette.prefab(target)
                };
                for (key, value) in patch.as_object().unwrap() {
                    assert!(base.get(key).is_some(), "{phrase}: {key}");
                    base[key] = value.clone();
                }
                let candidate = if operator {
                    let mut test = palette.prefab("If");
                    test["condition"] = base;
                    test
                } else {
                    base
                };
                wire::from_wire::<Instruction>(crate::edits::instruction_args(&candidate))
                    .unwrap_or_else(|e| panic!("{phrase}: {e}"));
            }
            assert!(errors.is_empty(), "{}", errors.join("\n"));
        }
    }
}
