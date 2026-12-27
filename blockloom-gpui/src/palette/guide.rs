//! First-use hints and common ways to ask for the same block.
use blockstitch_view::{palette::SectionSpec, rows::Registry};
use std::{collections::HashMap, sync::LazyLock};

struct Hint {
    help: &'static str,
    keywords: &'static str,
    aliases: &'static str,
}

static GUIDE: LazyLock<HashMap<&str, Hint>> = LazyLock::new(|| {
    let mut entries = HashMap::new();
    for line in include_str!("guide.txt").lines().filter(|l| !l.is_empty()) {
        let mut parts = line.split('|');
        let key = parts.next().unwrap();
        let help = parts.next().expect("A description for every block");
        let keywords = parts.next().unwrap_or_default();
        let aliases = parts.next().unwrap_or_default();
        assert!(
            entries
                .insert(
                    key,
                    Hint {
                        help,
                        keywords,
                        aliases
                    }
                )
                .is_none(),
            "Duplicate hint for {key}"
        );
    }
    entries
});

pub fn help(name: &str) -> Option<&'static str> {
    GUIDE.get(name).map(|entry| entry.help)
}

pub(super) fn register(registry: &mut Registry, sections: &[SectionSpec]) {
    for (&name, hint) in GUIDE.iter() {
        registry.help.insert(name.into(), hint.help.into());
        registry.keywords.insert(name.into(), hint.keywords.into());
        if !hint.aliases.is_empty() {
            registry.aliases.insert(
                name.into(),
                hint.aliases.split(',').map(str::to_owned).collect(),
            );
        }
    }
    for spec in blockloom_core::verbs::VERBS {
        let name = super::verb_name(spec);
        registry
            .help
            .entry(name.clone())
            .or_insert_with(|| spec.purpose.into());
        registry
            .keywords
            .entry(name)
            .or_default()
            .push_str(&format!(" {} {}", spec.category, spec.section));
    }
    for s in sections {
        for name in &s.items {
            registry
                .keywords
                .entry(name.clone())
                .or_default()
                .push_str(&format!(" {} {}", s.category, s.title));
        }
    }
}

// This order puts the most useful first experiments above the fold. The
// menu and the palette must start with identical defaults and argument order.
const TESTS: &[(&str, &str)] = &[
    ("KeyDown", "Key held?"),
    ("Touching", "Touching another actor?"),
    ("IsGrounded", "On the ground?"),
    ("MouseButtonDown", "Mouse button held?"),
    ("Eq", "Equal to (=)"),
    ("Gt", "Greater than (>)"),
    ("Lt", "Less than (<)"),
    ("True", "True (yes)"),
    ("False", "False (no)"),
    ("And", "Both tests true (and)"),
    ("Or", "Either test true (or)"),
    ("Not", "Reverse a test (not)"),
    ("Neq", "Not equal to (!=)"),
    ("Gte", "Greater than or equal to (>=)"),
    ("Lte", "Less than or equal to (<=)"),
    ("ActionDown", "Action held?"),
    ("ActionPressed", "Action just pressed?"),
    ("ActionReleased", "Action just released?"),
    ("MouseDown", "Mouse down?"),
    ("MouseLocked", "Mouse locked?"),
    ("GamepadConnected", "Controller connected?"),
    ("GamepadButtonDown", "Controller button pressed?"),
    ("PlayerConnected", "Player connected?"),
    ("PlayerKeyDown", "Player key held?"),
    ("IsTrigger", "Actor is a trigger?"),
    ("IsClone", "Am I a clone?"),
    ("Underwater", "Actor underwater?"),
    ("HasSprouted", "Plant has sprouted?"),
    ("IsNight", "Night time?"),
    ("GamePaused", "Game paused?"),
    ("UiShown", "Interface element visible?"),
    ("UiExists", "Interface element exists?"),
    ("VerbRead:screen_open", "Screen open?"),
    ("SoundPlaying", "Sound playing?"),
    ("AnimationPlaying", "Animation playing?"),
    ("IsTweening", "Tween in progress?"),
    ("IsCutscenePlaying", "Cutscene playing?"),
    ("CameraAtBounds", "Camera at bounds?"),
    ("IsScreenShaking", "Screen shaking?"),
    ("ListContains", "List contains a value?"),
    ("ListItemExists", "List item exists?"),
    ("ListIsEmpty", "List is empty?"),
    ("DictHasKey", "Dictionary has a key?"),
    ("DictIsEmpty", "Dictionary is empty?"),
    ("RecordHasField", "Record has a field?"),
    ("CastsShadows", "Actor casts shadows?"),
    ("DlssAvailable", "DLSS available?"),
    ("IsHdrDisplay", "HDR display?"),
    ("IsRayTracing", "Ray tracing on?"),
    ("RayTracingAvailable", "Ray tracing available?"),
    ("VerbRead:hosting_lan", "Hosting a LAN game?"),
];

pub(super) fn conditions(registry: &Registry, config: &blockstitch_view::palette::Config) {
    let palette = blockstitch_view::palette::Palette { registry, config };
    let mut choices = Vec::new();
    for item in palette
        .resolved_sections()
        .into_iter()
        .flat_map(|s| s.items)
    {
        let Some(spec) = item.spec else { continue };
        let name = &spec.0;
        if spec.1 != "bool"
            || (config.lists.is_empty() && name.starts_with("List"))
            || (config.dicts.is_empty() && name.starts_with("Dict"))
        {
            continue;
        }
        let (rank, label) = TESTS
            .iter()
            .enumerate()
            .find(|(_, (key, _))| key == name)
            .map(|(i, (_, label))| (i, label.to_string()))
            .unwrap_or_else(|| {
                // Package-defined reporters retain their package and block
                // names so two packages can provide the same test.
                (
                    TESTS.len(),
                    name.split_once(':')
                        .map_or(name.as_str(), |(_, s)| s)
                        .replace('_', " "),
                )
            });
        let value = crate::edits::palette_value(&palette.operator_value(&spec));
        choices.push((rank, label, value));
    }
    choices.sort_by_key(|c| c.0);
    registry.conditions.replace(
        choices
            .into_iter()
            .map(|(_, label, v)| (label, v))
            .collect(),
    );
}
