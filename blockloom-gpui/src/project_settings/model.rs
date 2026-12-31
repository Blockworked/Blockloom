mod checkpoint;
pub(super) mod multiplayer;

use crate::backend::Command;
use blockloom_core::{
    android, assets, registry,
    scene::World,
    script::lang::Language,
    settings::GameSettings,
    systems::GameSystem,
    workbench::{MAX_WORKBENCH_NODES, MAX_WORKBENCH_VISITS, WorkbenchSettings},
};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path};

pub(super) enum Kind {
    Text,
    ArenaLayout,
    Unsigned,
    Lighting,
    Audio(&'static str),
    Percent,
    Toggle,
    Choice(Vec<(String, String)>),
    Number(f64, f64),
    Integer(i64, i64),
    Volume,
    Vector,
    Color,
}

pub(super) struct Setting {
    pub key: String,
    pub label: String,
    pub kind: Kind,
    pub initial: String,
    pub draft: String,
}

impl Setting {
    pub(super) fn new(key: &str, label: &str, kind: Kind, value: &Value) -> Self {
        let initial = shown(&kind, value);
        Self {
            key: key.into(),
            label: label.into(),
            kind,
            draft: initial.clone(),
            initial,
        }
    }

    pub(super) fn value(&self) -> Result<Value, String> {
        let text = self.draft.trim();
        let error = |reason: &str| format!("{}: {reason}", self.label);
        Ok(match &self.kind {
            Kind::ArenaLayout => multiplayer::layout_rows(&self.draft)?,
            Kind::Unsigned => json!(
                text.parse::<u64>()
                    .map_err(|_| error("enter a whole number from 0 to 18446744073709551615."))?
            ),
            Kind::Toggle => json!(text == "true"),
            Kind::Choice(options) if !options.iter().any(|(id, _)| id == text) => {
                return Err(error("choose an option."));
            }
            Kind::Vector => {
                let nums: Vec<_> = text
                    .split(|c: char| c == ',' || c.is_whitespace())
                    .filter(|s| !s.is_empty())
                    .map(str::parse::<f32>)
                    .collect::<Result<_, _>>()
                    .unwrap_or_default();
                if nums.len() != 3 || !nums.iter().all(|n| n.is_finite()) {
                    return Err(error("enter three numbers separated by commas."));
                }
                json!(nums)
            }
            Kind::Color => {
                if !matches!(text.len(), 7 | 9)
                    || !text.starts_with('#')
                    || !text[1..].bytes().all(|b| b.is_ascii_hexdigit())
                {
                    return Err(error("use #RRGGBB or #RRGGBBAA."));
                }
                json!(text.to_ascii_uppercase())
            }
            Kind::Integer(lo, hi) => json!(
                text.parse::<i64>()
                    .ok()
                    .filter(|n| (*lo..=*hi).contains(n))
                    .ok_or_else(|| error(&format!("enter a whole number from {lo} to {hi}.")))?
            ),
            Kind::Number(lo, hi) => json!(
                text.parse::<f64>()
                    .ok()
                    .filter(|n| (*lo..=*hi).contains(n))
                    .ok_or_else(|| {
                        if *hi == f64::from(f32::MAX) && *lo == -f64::from(f32::MAX) {
                            error("enter a finite number.")
                        } else if *hi == f64::from(f32::MAX) && *lo == 0. {
                            error("enter zero or a positive number.")
                        } else {
                            error(&format!("enter a number from {lo} to {hi}."))
                        }
                    })?
            ),
            Kind::Percent => json!(
                text.parse::<f32>()
                    .ok()
                    .filter(|n| (0.0..=100.).contains(n))
                    .ok_or_else(|| error("enter a percentage from 0 to 100."))?
                    / 100.
            ),
            Kind::Volume => json!(
                text.parse::<f32>()
                    .ok()
                    .filter(|n| (0.0..=200.).contains(n))
                    .ok_or_else(|| error("enter a percentage from 0 to 200."))?
                    / 100.
            ),
            _ => json!(text),
        })
    }
}

pub(super) fn shown(kind: &Kind, value: &Value) -> String {
    match (kind, value) {
        (Kind::ArenaLayout, Value::Array(rows)) => rows
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join("\n"),
        (Kind::Percent | Kind::Volume, _) => {
            let gain = value
                .as_f64()
                .unwrap_or(if matches!(kind, Kind::Volume) { 1. } else { 0. });
            ((gain * 10_000.).round() / 100.).to_string()
        }
        (Kind::Vector, Value::Array(nums)) => {
            nums.iter().map(number).collect::<Vec<_>>().join(", ")
        }
        (_, Value::String(s)) => s.clone(),
        (_, Value::Null) => String::new(),
        (_, Value::Number(_)) => number(value),
        _ => value.to_string(),
    }
}

/// Drafts a cloud look preset into the Clouds page: only the dials the preset
/// changes, so authored noise volumes and the rest stay as they are.
pub(super) fn cloud_preset(page: &mut Page, look: blockloom_core::clouds::Clouds) -> bool {
    use blockloom_core::clouds::Clouds;
    let (Ok(preset), Ok(base)) = (
        serde_json::to_value(look),
        serde_json::to_value(Clouds::default()),
    ) else {
        return false;
    };
    let mut changed = false;
    for item in &mut page.fields {
        let Some(name) = item.key.strip_prefix("clouds.") else {
            continue;
        };
        if preset[name] != base[name] && !preset[name].is_null() {
            item.draft = shown(&item.kind, &preset[name]);
            changed = true;
        }
    }
    changed
}

fn number(value: &Value) -> String {
    if value.is_f64() {
        (value.as_f64().unwrap() as f32).to_string()
    } else {
        value.to_string()
    }
}

pub(super) struct Page {
    pub title: String,
    pub group: &'static str,
    pub note: &'static str,
    pub fields: Vec<Setting>,
    search: String,
    checkpoint: Option<checkpoint::Expected>,
}

impl Page {
    fn new(group: &'static str, title: &str, note: &'static str, fields: Vec<Setting>) -> Self {
        let mut words = format!("{group} {title} {note}");
        for field in &fields {
            words.push(' ');
            words.push_str(&field.label);
        }
        Self {
            title: title.into(),
            group,
            note,
            fields,
            search: words.to_lowercase(),
            checkpoint: None,
        }
    }

