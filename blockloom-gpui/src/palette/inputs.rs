//! Project names shared by palette drafts and placed blocks.
mod presets;
mod properties;

use blockstitch_view::rows::{Argument, Arguments, Choice, Input, Suggestions};
use serde_json::Value;
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

pub(super) type Set = BTreeSet<String>;
#[derive(Default, PartialEq)]
struct Names {
    layers: Vec<String>,
    three_d: bool,
    checkpoint_bridge: bool,
    checkpoint_scene: bool,
    selected: String,
    groups: BTreeMap<&'static str, Set>,
    fields: BTreeMap<String, Set>,
    variables: BTreeMap<(String, String), String>,
    properties: BTreeMap<String, Set>,
    attachments: BTreeMap<String, Set>,
    #[cfg(not(target_arch = "wasm32"))]
    references: super::assets::References,
}

#[derive(Clone, Default)]
pub(crate) struct Inputs {
    names: Rc<RefCell<Names>>,
    details: Rc<RefCell<BTreeMap<String, bool>>>,
    #[cfg(not(target_arch = "wasm32"))]
    files: Rc<RefCell<super::assets::Assets>>,
    #[cfg(not(target_arch = "wasm32"))]
    reload_files: Rc<std::cell::Cell<bool>>,
}

fn list(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}
fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
fn choice(value: &str, label: &str) -> Choice {
    Choice {
        value: value.into(),
        label: label.into(),
    }
}
fn options(values: &[&str]) -> Vec<Choice> {
    values.iter().map(|s| choice(s, s)).collect()
}

impl Inputs {
    pub fn three_d(&self) -> bool {
        self.names.borrow().three_d
    }
    pub fn checkpoint_bridge(&self) -> bool {
        self.names.borrow().checkpoint_bridge
    }
    pub fn checkpoint_scene(&self) -> bool {
        self.names.borrow().checkpoint_scene
    }
    pub fn set_mix(&self, id: &str, expanded: bool) {
        self.details.borrow_mut().insert(id.into(), expanded);
    }

    pub fn expanded(&self, id: &str, ins: &Value) -> bool {
        self.details.borrow().get(id).copied().unwrap_or_else(|| {
            ins["volume"]["value"].as_f64() != Some(100.)
                || ins["pitch"]["value"].as_f64() != Some(1.)
                || ins["loop"] == true
                || ins["bus"] != "Sfx"
        })
    }

    pub fn arguments(&self) -> Arguments {
        let inputs = self.clone();
        Arguments(Rc::new(move |owner, i| inputs.argument(owner, i)))
    }

    fn argument(&self, owner: &Value, i: usize) -> Argument {
        let mut ui = Argument::default();
        let op = text(&owner["op"]);
        let arg = &owner["args"][i];
        let old_map = op == "TileAt" && list(&owner["args"]).count() == 3;
        if old_map && i == 2 {
            ui.infix = Some("on map".into());
        }
        if !self.three_d() {
            // Never conceal an expression or an older project's nonzero depth.
            ui.hidden = match (op, i) {
                ("RayHit" | "RayDistance", 2 | 5) | ("CircleHit" | "TileAt", 2) if !old_map => {
                    arg["kind"] == "Number" && arg["value"].as_f64() == Some(0.)
                }
                ("MyRotation", 0) | ("AngularVelocity", 1) => {
                    arg["kind"] == "Text" && arg["value"] == "Z"
                }
                _ => false,
            };
            if matches!(
                (op, i),
                ("MyPosition" | "MyLocalPosition" | "CameraPosition", 0)
                    | ("ActorPosition" | "ActorLocalPosition" | "Velocity", 1)
            ) && arg["value"] != "Z"
            {
                ui.options = Some(vec![choice("X", "x"), choice("Y", "y")]);
            }
        }
        if arg["kind"] == "Text" && arg["value"] == "" {
            ui.placeholder = match (op, i) {
                ("ActorCount", 0) => "all actors",
                ("Touching", 0) => "anything",
                ("DistanceTo" | "ActorPosition" | "ActorLocalPosition", 0) => "actor",
                ("UiValue" | "UiText" | "UiShown" | "UiExists" | "UiSelectedIndex", 0) => "element",
                ("ComponentField", 0) => "component",
                ("ComponentField", 1) => "field",
                ("SoundPlaying", 0) => "sound",
                ("JointNumber", 1) => "joint",
                ("TileAt", 2 | 3) => "any",
                (
                    "IsGrounded" | "IsTrigger" | "CollisionLayer" | "Mass" | "Velocity"
                    | "AngularVelocity" | "CastsShadows" | "Underwater" | "RoomContaining"
                    | "MoistureOf" | "HasSprouted",
                    0,
                ) => "myself",
                _ => return ui,
            }
            .to_owned()
            .into();
        }
        ui
    }

    pub fn provider(&self) -> Suggestions {
        let inputs = self.clone();
        Suggestions(Rc::new(move |owner, field| inputs.choices(owner, field)))
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn files_changed(&self) -> bool {
        self.reload_files.get()
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn references(&self) -> super::assets::References {
        self.reload_files.set(false);
        self.names.borrow().references.clone()
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn set_files(&self, assets: super::assets::Assets) -> bool {
        if assets == *self.files.borrow() {
            return false;
        }
        self.files.replace(assets);
        true
    }

    #[cfg(target_arch = "wasm32")]
    pub fn sync_web(&self, p: &blockloom_core::project::Project, selected: &str) -> bool {
        use serde_json::json;
        let sounds: Vec<_> = p
            .plugin_resources
            .iter()
            .filter(|r| r.plugin == "com.blockworked.loom" && r.type_id == "Library")
            .filter_map(|r| r.payload.as_object())
            .flatten()
            .filter(|(id, _)| id.starts_with("audio-"))
            .map(|(_, e)| &e["name"])
            .collect();
        let scenes: Vec<_> = p
            .scenes
            .iter()
            .map(|s| json!({"name":s.name,"id":s.id}))
            .collect();
        let actors: Vec<_> = p
            .actors
            .iter()
            .map(|a| {
                json!({
                    "id":a.id,"name":a.name,"components":a.components,"strands":a.graph.strands,"variables":a.graph.variables
                })
            })
            .collect();
        self.sync(&json!({
            "actors":actors,"scenes":scenes,"active_scene":p.active_scene,"library_sounds":sounds,
            "physics":{"layers":{"names":p.physics.layers.names}},
            "localization":p.localization, "globals":p.globals,
            "world":{"mode":p.world.mode,"interface":p.world.interface,"screens":p.world.screens,
                "cutscenes":p.world.cutscenes,"director":{"presets":p.world.director.presets}},
            "settings":{"input":p.settings.input,"screens":p.settings.screens}
        }),selected)
    }

    pub fn sync(&self, project: &Value, selected: &str) -> bool {
        let mut names = Names {
            layers: super::layer_names(project),
            three_d: project["world"]["mode"] == "ThreeD",
            checkpoint_bridge: project["checkpoint"]["scenario"] == "Bridge",
            checkpoint_scene: project["checkpoint"]["scenario"] == "Scene",
            ..Default::default()
        };
        for definition in list(&project["globals"]) {
            let key = text(&definition["name"]);
            names
                .variables
                .insert((String::new(), key.into()), format!("{key} (shared)"));
        }
        for actor in list(&project["actors"]) {
            let name = text(&actor["name"]);
            names.add("actors", name);
            for definition in list(&actor["variables"]) {
                let key = text(&definition["name"]);
                names.variables.insert(
                    (text(&actor["id"]).into(), key.into()),
                    format!("{key} ({name})"),
                );
            }
            let me = actor["id"] == selected;
            if me {
                names.selected = name.into();
            }
            let mut joint = 0;
            for c in list(&actor["components"]) {
                let tag = text(&c["component"]);
                match tag {
                    "Room" => names.add("rooms", name),
                    "Look" if c["visual"]["shape"] == "Tilemap" => names.add("maps", name),
                    "Parallax" => names.add("parallax", name),
                    "Volume" => names.add("volumes", name),
                    "Moisture" => names.add("plants", name),
                    _ => {}
                }
                if !matches!(
                    tag,
                    "Custom" | "Plugin" | "Script" | "Prefab" | "Parent" | ""
                ) {
                    let paths = names.properties.entry(name.into()).or_default();
                    collect_paths(c, tag, paths, 0);
                }
                if !me {
                    continue;
                }
                if tag == "Custom" {
                    let component = text(&c["name"]);
                    names.add("custom", component);
                    names.add("attached", component);
                    names.fields.insert(
                        component.into(),
                        list(&c["fields"])
                            .map(|f| text(&f["name"]).into())
                            .collect(),
                    );
                } else if !matches!(tag, "Place" | "Script" | "Prefab") {
                    names.add("attached", tag);
                }
                if tag == "Constraint" {
                    joint += 1;
                    let label = text(&c["constraint"]["name"]);
                    names.add(
                        "joints",
                        &if label.is_empty() {
                            joint.to_string()
                        } else {
                            label.to_owned()
                        },
                    );
                }
                if tag != "Animation" {
                    continue;
                }
                let animation = &c["animation"];
                #[cfg(not(target_arch = "wasm32"))]
                {
                    names.references.rig = text(&animation["rig"]).into();
                }
                for state in list(&animation["states"]) {
                    for transition in list(&state["transitions"]) {
                        if transition["when"]["kind"] == "Trigger" {
                            names.add("triggers", text(&transition["when"]["name"]));
                        }
                    }
                }
                for tint in list(&animation["slot_tints"]) {
                    names.add("slots", text(&tint["slot"]));
                }
                for clip in list(&c["animation"]["clips"]) {
                    names.add("clips", text(&clip["name"]));
                    for marker in list(&clip["markers"]) {
                        names.add("markers", text(&marker["name"]));
                    }
                }
                for layer in list(&c["animation"]["layers"]) {
                    names.add("layers", text(&layer["name"]));
                }
            }
            for strand in list(&actor["strands"]) {
                names.scan(strand);
            }
        }
        let world = &project["world"];
        for sound in list(&project["library_sounds"]) {
            names.add("sounds", text(sound));
        }
        for s in list(&project["scenes"]) {
            names.add("scenes", text(&s["name"]));
            if project["active_scene"] != s["id"] {
                names.add("destinations", text(&s["name"]));
            }
        }
        for s in list(&world["cutscenes"]) {
            names.add("cutscenes", text(&s["name"]));
            for key in list(&s["signals"]) {
                names.add("signals", text(&key["name"]));
            }
        }
        for a in list(&project["settings"]["input"]["actions"]) {
            names.add("actions", text(&a["name"]));
        }
        for s in list(&project["settings"]["screens"]).chain(list(&world["screens"])) {
            let path = text(&s["screen"]);
            names.add("screens", blockloom_core::ui_layers::screen_name(path));
            #[cfg(not(target_arch = "wasm32"))]
            if !path.is_empty() {
                names.references.screens.insert(path.into());
            }
        }
        for name in ["Clear", "Overcast", "Storm", "Sunset", "Night"] {
            names.add("weather", name);
        }
        for s in list(&world["director"]["presets"]) {
            names.add("weather", text(&s["name"]));
        }
        names.nodes(&world["interface"]["nodes"]);
        let localization = &project["localization"];
        names.add("languages", text(&localization["default_language"]));
        for (key, translations) in localization["strings"].as_object().into_iter().flatten() {
            names.add("keys", key);
            for language in translations.as_object().into_iter().flat_map(|o| o.keys()) {
                names.add("languages", language);
            }
        }
        if names == *self.names.borrow() {
            return false;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if names.references != self.names.borrow().references {
            self.reload_files.set(true);
        }
        self.names.replace(names);
        true
    }

    // A unique, real name makes a useful first draft. Several matches leave
    // the slot open so the author can choose. Edited drafts belong to GPUI.
    pub fn prefill(&self, config: &mut blockstitch_view::palette::Config) {
        let names = self.names.borrow();
        properties::prefill(&names, config);
        let only = |group: &str| {
            names
                .groups
                .get(group)
                .filter(|set| set.len() == 1)
                .and_then(|set| set.first())
                .cloned()
                .unwrap_or_default()
        };
        for (kind, key, group) in [
            ("SwitchScene", "scene", "destinations"),
            ("PlayCutscene", "cutscene", "cutscenes"),
            ("PlayAnimation", "clip", "clips"),
            ("FireAnimationTrigger", "name", "triggers"),
            ("SetParallax", "layer", "parallax"),
            ("PaintTile", "map", "maps"),
            ("OpenScreen", "screen", "screens"),
            ("CloseScreen", "screen", "screens"),
            ("SetUiProp", "element", "widgets"),
            ("BindUi", "element", "widgets"),
            ("SetUiItems", "element", "widgets"),
            ("ScrollUi", "element", "widgets"),
            ("SetElementTheme", "element", "widgets"),
            ("HideElement", "element", "widgets"),
            ("DeleteElement", "element", "widgets"),
            ("FocusElement", "element", "widgets"),
        ] {
            if let Some(fields) = config.prefabs.get_mut(kind) {
                fields[key]["value"] = only(group).into();
            }
        }
        for kind in ["WhenUiEvent", "WhenUiClicked", "WhenUiChanged"] {
            if let Some(fields) = config.prefabs.get_mut(kind) {
                fields["element"] = only("widgets").into();
            }
        }
        for (kind, key) in [
            ("SetRigSlot", "slot"),
            ("SetRigSlot", "attachment"),
            ("SetSlotTint", "slot"),
            ("SetIkTarget", "constraint"),
        ] {
            if let Some(fields) = config.prefabs.get_mut(kind) {
                fields[key]["value"] = "".into();
            }
        }
    }

    fn choices(&self, owner: &Value, input: Input<'_>) -> Vec<Choice> {
        let n = self.names.borrow();
        let ty = text(&owner["type"]);
        let op = text(&owner["op"]);
        let mut group = match input {
            Input::Text(key) => match (ty, key) {
                ("WhenCollision", "with") => return n.blank("actors", "anything"),
                ("CreateClone", "of") => return n.blank("actors", "myself"),
                ("WhenSprouts", "actor") => return n.blank("plants", "myself"),
                ("PointTowards", "target") => {
                    let mut out = vec![choice("mouse", "the mouse")];
                    out.extend(n.get("actors"));
                    return out;
                }
                ("WhenMessage" | "Broadcast", "name") => "messages",
                ("WhenTestRuns", "name") => "tests",
                ("WhenPlayerJoins" | "WhenPlayerLeaves", "player") => {
                    let mut out = vec![choice("", "any guest")];
                    out.extend((2..=8).map(|i| choice(&i.to_string(), &format!("Player {i}"))));
                    return out;
                }
                ("AttachComponent" | "DetachComponent", "component") => {
                    return properties::components(&n, ty == "AttachComponent");
                }
                ("SetComponentField", "component") => "custom",
                ("SetComponentField", "field") => {
                    return n
                        .fields
                        .get(text(&owner["component"]))
                        .map(choices)
                        .unwrap_or_default();
                }
                (_, "action") => "actions",
                (_, "joint") => "joints",
                (_, "room") => return n.blank("rooms", "any room"),
                (_, "clip") => return n.blank("clips", "any animation"),
                (_, "marker") => return n.blank("markers", "any marker"),
                (_, "signal") => return n.blank("signals", "any signal"),
                (_, "weather") => return n.blank("weather", "any weather"),
                (_, "element") => "elements",
                _ => return vec![],
            },
            Input::Slot(field) => match field {
                "SceneName" => "scenes",
                "SceneTransition" => return options(&["none", "fade", "wipe", "circle"]),
                "CutsceneName" => "cutscenes",
                "FadeColor" => return options(&["black", "white", "none"]),
                "ColorText" | "TweenColor" | "SlotColor" => return colors(),
                "RenderSettingValue" => {
                    return match text(&owner["setting"]) {
                        "Quality" => options(&["Low", "Medium", "High", "Ultra"]),
                        "Upscaler" => options(&["Spatial", "Taa", "Dlss"]),
                        "DlssMode" => options(&[
                            "Auto",
                            "Dlaa",
                            "Quality",
                            "Balanced",
                            "Performance",
                            "UltraPerformance",
                        ]),
                        _ => vec![],
                    };
                }
                "VolumeTarget" => "volumes",
                "MoistureActor" => "plants",
                "TileMap" => "maps",
                "BlendWeatherName" => "weather",
                "ParallaxLayer" => "parallax",
                "AnimClip" => "clips",
                "AnimTrigger" => "triggers",
                "RigSlot" => "slots",
                "IkConstraint" => "ik",
                "RigAttachment" => {
                    let slot = text(&owner["slot"]["value"]);
                    let items = n.attachments.get(slot).cloned().unwrap_or_default();
                    #[cfg(not(target_arch = "wasm32"))]
                    if let Some(options) = self.files.borrow().slots.get(slot) {
                        return choices(&items.union(options).cloned().collect());
                    }
                    return choices(&items);
                }
                "SoundAsset" => "sounds",
                "SoundTarget" => return n.blank("actors", "myself"),
                "FractureTarget" | "DeleteTarget" => {
                    let mut choices = vec![choice("myself", "myself")];
                    choices.extend(n.get("actors"));
                    return choices;
                }
                "ParentTarget" => {
                    let mut options = n.blank("actors", "detach from parent");
                    options.retain(|c| c.value.is_empty() || c.value != n.selected);
                    return options;
                }
                "ActionName" => "actions",
                "ActionBinding" => return bindings(),
                "UiTarget" if matches!(ty, "OpenScreen" | "CloseScreen") => "screens",
                "UiTarget" | "UiParent" => "elements",
                "UiContent" if ty == "ShowImage" => "images",
                "UiPropValue" if ty == "SetElementTheme" || owner["prop"] == "Theme" => {
                    return blockloom_core::ui::UiTheme::ALL
                        .iter()
                        .map(|theme| choice(theme.name(), theme.name()))
                        .collect();
                }
                "UiPropValue" => {
                    return match text(&owner["prop"]) {
                        "TextColor" | "Background" => colors(),
                        "Visible" | "Enabled" | "Modal" => options(&["true", "false"]),
                        "WorldActor" => n.blank("actors", "screen position"),
                        "Allow" => blockloom_core::ui::UiAllow::ALL
                            .iter()
                            .map(|allow| choice(allow.name(), allow.name()))
                            .collect(),
                        _ => presets::for_slot(field, owner, &n),
                    };
                }
                "LanguageName" => "languages",
                "SaveSlotName" => "saves",
                _ if field.starts_with("PluginArg:") => {
                    let Ok(i) = field[10..].parse() else {
                        return vec![];
                    };
                    let choices = n.verb(owner, text(&owner["verb"]), i, 0);
                    if choices.is_empty() {
                        return presets::for_slot(field, owner, &n);
                    }
                    return choices;
                }
                _ => return presets::for_slot(field, owner, &n),
            },
            Input::Argument(i) => match (op, i) {
                ("Verb", i) if i > 0 => {
                    return n.verb(owner, text(&owner["args"][0]["value"]), i - 1, 1);
                }
                (name, i) if name.starts_with("VerbRead:") => {
                    return n.verb(owner, &name[9..], i, 0);
                }
                ("ActorPosition" | "ActorLocalPosition", 0) => "actors",
                ("ActorCount", 0) => return n.blank("actors", "all actors"),
                ("Touching", 0) => return n.blank("actors", "anything"),
                ("DistanceTo", 0) => {
                    let mut actors = vec![choice("mouse", "the mouse")];
                    actors.extend(n.get("actors"));
                    return actors;
                }
                (
                    "Mass" | "IsGrounded" | "IsTrigger" | "CollisionLayer" | "Velocity"
                    | "AngularVelocity" | "CastsShadows" | "Underwater" | "RoomContaining",
                    0,
                ) => return n.blank("actors", "myself"),
                ("HasSprouted" | "MoistureOf", 0) => return n.blank("plants", "myself"),
                ("ComponentField", 0) => "custom",
                ("ComponentField", 1) => {
                    return n
                        .fields
                        .get(text(&owner["args"][0]["value"]))
                        .map(choices)
                        .unwrap_or_default();
                }
                ("UiValue" | "UiText" | "UiShown" | "UiExists" | "UiSelectedIndex", 0) => {
                    "elements"
                }
                ("SoundPlaying", 0) => "sounds",
                ("TileAt", 3) => return n.blank("maps", "any map"),
                ("TileAt", 2) if list(&owner["args"]).count() == 3 => {
                    return n.blank("maps", "any map");
                }
                ("ActionDown" | "ActionValue" | "ActionPressed" | "ActionReleased", 0) => "actions",
                ("LocalizedText", 0) => "keys",
                ("ParticleEventPosition", 1) => {
                    return options(if n.three_d {
                        &["X", "Y", "Z"]
                    } else {
                        &["X", "Y"]
                    });
                }
                ("JointNumber", 1) => "joints",
                _ => return vec![],
            },
        };
        if matches!(group, "volumes" | "maps" | "plants" | "rooms" | "parallax")
            && !n.groups.contains_key(group)
        {
            group = "actors";
        }
        #[cfg(not(target_arch = "wasm32"))]
        if matches!(group, "sounds" | "images" | "slots" | "ik" | "elements") {
            let files = self.files.borrow();
            let mut all = n.groups.get(group).cloned().unwrap_or_default();
            match group {
                "sounds" => all.extend(files.sounds.iter().cloned()),
                "images" => all.extend(files.images.iter().cloned()),
                "slots" => all.extend(files.slots.keys().cloned()),
                "ik" => all.extend(files.ik.iter().cloned()),
                "elements" => all.extend(files.elements.iter().cloned()),
                _ => unreachable!(),
            }
            return if matches!(group, "sounds" | "images") {
                asset_choices(&all)
            } else {
                choices(&all)
            };
        }
        n.get(group)
    }
}

fn bindings() -> Vec<Choice> {
    let keys = |name| {
        super::reporter(name)
            .and_then(|op| op.enum_arg)
            .map(|a| a.options)
            .unwrap_or_default()
    };
    let mut out = vec![choice("space", "Space")];
    for button in blockloom_core::input::MOUSE_BUTTONS {
        out.push(choice(
            &format!("mouse:{button}"),
            &format!("Mouse {button}"),
        ));
    }
    out.push(choice("mouse:deltax", "Mouse movement X"));
    out.push(choice("mouse:deltay", "Mouse movement Y"));
    for kind in ["GamepadButtonDown", "GamepadAxis"] {
        for option in keys(kind) {
            out.push(choice(
                &format!("gamepad:{}", option.value),
                &format!("Controller {}", option.label),
            ));
        }
    }
    out.extend(keys("KeyDown").into_iter().filter(|c| c.value != "space"));
    out
}

fn choices(names: &Set) -> Vec<Choice> {
    names.iter().map(|s| choice(s, s)).collect()
}

// Hide folders for unique file names. Save the project-relative path,
// including when two files would otherwise look identical in the picker.
#[cfg(not(target_arch = "wasm32"))]
fn asset_choices(paths: &Set) -> Vec<Choice> {
    let mut counts = BTreeMap::new();
    let files = paths
        .iter()
        .map(|path| (path, path.rsplit('/').next().unwrap_or(path)));
    for (_, file) in files.clone() {
        *counts.entry(file).or_insert(0) += 1;
    }
    files
        .map(|(path, file)| choice(path, if counts[file] == 1 { file } else { path }))
        .collect()
}

pub(super) fn colors() -> Vec<Choice> {
    [
        ("#FFFFFF", "White"),
        ("#151922", "Black"),
        ("#E84545", "Red"),
        ("#FFAB19", "Orange"),
        ("#FFE347", "Yellow"),
        ("#36BF69", "Green"),
        ("#25C9CC", "Teal"),
        ("#4C97FF", "Blue"),
        ("#8954E8", "Purple"),
        ("#FF71B6", "Pink"),
    ]
    .into_iter()
    .map(|(hex, name)| choice(hex, &format!("{name}  {hex}")))
    .collect()
}

fn collect_paths(value: &Value, prefix: &str, out: &mut Set, depth: usize) {
    if depth >= 4 {
        return;
    }
    for (key, v) in value.as_object().into_iter().flatten() {
        if matches!(key.as_str(), "component" | "id" | "uuid") {
            continue;
        }
        let path = format!("{prefix}.{key}");
        if v.is_object() {
            collect_paths(v, &path, out, depth + 1);
        } else if v.is_boolean() || v.is_number() || v.is_string() {
            out.insert(path);
        }
    }
}

impl Names {
    fn add(&mut self, group: &'static str, name: &str) {
        if !name.trim().is_empty() {
            self.groups.entry(group).or_default().insert(name.into());
        }
    }
    fn get(&self, group: &str) -> Vec<Choice> {
        self.groups.get(group).map(choices).unwrap_or_default()
    }
    fn blank(&self, group: &str, label: &str) -> Vec<Choice> {
        let mut out = vec![choice("", label)];
        out.extend(self.get(group));
        out
    }
    fn nodes(&mut self, nodes: &Value) {
        for node in list(nodes) {
            self.add("elements", text(&node["name"]));
            self.add("widgets", text(&node["name"]));
            self.nodes(&node["children"]);
        }
    }
    fn scan(&mut self, node: &Value) {
        match node {
            Value::Object(o) => {
                match text(&node["type"]) {
                    "WhenMessage" | "Broadcast" => self.add("messages", text(&node["name"])),
                    "WhenTestRuns" => self.add("tests", text(&node["name"])),
                    "SwitchSaveSlot" | "DeleteSaveSlot" => {
                        self.add("saves", text(&node["slot"]["value"]))
                    }
                    "BindAction" => self.add("actions", text(&node["action"]["value"])),
                    "FireAnimationTrigger" => self.add("triggers", text(&node["name"]["value"])),
                    "SetIkTarget" => self.add("ik", text(&node["constraint"]["value"])),
                    "SetRigSlot" | "SetSlotTint" => {
                        let slot = text(&node["slot"]["value"]);
                        self.add("slots", slot);
                        let item = text(&node["attachment"]["value"]);
                        if !slot.is_empty() && !item.is_empty() {
                            self.attachments
                                .entry(slot.into())
                                .or_default()
                                .insert(item.into());
                        }
                    }
                    _ => {}
                }
                self.add("sounds", text(&node["sound"]["value"]));
                self.add("elements", text(&node["element"]["value"]));
                for child in o.values().filter(|v| v.is_array() || v.is_object()) {
                    self.scan(child);
                }
            }
            Value::Array(a) => {
                for child in a {
                    self.scan(child);
                }
            }
            _ => {}
        }
    }
    fn verb(&self, owner: &Value, name: &str, i: usize, offset: usize) -> Vec<Choice> {
        let Some(arg) = blockloom_core::verbs::find(name).and_then(|s| s.args.get(i)) else {
            return vec![];
        };
        if arg.ty == blockloom_core::verbs::ArgType::Actor {
            let mut out = options(&["myself"]);
            out.extend(self.get("actors"));
            return out;
        }
        match arg.name {
            "property" if matches!(name, "property" | "set_property") => {
                let target = text(&owner["args"][offset + 1]["value"]);
                let target = if matches!(target, "" | "myself" | "me") {
                    &self.selected
                } else {
                    target
                };
                self.properties
                    .get(target)
                    .map(|paths| properties::paths(paths, name == "set_property"))
                    .unwrap_or_default()
            }
            "value" if name == "set_property" => properties::values(owner, self),
            "screen" => self.get("screens"),
            "clip" => self.get("clips"),
            "layer" => self.get("layers"),
            _ => vec![],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn flat_reporters_hide_only_unused_coordinates_and_preserve_old_maps() {
        let inputs = Inputs::default();
        let mut ray = json!({"op":"RayHit","args":[null,null,{"kind":"Number","value":0},null,null,{"kind":"Op","op":"MyPosition"}]});
        assert!(inputs.argument(&ray, 2).hidden);
        assert!(!inputs.argument(&ray, 5).hidden);
        ray["args"][2]["value"] = json!(10);
        assert!(!inputs.argument(&ray, 2).hidden);
        let map = json!({"op":"TileAt","args":[null,null,{"kind":"Text","value":""}]});
        let ui = inputs.argument(&map, 2);
        assert!(!ui.hidden);
        assert_eq!(ui.infix.as_deref(), Some("on map"));
        assert_eq!(inputs.choices(&map, Input::Argument(2))[0].label, "any map");
        inputs.sync(&json!({"world":{"mode":"ThreeD"}}), "");
        ray["args"][2]["value"] = json!(0);
        assert!(!inputs.argument(&ray, 2).hidden);
    }

    #[test]
    fn asset_picker_shows_short_names_without_losing_paths_or_hiding_duplicates() {
        let inputs = Inputs::default();
        let sound = json!({"op":"SoundPlaying"});
        let names = || inputs.choices(&sound, Input::Argument(0));
        assert!(names().is_empty());
        let mut files = super::super::assets::Assets::default();
        files.sounds.extend([
            "assets/bounce.wav".into(),
            "assets/hit.wav".into(),
            "assets/cave/hit.wav".into(),
        ]);
        assert!(inputs.set_files(files));
        assert_eq!(
            names(),
            vec![
                choice("assets/bounce.wav", "bounce.wav"),
                choice("assets/cave/hit.wav", "assets/cave/hit.wav"),
                choice("assets/hit.wav", "assets/hit.wav")
            ]
        );
        assert!(inputs.set_files(Default::default()));
        assert!(names().is_empty());
    }

    #[test]
    fn draft_names_are_real_or_left_for_the_author_to_choose() {
        let inputs = Inputs::default();
        let mut config = super::super::CATALOG.palette.clone();
        inputs.sync(&json!({"active_scene":"a","scenes":[{"id":"a","name":"Lobby"},{"id":"b","name":"Forest"}],
            "world":{"interface":{"nodes":[{"name":"Shop"}]}}}),"");
        inputs.prefill(&mut config);
        assert_eq!(config.prefabs["SwitchScene"]["scene"]["value"], "Forest");
        assert_eq!(config.prefabs["WhenUiClicked"]["element"], "Shop");
        assert_eq!(config.prefabs["SetUiProp"]["element"]["value"], "Shop");
        assert_eq!(config.prefabs["PlayAnimation"]["clip"]["value"], "");
        inputs.sync(
            &json!({"world":{"interface":{"nodes":[{"name":"Menu"},{"name":"Score"}]}}}),
            "",
        );
        inputs.prefill(&mut config);
        assert_eq!(config.prefabs["WhenUiClicked"]["element"], "");
        assert_eq!(config.prefabs["SwitchScene"]["scene"]["value"], "");
    }

    #[test]
    fn every_offered_binding_works_at_runtime() {
        let picks = bindings();
        for prefix in ["gamepad:", "mouse:", "space", "down arrow"] {
            assert!(
                picks.iter().any(|c| c.value.starts_with(prefix)),
                "missing {prefix}"
            );
        }
        for c in picks {
            assert!(
                blockloom_core::input::parse_binding(&c.value).is_some(),
                "bad binding {}",
                c.value
            );
        }
    }

    #[test]
    fn property_chooser_follows_the_target_before_and_after_drop() {
        let inputs = Inputs::default();
        inputs.sync(&json!({"actors":[
            {"id":"main","name":"Ball","components":[{"component":"Look","visual":{"color":"#ffffff"}}]},
            {"id":"lamp","name":"Lamp","components":[{"component":"Light","intensity":100.0}]}
        ]}),"main");
        for (target, want) in [("myself", "Look.visual.color"), ("Lamp", "Light.intensity")] {
            let args = json!([{"kind":"Text","value":""},{"kind":"Text","value":target}]);
            for (key, owner) in [
                (
                    Input::Slot("PluginArg:0"),
                    json!({"type":"Verb","verb":"set_property","args":args}),
                ),
                (
                    Input::Argument(0),
                    json!({"op":"VerbRead:property","args":args}),
                ),
                (
                    Input::Argument(1),
                    json!({"op":"Verb","args":[{"kind":"Text","value":"property"},args[0],args[1]]}),
                ),
            ] {
                let choices = inputs.choices(&owner, key);
                assert_eq!(choices.len(), 1, "{owner}");
                assert_eq!(choices[0].value, want, "{owner}");
            }
        }
    }

    #[test]
    fn inputs_share_named_events_and_follow_ui_value_type() {
        let inputs = Inputs::default();
        let data = json!({"actors":[{"id":"actor","name":"Cat","strands":[{"blocks":[
            {"type":"WhenMessage","name":"Go"},
            {"type":"If","then":[{"type":"Broadcast","name":"Win"}]}
        ]}]}],"settings":{"input":{"actions":[{"name":"Fly"}]}}});
        assert!(inputs.sync(&data, "actor"));
        assert!(!inputs.sync(&data, "actor"));
        for ty in ["Broadcast", "WhenMessage"] {
            assert_eq!(
                inputs.choices(&json!({"type":ty}), Input::Text("name")),
                options(&["Go", "Win"])
            );
        }
        assert_eq!(
            inputs.choices(&json!({"op":"ActionDown"}), Input::Argument(0)),
            options(&["Fly"])
        );
        let prop = |key| {
            inputs.choices(
                &json!({"type":"SetUiProp","prop":key}),
                Input::Slot("UiPropValue"),
            )
        };
        assert_eq!(prop("Enabled"), options(&["true", "false"]));
        assert_eq!(prop("Background"), colors());
        assert!(prop("Text").is_empty());
        assert!(prop("Theme").len() > 1);
    }
}