    pub fn visible(&self, key: &str) -> bool {
        if self.group == "checkpoint" && matches!(key, "import" | "export_archive") {
            return self
                .fields
                .iter()
                .any(|f| f.key == "archive" && f.draft == "true");
        }
        self.multiplayer_visible(key)
    }

    pub fn matches(&self, query: &str) -> bool {
        query
            .split_whitespace()
            .all(|word| self.search.contains(word))
    }
}

fn label(field: &Value) -> String {
    if let Some(label) = field["ui"]["label"]
        .as_str()
        .filter(|label| !label.is_empty())
    {
        return label.into();
    }
    let mut text = field["name"].as_str().unwrap_or_default().replace('_', " ");
    if let Some(start) = text.get_mut(..1) {
        start.make_ascii_uppercase()
    }
    text
}

fn world_fields(
    fields: &mut Vec<Setting>,
    schema: &Value,
    current: &Value,
    path: &str,
    title: &str,
) {
    if path == "lighting.asset" {
        fields.push(Setting::new(
            path,
            "Lighting asset",
            Kind::Lighting,
            current,
        ));
        return;
    }
    let kind = match schema["type"].as_str() {
        Some("struct") => {
            for child in schema["fields"].as_array().into_iter().flatten() {
                let Some(name) = child["name"].as_str() else {
                    continue;
                };
                let heading = if title.is_empty() {
                    label(child)
                } else {
                    format!("{title} / {}", label(child))
                };
                world_fields(
                    fields,
                    child,
                    &current[name],
                    &format!("{path}.{name}"),
                    &heading,
                );
            }
            return;
        }
        Some("bool") => Kind::Toggle,
        Some("number") if path == "fixed_rate" => Kind::Number(1., 1000.),
        Some("number") => Kind::Number(
            schema["min"].as_f64().unwrap_or(-f64::from(f32::MAX)),
            schema["max"].as_f64().unwrap_or(f64::from(f32::MAX)),
        ),
        Some("int") => Kind::Integer(
            schema["min"].as_i64().unwrap_or(i64::MIN),
            schema["max"].as_i64().unwrap_or(i64::MAX),
        ),
        Some("text") if path == "background" => Kind::Color,
        Some("color") => Kind::Color,
        Some("vec3") => Kind::Vector,
        Some("text" | "asset") => Kind::Text,
        Some("choice") => Kind::Choice(
            schema["options"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(|s| (s.into(), s.into()))
                .collect(),
        ),
        _ => return,
    };
    let value = if current.is_null() {
        &schema["default"]
    } else {
        current
    };
    if !value.is_null() {
        fields.push(Setting::new(path, title, kind, value))
    }
}

pub(super) fn pages(project: &Value) -> Vec<Page> {
    use Kind::*;
    if !project["checkpoint"].is_null() {
        return checkpoint::pages(project);
    }
    let section = |name: &str, defaults: Value| {
        if project[name].is_null() {
            defaults
        } else {
            project[name].clone()
        }
    };
    let options = |entries: &[&str]| {
        Choice(
            entries
                .iter()
                .map(|s| {
                    (
                        s.to_string(),
                        match *s {
                            "Sdr" => "SDR",
                            "Hdr10" => "HDR10 (PQ)",
                            "Scrgb" => "scRGB",
                            "Taa" => "TAA + spatial",
                            "Dlss" => "DLSS",
                            "Dlaa" => "DLAA",
                            "UltraPerformance" => "Ultra performance",
                            s => s,
                        }
                        .into(),
                    )
                })
                .collect(),
        )
    };
    let scenes = project["scenes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| Some((s["id"].as_str()?.to_owned(), s["name"].as_str()?.to_owned())))
        .collect();
    let scene = if project["default_scene"]
        .as_str()
        .is_some_and(|s| !s.is_empty())
    {
        &project["default_scene"]
    } else {
        &project["active_scene"]
    };
    let workbench = section("workbench", json!(WorkbenchSettings::default()));
    let wb_materials = workbench["approved_materials"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default();
    let wb_tiles = workbench["approved_tiles"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_i64)
                .map(|n| n.to_string())
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default();
    let android = section("android", json!(android::AndroidSettings::default()));
    let settings = &project["settings"];
    let defaults = json!(GameSettings::default());
    let game = |part: &str, key: &str, label: &str, kind: Kind| {
        let value = &settings[part][key];
        Setting::new(
            key,
            label,
            kind,
            if value.is_null() {
                &defaults[part][key]
            } else {
                value
            },
        )
    };
    let quality = |key, label, kind| game("quality", key, label, kind);
    let mut pages = vec![
        Page::new(
            "project",
            "General",
            "The default scene opens when you load the project or start a built game.",
            vec![Setting::new(
                "default_scene",
                "Default scene",
                Choice(scenes),
                scene,
            )],
        ),
        multiplayer::page(project),
        Page::new(
            "workbench",
            "Workbench",
            "Opt-in in-game Create mode for cosmetic brushes and Encounter zones. Leave mode set to Off for sealed builds. Leave approved lists blank to allow all entries. Changes apply the next time you play.",
            vec![
                Setting::new(
                    "mode",
                    "Mode",
                    Choice({
                        let mut modes = vec![
                            ("Off".into(), "Off (sealed)".into()),
                            ("FixedBrush".into(), "Cosmetic brush".into()),
                        ];
                        if workbench["mode"] == "GraphAndBrush" {
                            modes.push(("GraphAndBrush".into(), "Brush and graph".into()));
                        }
                        modes
                    }),
                    &workbench["mode"],
                ),
                Setting::new(
                    "policy",
                    "Variation policy",
                    Choice(vec![
                        ("Off".into(), "Off".into()),
                        ("DraftOnly".into(), "Draft only".into()),
                        ("OwnerFork".into(), "Owner fork".into()),
                    ]),
                    &workbench["policy"],
                ),
                Setting::new(
                    "encounter_zones",
                    "Encounter zones",
                    Toggle,
                    &workbench["encounter_zones"],
                ),
                Setting::new(
                    "strict_input_fence",
                    "Strict input fence",
                    Toggle,
                    &workbench["strict_input_fence"],
                ),
                Setting::new(
                    "max_writes_per_stroke",
                    "Max writes per stroke",
                    Integer(1, MAX_WORKBENCH_VISITS as i64),
                    &workbench["max_writes_per_stroke"],
                ),
                Setting::new(
                    "max_visits_per_stroke",
                    "Max visits per stroke",
                    Integer(1, MAX_WORKBENCH_VISITS as i64),
                    &workbench["max_visits_per_stroke"],
                ),
                Setting::new(
                    "max_graph_nodes",
                    "Max graph nodes",
                    Integer(1, MAX_WORKBENCH_NODES as i64),
                    &workbench["max_graph_nodes"],
                ),
                Setting::new(
                    "approved_materials",
                    "Approved materials (blank allows all)",
                    Text,
                    &json!(wb_materials),
                ),
                Setting::new(
                    "approved_tiles",
                    "Approved tiles (blank allows all)",
                    Text,
                    &json!(wb_tiles),
                ),
            ],
        ),
        Page::new(
            "quality",
            "Performance",
            "Dynamic scaling reduces resolution before auto-drop lowers scene quality. In VR, Battery and Clarity aim for 72 Hz, Balanced for 90 and Performance for 120. A rate of 0 follows the mode.",
            vec![
                quality(
                    "preset",
                    "Quality",
                    options(&["Low", "Medium", "High", "Ultra"]),
                ),
                quality("resolution_scale", "Resolution scale", Number(0.25, 1.)),
                quality("dynamic_resolution", "Dynamic scale", Toggle),
                quality("min_scale", "Minimum scale", Number(0.25, 1.)),
                quality("target_ms", "Frame budget (ms)", Number(4., 100.)),
                quality("auto_drop", "Auto-drop quality", Toggle),
                quality(
                    "over_budget_frames",
                    "Over-budget frames",
                    Integer(15, 3600),
                ),
                quality("upscaler", "Upscaler", options(&["Spatial", "Taa", "Dlss"])),
                quality(
                    "dlss_mode",
                    "DLSS mode",
                    options(&[
                        "Auto",
                        "Dlaa",
                        "Quality",
                        "Balanced",
                        "Performance",
                        "UltraPerformance",
                    ]),
                ),
                quality("sharpness", "Sharpness", Number(0., 1.)),
                quality(
                    "vr_mode",
                    "VR graphics mode",
                    options(&["Default", "Battery", "Clarity", "Balanced", "Performance"]),
                ),
                quality("vr_refresh_hz", "VR refresh rate (Hz)", Integer(0, 360)),
                quality(
                    "vr_edges",
                    "Detail at the edges in VR",
                    options(&["Full", "Softer", "Softest"]),
                ),
            ],
        ),
        Page::new(
            "display",
            "Display",
            "Built games can use HDR on supported displays. The editor's Game view uses SDR.",
            vec![
                game(
                    "display",
                    "space",
                    "Output",
                    options(&["Sdr", "Hdr10", "Scrgb"]),
                ),
                game(
                    "display",
                    "peak_nits",
                    "Peak brightness (nits)",
                    Number(100., 10000.),
                ),
                game(
                    "display",
                    "paper_white_nits",
                    "Paper white (nits)",
                    Number(80., 10000.),
                ),
            ],
        ),
        Page::new(
            "sound",
            "Sound",
            "Master volume affects both music and effects. The saved mix applies the next time you play.",
            vec![
                game("sound", "master_volume", "Master (%)", Volume),
                game("sound", "music_volume", "Music (%)", Volume),
                game("sound", "sfx_volume", "Effects (%)", Volume),
            ],
        ),
        Page::new(
            "input",
            "Input actions",
            "Bindings can use keys, mouse buttons or gamepad controls. Try space, mouse:left, gamepad:south or gamepad:leftstickx-. Changes apply the next time you play.",
            vec![],
        ),
        Page::new(
            "systems",
            "Game systems",
            "Systems are script files, in Rust or another script language, that run once per fixed tick with no actor, after every actor's scripts, in run order. Name a new one and pick its language to make its file in assets/scripts/systems. Changes apply the next time you play.",
            system_fields(project),
        ),
        Page::new(
            "publishing",
            "App info",
            "Images outside the project are copied into assets when you apply. Leave this blank to use the Blockloom icon.",
            vec![Setting::new("icon", "Game icon", Text, &project["icon"])],
        ),
        Page::new(
            "android",
            "Android",
            "For Google Play, set a permanent application ID and increase the version code for every upload. Choose an upload key here or create one in Build. Leave the key blank for debug APKs. VR headset builds for Quest (APK) or Android XR (Play). Room surface requests require a Quest APK.",
            vec![
                Setting::new(
                    "applicationId",
                    "Application ID",
                    Text,
                    &android["application_id"],
                ),
                Setting::new(
                    "versionCode",
                    "Version code",
                    Integer(1, i64::from(u32::MAX)),
                    &android["version_code"],
                ),
                Setting::new(
                    "versionName",
                    "Version name",
                    Text,
                    &android["version_name"],
                ),
                Setting::new(
                    "orientation",
                    "Orientation",
                    options(&["Automatic", "Landscape", "Portrait"]),
                    &json!(android["orientation"].as_str().unwrap_or("Automatic")),
                ),
                Setting::new(
                    "keepScreenOn",
                    "Keep screen on",
                    Toggle,
                    &json!(android["keep_screen_on"] == true),
                ),
                Setting::new(
                    "allowBackup",
                    "Allow Android backup",
                    Toggle,
                    &json!(android["allow_backup"] != false),
                ),
                Setting::new("keystore", "Release key", Text, &android["keystore"]),
                Setting::new("keyAlias", "Key alias", Text, &android["key_alias"]),
                Setting::new("headset", "VR headset", Toggle, &android["headset"]),
                Setting::new(
                    "roomSurfaces",
                    "Allow room surface requests in VR",
                    Toggle,
                    &android["room_surfaces"],
                ),
            ],
        ),
    ];
    if project["world"]["mode"] == "TwoD" {
        pages.insert(1, checkpoint::enable_page(project));
    }
    let mut basics = Vec::new();
    let mut world = Vec::new();
    let schema = json!(registry::world_fields());
    for field in schema.as_array().into_iter().flatten() {
        let Some(name) = field["name"].as_str() else {
            continue;
        };
        if matches!(
            name,
            "mode" | "interface" | "director" | "environment" | "cloud_layers" | "soundscape"
        ) {
            continue;
        }
        let current = &project["world"][name];
        if field["type"] == "struct" {
            let mut fields = vec![];
            world_fields(&mut fields, field, current, name, "");
            if !fields.is_empty() {
                world.push(Page::new(
                    "world",
                    &label(field),
                    "Changes apply to the open scene.",
                    fields,
                ));
            }
        } else {
            world_fields(&mut basics, field, current, name, &label(field));
        }
    }
    pages.push(Page::new(
        "world",
        "Basics",
        "Changes apply to the open scene. Enter gravity as X, Y, Z.",
        basics,
    ));
    let mut soundscape = Page::new(
        "soundscape",
        "Soundscape",
        "These settings apply to the open scene. Set project volumes under Sound.",
        vec![],
    );
    for section in super::soundscape::SECTIONS {
        soundscape.search.push(' ');
        soundscape.search.push_str(section.search());
    }
    pages.push(soundscape);
    let mut director = Page::new(
        "director",
        "Director",
        "Insert time of day keys for sun, fog, clouds and exposure. Zero seconds freezes the clock.",
        vec![],
    );
    director
        .search
        .push_str(" tracks keyframes tangents dawn noon dusk midnight wind temperature");
    pages.push(director);
    pages.push(Page::new(
        "weather",
        "Weather presets",
        "Save a copy, edit its values and use it by name in a weather blend block.",
        vec![],
    ));
    if project["world"]["mode"] == "ThreeD" {
        let mut layers = Page::new(
            "layers",
            "Cloud layers",
            "Paint coverage on the tile. White adds cloud. Black clears the sky.",
            vec![],
        );
        layers
            .search
            .push_str(" brush eraser blur advect tint shadow coverage texture flow map wind");
        pages.push(layers);
    }
    pages.extend(world);
    let mut environment = Page::new(
        "environment",
        "Environment asset",
        "Share this scene's look with a .blockenv file. Choose one action, then Apply.",
        vec![],
    );
    if project["world"]["mode"] == "ThreeD" {
        environment.search.push_str(" bake cloud noise");
    }
    pages.push(environment);
    pages
}

fn systems_of(project: &Value) -> Vec<GameSystem> {
    serde_json::from_value(project["systems"].clone()).unwrap_or_default()
}

fn system_fields(project: &Value) -> Vec<Setting> {
    let systems = systems_of(project);
    let mut fields: Vec<Setting> = systems
        .iter()
        .enumerate()
        .map(|(i, system)| {
            Setting::new(
                &format!("system {i}"),
                &format!("Run {}", system.id),
                Kind::Toggle,
                &json!(system.enabled),
            )
        })
        .collect();
    if systems.len() > 1 {
        let order: Vec<&str> = systems.iter().map(|s| s.id.as_str()).collect();
        fields.push(Setting::new(
            "order",
            "Run order",
            Kind::Text,
            &json!(order.join(", ")),
        ));
    }
    fields.push(Setting::new("new", "New system", Kind::Text, &Value::Null));
    let languages = Language::every()
        .iter()
        .map(|language| {
            (
                language.extension().to_string(),
                language.name().to_string(),
            )
        })
        .collect();
    fields.push(Setting::new(
        "new language",
        "New system's language",
        Kind::Choice(languages),
        &json!(Language::Rust.extension()),
    ));
    fields
}

/// The Systems page's edits: one whole-list set for toggles and order, then a
/// new system at the end.
fn system_commands(
    changes: &BTreeMap<String, Value>,
    project: &Value,
) -> Result<Vec<Command>, String> {
    let before = systems_of(project);
    let mut systems = before.clone();
    for (i, system) in systems.iter_mut().enumerate() {
        if let Some(on) = changes.get(&format!("system {i}")).and_then(Value::as_bool) {
            system.enabled = on;
        }
    }
    if let Some(order) = changes.get("order").and_then(Value::as_str) {
        let ids: Vec<&str> = order
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        let mut reordered = Vec::with_capacity(systems.len());
        for id in &ids {
            let Some(at) = systems.iter().position(|s| s.id == *id) else {
                return Err(format!(
                    "Run order: \"{id}\" isn't a system. List each system once."
                ));
            };
            reordered.push(systems.remove(at));
        }
        if !systems.is_empty() {
            return Err("Run order: list each system once.".into());
        }
        systems = reordered;
    }
    let mut commands = vec![];
    if systems != before {
        commands.push(("set_systems", json!({"systems": systems})));
    }
    if let Some(id) = changes
        .get("new")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if before.iter().any(|s| s.id == id) {
            return Err(format!(
                "New system: \"{id}\" is taken. Choose another name."
            ));
        }
        let language = changes
            .get("new language")
            .and_then(Value::as_str)
            .filter(|language| *language != Language::Rust.extension());
        commands.push(match language {
            Some(language) => ("create_system", json!({"id": id, "language": language})),
            None => ("create_system", json!({"id": id})),
        });
    }
    Ok(commands)
}

pub(super) fn commands(
    page: &Page,
    project: &Value,
    folder: &Path,
) -> Result<Vec<Command>, String> {
    let mut changes = BTreeMap::new();
    for field in &page.fields {
        if field.initial != field.draft && page.visible(&field.key) {
            changes.insert(field.key.clone(), field.value()?);
        }
    }
    if changes.is_empty() {
        return Ok(Vec::new());
    }
    let merge = |mut group: Value| {
        for (k, v) in &changes {
            group[k] = v.clone()
        }
        group
    };
    let command = match page.group {
        "checkpoint_enable" | "checkpoint" | "checkpoint_script" => {
            checkpoint::command(page, project, changes, folder)?
        }
        "project" => {
            let scene = &changes["default_scene"];
            if !project["scenes"]
                .as_array()
                .is_some_and(|scenes| scenes.iter().any(|s| s["id"] == *scene))
            {
                return Err("That scene was removed. Reopen project settings.".into());
            }
            ("set_default_scene", json!({"sceneId":scene}))
        }
        "multiplayer" => multiplayer::command(page, project, changes)?,
        "workbench" => {
            let base = serde_json::from_value::<WorkbenchSettings>(project["workbench"].clone())
                .unwrap_or_default();
            let mut next = json!(base);
            for (k, v) in &changes {
                match k.as_str() {
                    "approved_materials" => {
                        let list: Vec<String> = v
                            .as_str()
                            .unwrap_or_default()
                            .split(',')
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                            .collect();
                        next["approved_materials"] = json!(list);
                    }
                    "approved_tiles" => {
                        let mut tiles = Vec::new();
                        for part in v
                            .as_str()
                            .unwrap_or_default()
                            .split(',')
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                        {
                            let tile = part.parse::<i32>().map_err(|_| {
                                "Approved tiles: enter whole tile indices separated by commas."
                                    .to_string()
                            })?;
                            tiles.push(tile);
                        }
                        next["approved_tiles"] = json!(tiles);
                    }
                    _ => next[k] = v.clone(),
                }
            }
            let parsed: WorkbenchSettings =
                serde_json::from_value(next.clone()).map_err(|e| e.to_string())?;
            parsed.validate()?;
            ("set_workbench", json!({"settings": parsed}))
        }
        "quality" | "display" | "sound" => {
            let base = &project["settings"][page.group];
            let next = merge(if base.is_null() {
                json!(GameSettings::default())[page.group].clone()
            } else {
                base.clone()
            });
            match page.group {
                "quality" if next["min_scale"].as_f64() > next["resolution_scale"].as_f64() => {
                    return Err("Minimum scale must be at or below the resolution scale.".into());
                }
                "quality" => ("set_quality", json!({"quality":next})),
                "display" if next["paper_white_nits"].as_f64() > next["peak_nits"].as_f64() => {
                    return Err("Paper white must be at or below peak brightness.".into());
                }
                "display" => ("set_display_output", json!({"display":next})),
                _ => ("set_sound_mixer", json!({"mixer":next})),
            }
        }
        "systems" => return system_commands(&changes, project),
        "publishing" => {
            let path = changes["icon"].as_str().unwrap_or_default();
            if external_image(path) {
                return Ok(vec![("import_project_icon", json!({"path":path}))]);
            }
            if !path.is_empty()
                && (Path::new(path).is_absolute()
                    || assets::kind_of(path) != assets::AssetKind::Image
                    || !assets::resolve(folder, path).is_some_and(|p| p.is_file()))
            {
                return Err("Choose an image file that exists.".into());
            }
            ("set_project_icon", json!({"path":path}))
        }
        "android" => {
            if let Some(id) = changes
                .get("applicationId")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                android::validate_application_id(id)?;
            }
            if let Some(path) = changes.get("keystore").and_then(Value::as_str) {
                if path.is_empty() {
                    changes.insert("keyAlias".into(), json!(""));
                } else if !Path::new(path).is_file() {
                    return Err("Choose a release key file that exists.".into());
                }
            }
            ("set_android_settings", json!(changes))
        }
        "world" => {
            if let Some(asset) = changes.get("lighting.asset") {
                if changes.len() != 1 {
                    return Err(
                        "Apply the lighting asset separately from changes to its settings.".into(),
                    );
                }
                let scene = project["active_scene"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .ok_or("Select a scene and reopen Project settings.")?;
                let path = asset.as_str().unwrap_or_default();
                if !path.is_empty() {
                    assets::read_lighting(folder, path).map_err(
                        |_| "Cannot load this lighting asset: choose a valid project file.",
                    )?;
                }
                return Ok(vec![(
                    "set_scene_lighting_asset",
                    json!({"sceneId":scene,"path":path}),
                )]);
            }
            let mut world: World =
                serde_json::from_value(project["world"].clone()).map_err(|e| e.to_string())?;
            let mut commands = vec![];
            for (key, value) in changes {
                world = registry::set_world_property(&world, &key, value.clone())?;
                commands.push((
                    "set_property",
                    json!({"target":"world","path":key,"value":value}),
                ));
            }
            return Ok(commands);
        }
        _ => unreachable!(),
    };
    Ok(vec![command])
}

pub(super) fn external_image(path: &str) -> bool {
    Path::new(path).is_absolute()
        && assets::kind_of(path) == assets::AssetKind::Image
        && Path::new(path).is_file()
}
