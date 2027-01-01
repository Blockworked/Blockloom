//! A disposable Loom document with bounded, embedded assets.
mod clouds;
mod interface;
mod models;
mod plugins;
mod scripts;
mod sounds;
use base64::{Engine, engine::general_purpose::STANDARD};
use blockloom_core::{
    animation::ModelIk, assets, components::LightSpec, material::SurfaceMaterial, project::Project,
    scene::Mode,
};
use image::{ImageFormat, ImageReader};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{Cursor, Read},
    path::Path,
};

const MIB: usize = 1024 * 1024;

/// Snapshot unsaved edits without writing the project or updating its asset index.
pub fn web_copy(project: &Project, root: Option<&Path>) -> Result<Value, String> {
    blockloom_core::pack::validate_continuous_portal_target(project, false)?;
    if !(1..=16).contains(&project.scenes.len())
        || [&project.default_scene, &project.active_scene]
            .iter()
            .any(|id| !project.scenes.iter().any(|s| s.id == **id))
    {
        return Err(
            "Invalid scene selection: keep 1 to 16 scenes and choose a start and active scene"
                .into(),
        );
    }
    // Use the file serializer's short f32 decimals. to_value widens them to f64.
    let snapshot = |p: &Project| -> Result<Value, String> {
        serde_json::to_vec(p)
            .and_then(|bytes| serde_json::from_slice(&bytes))
            .map_err(|e| format!("Cannot serialize the game ({e}): check the project data"))
    };
    let mut copy = snapshot(project)?;
    // Loom's hosted player has no graph evaluator. Only drop a visual the author may hide.
    if let Some(graph) = &project.simulation {
        graph.validate()?;
        if graph.fallback != blockloom_core::simulation::Fallback::Hide {
            return Err("Loom cannot run the CPU simulation: choose a Web build or turn off Allow CPU fallback to hide the effect on Loom".into());
        }
        copy.as_object_mut().unwrap().remove("simulation");
    }
    let defaults = snapshot(&Project::starter("Defaults", Mode::TwoD))?;
    let mut errors = Vec::new();
    // Only accept the known preset in addition to plain projects. Never export
    // arbitrary desktop input maps, plugin settings or external asset paths.
    // The player preset's own body and collider for each dimension in use.
    let preset = |sample: &str, mode: Mode| -> Result<Value, String> {
        if project.scenes.iter().any(|s| s.world.mode == mode) {
            snapshot(&blockloom_core::physics::sample::build(
                sample, "Defaults", mode,
            )?)
        } else {
            Ok(Value::Null)
        }
    };
    let presets = [
        preset("physics-playground", Mode::TwoD)?,
        preset("third-person", Mode::ThreeD)?,
    ];
    for key in ["android", "icon", "living", "localization", "multiplayer"] {
        if copy[key] != defaults[key] {
            errors.push(format!(
                "Unsupported {key}: reset it to the starter value for Loom"
            ));
        }
    }
    let mut images = Images::default();
    if let Err(reason) = web_settings(
        &mut copy["settings"],
        &defaults["settings"],
        root,
        &mut images,
    ) {
        errors.push(reason);
    }
    // The preset's legacy material is baked into each shape, so the preset
    // needs no library. Any other library travels with the game.
    let material = copy["physics"]["materials"]["materials"][0].clone();
    let library = copy["physics"].clone();
    // Loom takes no material overrides in 2D, so a 2D game keeps its library.
    if library.is_null() || (!presets[1].is_null() && library == presets[1]["physics"]) {
        copy.as_object_mut().unwrap().remove("physics");
    } else if let Err(reason) = web_library(&library) {
        errors.push(reason);
    }
    let library = copy.get("physics").cloned().unwrap_or_default();
    for field in ["globals", "global_lists", "global_dicts"] {
        audit_blocks(&copy[field], field, &mut errors);
    }
    // Game systems travel with their web builds.
    match scripts::systems(project, root, &mut images) {
        Ok(systems) if systems.is_empty() => {
            copy.as_object_mut().unwrap().remove("systems");
        }
        Ok(systems) => copy["systems"] = Value::Array(systems),
        Err(reason) => errors.push(reason),
    }
    interface::rename(&mut copy["settings"]);
    let packed = interface::Packed::default();
    let mut sound_names = HashMap::new();
    let mut scene_ids = HashSet::new();
    let mut names = HashSet::new();
    let mut actors = HashSet::new();
    if !valid_name(&project.name) || !valid_id(&project.id) {
        errors.push("Invalid game name or ID: use a nonempty name up to 150 characters and a valid project ID".into());
    }
    for (scene, doc) in project
        .scenes
        .iter()
        .zip(copy["scenes"].as_array_mut().unwrap())
    {
        let name = &scene.name;
        if !valid_id(&scene.id)
            || !scene_ids.insert(&scene.id)
            || !names.insert(name.to_lowercase())
            || !valid_name(name)
            || name.encode_utf16().count() > 100
            || name.trim() != name
            || name.starts_with('.')
            || name.ends_with('.')
            || name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
            || scene.path != format!("assets/scenes/{name}.blockscene")
        {
            errors.push(format!("Invalid scene {name}: rename it to a unique filename of up to 100 characters and save it"));
        }
        if let Err(reason) =
            interface::pack(&scene.world, &project.settings, root, &mut images, &packed)
        {
            errors.push(format!("{name}: {reason}"));
        }
        interface::rename(&mut doc["world"]);
        if let Some(drawn) = doc["world"].get_mut("interface")
            && let Err(reason) = interface::pictures(drawn, root, &mut images)
        {
            errors.push(format!("{name}: {reason}"));
        }
        let mut expected = defaults["world"].clone();
        let three = doc["world"]["mode"] == "ThreeD";
        for key in [
            "mode",
            "background",
            "gravity",
            "fixed_rate",
            "speech_bubble",
            "navigation",
        ] {
            expected[key] = doc["world"][key].clone();
        }
        // The interface travels as it is; its files are packed below.
        for key in ["interface", "screens"] {
            match doc["world"].get(key) {
                Some(value) => expected[key] = value.clone(),
                None => {
                    expected.as_object_mut().map(|world| world.remove(key));
                }
            }
        }
        if let Err(reason) = web_navigation(&scene.world.navigation) {
            errors.push(format!("{name}: {reason}"));
        }
        if scene.world.geometry.is_on() {
            errors.push(format!(
                "{name}: curved worlds need the desktop player: set its Geometry to Off before exporting to Loom"
            ));
            expected["geometry"] = doc["world"]["geometry"].clone();
        }
        if scene.world.soundscape.score.is_some() {
            errors.push(format!(
                "{name}: adaptive scores need desktop Play: clear the score before exporting to Loom"
            ));
            expected["soundscape"]["score"] = doc["world"]["soundscape"]["score"].clone();
        }
        let scene_sound = &scene.world.soundscape;
        let mut checked_room = scene_sound.reverb;
        checked_room.normalize();
        let buses = &scene_sound.reverb_buses;
        if scene_sound.reverb != checked_room {
            errors.push(format!(
                "{name}: invalid room settings: choose a reverb preset"
            ));
        } else if buses.len() > blockloom_core::sound::SoundBus::ALL.len()
            || buses
                .iter()
                .enumerate()
                .any(|(i, bus)| buses[..i].contains(bus))
        {
            errors.push(format!(
                "{name}: duplicate reverb routes: pick each bus once"
            ));
        } else {
            for key in ["reverb", "reverb_buses"] {
                expected["soundscape"][key] = doc["world"]["soundscape"][key].clone();
            }
        }
        if scene_sound.strict_emitters {
            expected["soundscape"]["strict_emitters"] = json!(true);
        }
        if three {
            if !scene.world.soundscape.hearing.is_empty() {
                match sounds::hearing(&scene.world.soundscape.hearing, &mut sound_names) {
                    Ok(rules) => {
                        doc["world"]["soundscape"]["hearing"] = rules.clone();
                        expected["soundscape"]["hearing"] = rules;
                    }
                    Err(reason) => errors.push(format!("{name}: {reason}")),
                }
            }
            let occlusion = scene.world.soundscape.occlusion;
            let mut checked = occlusion;
            checked.normalize();
            if occlusion == checked {
                expected["soundscape"]["occlusion"] =
                    doc["world"]["soundscape"]["occlusion"].clone();
            } else {
                errors.push(format!(
                    "{name}: invalid sound occlusion: use 1 to 16 walls and gains from 0 to 1"
                ));
            }
        }
        if let Err(reason) = web_speech_bubble(&scene.world.speech_bubble) {
            errors.push(format!("{name}: {reason}"));
        }
        if !(10.0..=240.0).contains(&scene.world.fixed_rate) {
            errors.push(format!(
                "{name}: Loom plays 10 to 240 fixed steps a second: set the world's fixed rate inside that"
            ));
        }
        if three {
            match web_world(&doc["world"], &mut expected, root, &mut images) {
                // Cloud layers name Library images now, as Loom reads them.
                Ok(()) => doc["world"]["cloud_layers"] = expected["cloud_layers"].clone(),
                Err(reason) => errors.push(format!("{name}: {reason}")),
            }
        } else {
            match web_camera_2d(&doc["world"], &mut expected) {
                Ok(()) => doc["world"]["camera2d"] = expected["camera2d"].clone(),
                Err(reason) => errors.push(format!("{name}: {reason}")),
            }
            if let Err(reason) = web_lightning(&doc["world"], &mut expected) {
                errors.push(format!("{name}: {reason}"));
            }
        }
        let mut off = Vec::new();
        differences(&doc["world"], &expected, "", &mut off);
        if !off.is_empty() {
            let more = off.len().saturating_sub(12);
            off.truncate(12);
            if more > 0 {
                off.push(format!("{more} more"));
            }
            errors.push(format!(
                "{name}: Loom cannot play world {} yet: reset them to the starter values for the web",
                off.join(", ")
            ));
        }
        if !color(&scene.world.background)
            || scene
                .world
                .gravity
                .iter()
                .any(|v| v.is_nan() || v.abs() > 100_000.)
        {
            errors.push(format!(
                "{name}: use a #RRGGBB background and gravity within ±100000"
            ));
        }
        if !(1..=128).contains(&scene.actors.len())
            || scene.actors.iter().map(|a| a.strands.len()).sum::<usize>() > 256
        {
            errors.push(format!(
                "{name}: use 1 to 128 actors and up to 256 block stacks per scene"
            ));
        }
        let mut cells = 0;
        let count = |kind: &str| {
            scene
                .actors
                .iter()
                .flat_map(|a| a.components.iter())
                .filter(|c| c.name() == kind)
                .count()
        };
        if count("Light") > 8 || count("Camera") > 1 || count("Emitter") > 32 {
            errors.push(format!(
                "{name}: use up to 8 lights, 32 emitters and one camera per scene for the web"
            ));
        }
        for (actor, data) in scene
            .actors
            .iter()
            .zip(doc["actors"].as_array_mut().unwrap())
        {
            let at = format!("{name} / {}", actor.name);
            if !valid_id(&actor.id) || !actors.insert(&actor.id) || !valid_name(&actor.name) {
                errors.push(format!(
                    "{at}: use a unique actor ID and a nonempty name up to 150 characters"
                ));
            }
            if let Err(reason) =
                web_physics(data, &material, &library, three, &presets[three as usize])
            {
                errors.push(format!("{at}: {reason}"));
            }
            if let Err(reason) = web_parent(scene, actor) {
                errors.push(format!("{at}: {reason}"));
            }
            for part in data["components"].as_array().unwrap() {
                if part["component"] == "Plugin"
                    && let Err(reason) = plugins::component(part)
                {
                    errors.push(format!("{at}: {reason}"));
                }
            }
            let unsupported: Vec<_> = data["components"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|part| part["component"].as_str())
                .filter(|kind| {
                    !(three && matches!(*kind, "Material" | "Light" | "Emitter" | "Plugin"))
                        && !(!three && matches!(*kind, "Sprite" | "Parallax" | "Trail"))
                        && !matches!(
                            *kind,
                            "Camera"
                                | "PlayerCamera"
                                | "Rigidbody"
                                | "Collider"
                                | "CharacterController"
                                | "CharacterMotor"
                                | "Joint"
                                | "Constraint"
                                | "Place"
                                | "Look"
                                | "Render"
                                | "Body"
                                | "Room"
                                | "Conveyor"
                                | "Hazard"
                                | "Animation"
                                | "Parent"
                                | "Script"
                        )
                })
                .collect();
            if !unsupported.is_empty() {
                errors.push(format!(
                    "{at}: remove unsupported components {}",
                    unsupported.join(", ")
                ));
            } else if let Err(reason) = convert_actor(data, root, &mut images, &mut cells, three) {
                errors.push(format!("{at}: {reason}"));
            }
            audit_blocks(data, &at, &mut errors);
            // Loom's 3D renderer draws no smoke yet.
            if three && uses_block(data, "PuffSmoke") {
                errors.push(format!(
                    "{at}: Loom draws smoke puffs in 2D games only for now"
                ));
            }
            if three
                && (uses_block(data, "StrikeLightning") || uses_block(data, "SetLightningRate"))
            {
                errors.push(format!(
                    "{at}: Loom plays lightning in 2D games only for now"
                ));
            }
            let mut played = Vec::new();
            let embedded = sounds::rename(data, &mut sound_names, &mut played).and_then(|()| {
                played
                    .iter()
                    .try_for_each(|path| images.embed_sound(path, root))
            });
            if let Err(reason) = embedded {
                errors.push(format!("{at}: {reason}"));
            }
        }
        if cells > 4096 {
            errors.push(format!("{name}: reduce the tilemaps to 4096 cells total"));
        }
    }
    match plugins::records(
        &copy["plugin_resources"],
        !presets[1].is_null(),
        root,
        &mut images,
    ) {
        Ok(records) if records.is_empty() => {
            copy.as_object_mut().unwrap().remove("plugin_resources");
        }
        Ok(records) => copy["plugin_resources"] = Value::Array(records),
        Err(reason) => errors.push(reason),
    }
    if !errors.is_empty() {
        return Err(errors.join("\n"));
    }
    let active = project
        .scenes
        .iter()
        .position(|s| s.id == project.active_scene)
        .unwrap();
    copy["actors"] = copy["scenes"][active]["actors"].clone();
    copy["world"] = copy["scenes"][active]["world"].clone();
    let mut nodes = 100_000;
    inspect(&copy, "game", 0, &mut nodes)?;
    // Loom finds the Meshes record first, then the Library; the plugin
    // records it hands its player come after both.
    let mut records = Vec::new();
    if !images.meshes.is_empty() {
        records.push(json!({"plugin":"com.blockworked.loom","type_id":"Meshes","schema_version":1,"payload":images.meshes}));
    }
    if !images.items.is_empty() {
        images.nodes += 6;
        records.push(json!({"plugin":"com.blockworked.loom","type_id":"Library","schema_version":1,"payload":images.items}));
    }
    if let Some(Value::Array(plugins)) = copy.as_object_mut().unwrap().remove("plugin_resources") {
        records.extend(plugins);
    }
    if !records.is_empty() {
        copy["plugin_resources"] = Value::Array(records);
    }
    let mut size = ByteCount(0);
    serde_json::to_writer(&mut size, &copy).map_err(|e| e.to_string())?;
    let bytes = size.0;
    if bytes > 128 * MIB || bytes - images.extra > 8 * MIB || nodes < images.nodes {
        return Err("Loom project too large: simplify scripts or images to fit 8 MiB of scene data and 128 MiB total".into());
    }
    Ok(copy)
}

// Count the final JSON without allocating a second copy of the encoded pixels.
struct ByteCount(usize);
impl std::io::Write for ByteCount {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0 += buf.len();
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn valid_id(id: &str) -> bool {
    (1..=100).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}
fn valid_name(s: &str) -> bool {
    !s.trim().is_empty() && s.encode_utf16().count() <= 150 && !s.chars().any(char::is_control)
}
/// Loom walks `navigate to` over the same navmesh areas and links.
fn web_navigation(settings: &blockloom_core::nav::NavSettings) -> Result<(), String> {
    let near = |v: &[f32]| v.iter().all(|n| n.abs() <= 1e6);
    let cost = |c: f32| (0.0..=1000.).contains(&c);
    if settings.areas.len() > 256
        || settings.links.len() > 256
        || !settings.areas.iter().all(|a| {
            near(&a.center) && near(&a.size) && a.size.iter().all(|s| *s >= 0.) && cost(a.cost)
        })
        || !settings
            .links
            .iter()
            .all(|l| near(&l.from) && near(&l.to) && cost(l.cost))
    {
        return Err(
            "use up to 256 navigation areas and links, within ±1000000, with costs of 0 to 1000"
                .into(),
        );
    }
    Ok(())
}

/// Loom draws Say bubbles as the desktop does, within the same limits it
/// clamps to, and has no way to load a custom bubble font yet.
fn web_speech_bubble(style: &blockloom_core::scene::SpeechBubbleStyle) -> Result<(), String> {
    if style
        .font_asset
        .as_deref()
        .is_some_and(|path| !path.is_empty())
    {
        return Err("Loom cannot use a custom speech bubble font yet".into());
    }
    let within = |v: f32, low: f32, high: f32| (low..=high).contains(&v);
    if ![&style.background, &style.border, &style.text]
        .into_iter()
        .all(|c| color(c))
        || !within(style.font_size, 1., 200.)
        || !within(style.max_width, 40., 2000.)
        || !style.padding.iter().all(|&v| within(v, 0., 200.))
        || !style.offset.iter().all(|&v| within(v, -2000., 2000.))
    {
        return Err("use #RRGGBB speech bubble colors, a text size of 1 to 200, a width of 40 to 2000, padding up to 200 and an offset within 2000".into());
    }
    Ok(())
}

fn color(s: &str) -> bool {
    s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

enum Setting {
    Choice(&'static [&'static str]),
    Flag,
    Color,
    Range(f64, f64),
    Count(f64, f64),
}

// Loom's environmentFields (public/environment.js): what the web renderer applies.
const WEB_ENVIRONMENT: &[(&str, Setting)] = &[
    ("sky.kind", Setting::Choice(&["Flat", "Gradient"])),
    ("sky.gradient.top", Setting::Color),
    ("sky.gradient.middle", Setting::Color),
    ("sky.gradient.bottom", Setting::Color),
    ("sky.gradient.warm_color", Setting::Color),
    ("sky.gradient.horizon_offset", Setting::Range(-1., 1.)),
    ("sky.gradient.softness", Setting::Range(0.001, 1.)),
    ("sky.gradient.warmth", Setting::Range(0., 1.)),
    ("sky.gradient.brightness", Setting::Range(0., 1e6)),
    ("sky.exposure", Setting::Range(-16., 16.)),
    ("sky.ambient_dimmer", Setting::Range(0., 10.)),
    ("sky.gradient.dither", Setting::Flag),
    ("sky.background", Setting::Flag),
    ("sky.lighting", Setting::Flag),
    ("sky.reflections", Setting::Flag),
    ("lighting.ray_tracing.enabled", Setting::Flag),
    ("lighting.ray_tracing.bounces", Setting::Count(1., 8.)),
    ("lighting.ray_tracing.samples", Setting::Count(1., 32.)),
    (
        "lighting.ray_tracing.denoiser",
        Setting::Choice(&["Auto", "Filter", "None"]),
    ),
    (
        "lighting.ray_tracing.gi_distance",
        Setting::Range(1., 10000.),
    ),
    ("wind.speed", Setting::Range(0., 100.)),
    ("wind.direction", Setting::Range(0., 360.)),
    ("post.exposure_ev", Setting::Range(-10., 30.)),
    (
        "post.tonemapping",
        Setting::Choice(&[
            "TonyMcMapface",
            "None",
            "Reinhard",
            "ReinhardLuminance",
            "AcesFitted",
            "Filmic",
            "AgX",
            "Neutral",
        ]),
    ),
    ("post.grading.saturation", Setting::Range(0., 4.)),
    ("post.grading.contrast", Setting::Range(0., 4.)),
    ("post.grading.temperature", Setting::Range(-1., 1.)),
    ("post.grading.tint", Setting::Range(-1., 1.)),
    ("post.grading.lift.0", Setting::Range(-1., 1.)),
    ("post.grading.lift.1", Setting::Range(-1., 1.)),
    ("post.grading.lift.2", Setting::Range(-1., 1.)),
    ("post.grading.gamma.0", Setting::Range(0.1, 10.)),
    ("post.grading.gamma.1", Setting::Range(0.1, 10.)),
    ("post.grading.gamma.2", Setting::Range(0.1, 10.)),
    ("post.grading.gain.0", Setting::Range(0., 10.)),
    ("post.grading.gain.1", Setting::Range(0., 10.)),
    ("post.grading.gain.2", Setting::Range(0., 10.)),
    ("post.tone.toe", Setting::Range(-1., 1.)),
    ("post.tone.shoulder", Setting::Range(0., 1.)),
    ("post.vignette_strength", Setting::Range(0., 1.)),
    ("post.bloom_enabled", Setting::Flag),
    ("post.bloom_intensity", Setting::Range(0., 10.)),
    ("post.bloom_threshold", Setting::Range(0., 100.)),
    ("post.bloom_knee", Setting::Range(0., 1.)),
    ("post.bloom_scatter", Setting::Range(0., 1.)),
    ("fog.height.enabled", Setting::Flag),
    ("fog.height.day_color", Setting::Color),
    ("fog.height.base_height", Setting::Range(-1e6, 1e6)),
    ("fog.height.falloff", Setting::Range(0., 10.)),
    ("fog.height.distance", Setting::Range(0.1, 1e7)),
    ("fog.height.start", Setting::Range(0., 1e7)),
];

fn pointer(path: &str) -> String {
    format!("/{}", path.replace('.', "/"))
}

// The 2D view's zoom and rules, which Loom's player frames as desktop does.
fn web_camera_2d(world: &Value, expected: &mut Value) -> Result<(), String> {
    let zoom = &world["camera"]["zoom"];
    if !within(zoom, 0.01, 100.) {
        return Err("Invalid world camera: use a zoom of 0.01 to 100".into());
    }
    expected["camera"]["zoom"] = zoom.clone();
    let rules = &world["camera2d"];
    let Ok(mut settings) =
        serde_json::from_value::<blockloom_core::camera2d::Camera2dSettings>(rules.clone())
    else {
        return Err("Invalid 2D camera: save the project again".into());
    };
    settings.normalize();
    if settings.rotation != 0. {
        return Err("Loom cannot turn the 2D view yet: set the 2D camera rotation to 0".into());
    }
    if settings.bounds.as_ref().is_some_and(|b| {
        b.min
            .iter()
            .chain(&b.max)
            .any(|v| v.is_nan() || v.abs() > 1e6)
            || b.min[0] > b.max[0]
            || b.min[1] > b.max[1]
    }) {
        return Err("Invalid 2D camera bounds: keep min below max within 1000000".into());
    }
    if settings.soft_edge > 1e6 || settings.zoom_height > 1e6 {
        return Err("Invalid 2D camera: keep the soft edge and view height within 1000000".into());
    }
    expected["camera2d"] = serde_json::to_value(&settings).unwrap();
    Ok(())
}

// A 2D world's lightning: the flash washes the background and the built-in
// thunder rolls in Loom, as on desktop.
fn web_lightning(world: &Value, expected: &mut Value) -> Result<(), String> {
    let Ok(lightning) =
        serde_json::from_value::<blockloom_core::lightning::Lightning>(world["lightning"].clone())
    else {
        return Err("Invalid lightning: save the project again".into());
    };
    // Copied as written, so numbers keep the digits the project saved.
    let mut normal = lightning.clone();
    normal.normalize();
    if normal != lightning {
        return Err("Invalid lightning: save the project again".into());
    }
    if !lightning.thunder_sound.is_empty() {
        return Err(
            "Loom plays the built-in thunder only for now: clear the lightning's thunder sound"
                .into(),
        );
    }
    if !color(&lightning.color) {
        return Err("Invalid lightning color: use #RRGGBB".into());
    }
    expected["lightning"] = world["lightning"].clone();
    Ok(())
}

// Copy the 3D world settings Loom validates and renders onto the expected world.
fn web_world(
    world: &Value,
    expected: &mut Value,
    root: Option<&Path>,
    images: &mut Images,
) -> Result<(), String> {
    let camera = &world["camera"];
    let point = |v: &Value, max: f64| {
        v.as_array()
            .is_some_and(|p| p.len() == 3 && p.iter().all(|n| within(n, -max, max)))
    };
    let gap = camera["position"]
        .as_array()
        .zip(camera["look_at"].as_array())
        .map(|(a, b)| {
            a.iter()
                .zip(b)
                .map(|(a, b)| (a.as_f64().unwrap_or(0.) - b.as_f64().unwrap_or(0.)).powi(2))
                .sum::<f64>()
                .sqrt()
        });
    if camera.as_object().is_none_or(|c| c.len() != 3)
        || !point(&camera["position"], 1e6)
        || !point(&camera["look_at"], 1e6)
        || gap.is_none_or(|d| d < 0.01)
        || !within(&camera["zoom"], 0.01, 100.)
    {
        return Err(
            "Invalid world camera: keep it apart from its target with a zoom of 0.01 to 100".into(),
        );
    }
    expected["camera"] = camera.clone();
    let light = &world["lighting"];
    let direction = &light["light_direction"];
    if !point(direction, 1e6)
        || direction
            .as_array()
            .unwrap()
            .iter()
            .all(|n| n.as_f64() == Some(0.))
        || !color(light["light_color"].as_str().unwrap_or_default())
        || !color(light["ambient_color"].as_str().unwrap_or_default())
        || !within(&light["illuminance"], 0., 100000.)
        || !within(&light["ambient_brightness"], 0., 1000.)
    {
        return Err("Invalid sun: use a nonzero direction, #RRGGBB colors, illuminance up to 100000 and ambient brightness up to 1000".into());
    }
    for key in [
        "light_direction",
        "light_color",
        "ambient_color",
        "illuminance",
        "ambient_brightness",
    ] {
        expected["lighting"][key] = light[key].clone();
    }
    for (path, setting) in WEB_ENVIRONMENT {
        let at = pointer(path);
        let value = world
            .pointer(&at)
            .ok_or(format!("Missing world {path}: save the project again"))?;
        let ok = match setting {
            Setting::Choice(options) => value.as_str().is_some_and(|v| options.contains(&v)),
            Setting::Flag => value.is_boolean(),
            Setting::Color => color(value.as_str().unwrap_or_default()),
            Setting::Range(min, max) => within(value, *min, *max),
            Setting::Count(min, max) => value.is_u64() && within(value, *min, *max),
        };
        if !ok {
            return Err(format!("Invalid world {path}: use a value Loom supports"));
        }
        *expected.pointer_mut(&at).unwrap() = value.clone();
    }
    let vfx = &world["vfx"];
    if vfx.as_object().is_none_or(|v| v.len() != 2)
        || !vfx["budget"].is_u64()
        || !within(&vfx["budget"], 1., 4e6)
        || !vfx["cpu_only"].is_boolean()
    {
        return Err("Invalid particle budget: use 1 to 4000000 live particles".into());
    }
    expected["vfx"] = vfx.clone();
    // Loom validates the Director's keys, tracks and weather presets itself.
    expected["director"] = world["director"].clone();
    clouds::weather(&world["clouds"])?;
    expected["clouds"] = world["clouds"].clone();
    let mut layers = world["cloud_layers"].clone();
    clouds::layers(&mut layers, root, images)?;
    expected["cloud_layers"] = layers;
    Ok(())
}

// Name each world setting that differs from what Loom accepts.
fn differences(actual: &Value, expected: &Value, at: &str, out: &mut Vec<String>) {
    let join = |key: &str| {
        if at.is_empty() {
            key.to_owned()
        } else {
            format!("{at}.{key}")
        }
    };
    match (actual, expected) {
        (Value::Object(a), Value::Object(e)) => {
            for (key, value) in a {
                match e.get(key) {
                    Some(other) => differences(value, other, &join(key), out),
                    None => out.push(join(key)),
                }
            }
            out.extend(e.keys().filter(|k| !a.contains_key(*k)).map(|k| join(k)));
        }
        _ if actual != expected => out.push(at.to_owned()),
        _ => {}
    }
}

const HUMAN: &str = "mesh-2f931d7c703e485885e1116dcc333ce0";

fn web_physics(
    data: &mut Value,
    material: &Value,
    library: &Value,
    three: bool,
    preset: &Value,
) -> Result<(), String> {
    let parts = data["components"].as_array_mut().unwrap();
    let controller = parts
        .iter()
        .any(|p| p["component"] == "CharacterController");
    let camera = parts.iter().any(|p| p["component"] == "Camera");
    // Only collapse the unmodified legacy pair. Never discard the user's
    // extra triggers, body constraints or edited collision filters.
    if controller {
        let sample = preset["actors"][0]["components"].as_array();
        for key in ["rigidbody", "collider"] {
            let mut specs = parts.iter().filter_map(|p| p.get(key));
            if let Some(spec) = specs.next() {
                let matches = sample
                    .and_then(|parts| parts.iter().find_map(|p| p.get(key)))
                    .is_some_and(|base| {
                        let mut expected = base.clone();
                        expected["id"] = spec["id"].clone();
                        *spec == expected
                    });
                if !matches || specs.next().is_some() {
                    return Err(format!(
                        "Use the preset {key} or just the controller capsule. Custom character physics cannot be combined with it on the web"
                    ));
                }
            }
        }
    }
    for p in parts.iter_mut() {
        match p["component"].as_str() {
            Some("Collider") => {
                let c = &mut p["collider"];
                if c["material"]["kind"] == "Asset" && !library.is_null() {
                    let id = &c["material"]["id"];
                    if !library["materials"]["materials"]
                        .as_array()
                        .is_some_and(|list| {
                            list.iter().any(|m| {
                                m["id"] == *id
                                    && m["dimension"] == if three { "Three" } else { "Two" }
                            })
                        })
                    {
                        return Err(format!(
                            "Missing physics material {id}: pick one from the project library made for this world"
                        ));
                    }
                } else if c["material"]["kind"] == "Asset" {
                    // Loom only takes material overrides in 3D.
                    if !three
                        || material.is_null()
                        || c["material"]["id"] != material["id"]
                        || c.get("material_overrides").is_some()
                    {
                        return Err("Use a built-in physics material on the collider".into());
                    }
                    c["material"] = json!({"kind":"Default"});
                    let m = &material["material"];
                    c["material_overrides"] = json!({"static_friction":m["static_friction"],"dynamic_friction":m["dynamic_friction"],"bounciness":m["bounciness"]});
                }
            }
            Some("PlayerCamera") => web_player_camera(&p["player_camera"], camera)?,
            _ => {}
        }
    }
    // The web controller creates its own kinematic capsule. A second
    // FromLook shape would collide with the character's own mesh.
    if controller {
        parts.retain(|p| !matches!(p["component"].as_str(), Some("Rigidbody" | "Collider")));
    }
    Ok(())
}

fn convert_actor(
    actor: &mut Value,
    root: Option<&Path>,
    images: &mut Images,
    cells: &mut usize,
    three: bool,
) -> Result<(), String> {
    let parts = actor["components"].as_array_mut().unwrap();
    // A Body set to None is no physics at all, which is how Loom reads an
    // actor without one.
    parts.retain(|p| !(p["component"] == "Body" && p["physics"]["body"] == "None"));
    let mut seen = HashSet::new();
    let mut sprite = None;
    let mut model = false;
    for part in parts.iter_mut() {
        let kind = part["component"].as_str().unwrap_or_default().to_owned();
        if !seen.insert(kind.clone())
            && !matches!(
                kind.as_str(),
                "Collider" | "Constraint" | "Plugin" | "Script"
            )
        {
            return Err(format!("Duplicate {kind}: keep one per actor"));
        }
        match kind.as_str() {
            "Place" => {
                let p = &part["placement"];
                if !within(&p["scale"], -1000., 1000.)
                    || p["stretch"]
                        .as_array()
                        .is_some_and(|v| v.iter().any(|n| !within(n, -1000., 1000.)))
                    || ["position", "rotation"].iter().any(|key| {
                        p[*key]
                            .as_array()
                            .is_some_and(|v| v.iter().any(|n| !within(n, -1e6, 1e6)))
                    })
                {
                    return Err("Invalid transform: reduce the position, rotation or scale".into());
                }
            }
            "Render" if !within(&part["layer"], -32767., 32767.) => {
                return Err("Invalid render layer: use a layer within ±32767".into());
            }
            "Conveyor" if !within(&part["conveyor"]["speed"], -10000., 10000.) => {
                return Err("Invalid conveyor speed: keep it within ±10000".into());
            }
            "Room" => {
                let r = &part["room"];
                if r["stream"] == true
                    || !within(&r["depth"], 0.01, 1e6)
                    || !within(&r["blend"], 0., 5.)
                    || r["size"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|n| !within(n, 1., 1e6))
                {
                    return Err(
                        "Unsupported room: disable streaming and check the size and blend time"
                            .into(),
                    );
                }
            }
            "Hazard" => {
                let h = &part["hazard"];
                let message = h["message"].as_str().unwrap_or_default();
                if !within(&h["knockback"], 0., 10000.)
                    || !within(&h["lift"], 0., 1.)
                    || !within(&h["invulnerability"], 0., 60.)
                    || message.encode_utf16().count() > 150
                    || message.chars().any(char::is_control)
                {
                    return Err(
                        "Invalid hazard: check the knockback, lift, invulnerability and message"
                            .into(),
                    );
                }
            }
            "Material" if three => web_material(part, root, images)?,
            "Light" if three => web_light(part)?,
            "Emitter" if three => web_emitter(part)?,
            "Plugin" if three => {}
            "Sprite" => web_sprite(part)?,
            // Loom checks the scroll, wrap and dim, and the trail's timing
            // and color, itself.
            "Parallax" | "Trail" => {}
            "Camera" | "PlayerCamera" => {}
            // Loom checks the shapes, bodies, controllers and joint targets itself.
            "Rigidbody"
            | "Collider"
            | "CharacterController"
            | "CharacterMotor"
            | "Joint"
            | "Constraint" => {}
            "Animation"
                if part["animation"]["states"]
                    .as_array()
                    .is_some_and(|states| {
                        states.iter().any(|state| {
                            state["blend"]["gait_sounds"]
                                .as_array()
                                .is_some_and(|cues| !cues.is_empty())
                        })
                    }) =>
            {
                return Err("Loom cannot play stride-based footsteps yet: clear the step files in Appearance > States or use a playable Web build".into());
            }
            "Render" | "Animation" | "Conveyor" | "Parent" => {}
            "Script" => scripts::embed(part, root, images)?,
            "Body" => {
                let p = &part["physics"];
                if p["character_controller"] != false
                    || (p["one_way"] == true && p["body"] != "Static")
                    || !within(&p["collision_layer"], 1., 8.)
                    || !within(&p["density"], 0.001, 10000.)
                    || !within(&p["friction"], 0., 10.)
                    || !within(&p["restitution"], 0., 1.)
                    || !within(&p["gravity_scale"], -100., 100.)
                    || (!p["mass"].is_null() && !within(&p["mass"], 0.001, 1e6))
                {
                    return Err("Unsupported Body settings: reset the physics values and disable the legacy controller".into());
                }
            }
            "Look" => {
                let v = &mut part["visual"];
                match v["shape"].as_str().unwrap_or_default() {
                    "Model" if three => {
                        let path = v["path"].as_str().unwrap_or_default();
                        let (id, scale) = images.model(path, root)?;
                        for (i, factor) in scale.into_iter().enumerate() {
                            v["scale"][i] = json!(v["scale"][i].as_f64().unwrap() * factor);
                        }
                        v["path"] = json!(id);
                        model = true;
                    }
                    "Cuboid" | "Sphere" | "Plane" | "Capsule" if three => {
                        if !color(v["color"].as_str().unwrap_or_default()) {
                            return Err("Invalid color: use #RRGGBB".into());
                        }
                    }
                    "Rect" | "Circle" => {
                        if !color(v["color"].as_str().unwrap_or_default()) {
                            return Err("Invalid color: use #RRGGBB".into());
                        }
                    }
                    "Image" => {
                        let path = v["path"].as_str().unwrap_or_default().to_owned();
                        let image = images.embed(&path, root)?;
                        v["path"] = json!(image.id);
                        sprite = Some((path, image));
                    }
                    "Tilemap" => {
                        let m = &mut v["tilemap"];
                        let image =
                            images.embed(m["tileset"].as_str().unwrap_or_default(), root)?;
                        let cols = integer(m, "sheet_columns");
                        let rows = integer(m, "sheet_rows");
                        let tiles = m["tiles"].as_array().unwrap();
                        *cells += tiles.len();
                        if !image.grid(cols, rows, 256)
                            || cols * rows > 1024
                            || ["animations", "autotiles", "regions"]
                                .iter()
                                .any(|k| m[*k] != json!([]))
                            || m["passable"].as_array().unwrap().len() > (cols * rows) as usize
                            || m["passable"]
                                .as_array()
                                .unwrap()
                                .iter()
                                .any(|n| !within(n, 0., (cols * rows - 1) as f64))
                            || !(1..=256).contains(&integer(m, "width"))
                            || !(1..=256).contains(&integer(m, "height"))
                            || integer(m, "width") * integer(m, "height") != tiles.len() as u64
                            || tiles
                                .iter()
                                .any(|n| !within(n, -1., (cols * rows - 1) as f64))
                            || m["tile_size"]
                                .as_array()
                                .unwrap()
                                .iter()
                                .any(|n| !within(n, 1., 1024.))
                        {
                            return Err(
                                "Unsupported tilemap: check the grid and indices and remove regions, autotiles and animated tiles"
                                    .into(),
                            );
                        }
                        m["tileset"] = json!(image.id);
                    }
                    other => {
                        return Err(format!(
                            "Unsupported visual {other}: use a rectangle, circle, tilemap or image"
                        ));
                    }
                }
                if v["size"]
                    .as_array()
                    .is_some_and(|s| s.iter().any(|n| !within(n, f64::MIN_POSITIVE, 1e5)))
                    || (v["shape"] == "Circle" && !within(&v["radius"], f64::MIN_POSITIVE, 1e5))
                {
                    return Err("Invalid visual size: use positive dimensions up to 100000".into());
                }
            }
            _ => {
                return Err(format!(
                    "Unsupported component {kind}: remove it from the Loom version"
                ));
            }
        }
    }
    if !seen.contains("Look") || !seen.contains("Place") {
        return Err("Missing visual or placement: add Look and Place components".into());
    }
    if model {
        let visual = parts.iter().find_map(|part| part.get("visual")).unwrap();
        let mesh = &images.meshes[visual["path"].as_str().unwrap()];
        let clips = mesh["clips"].as_array().unwrap();
        if visual["animation"] != "" && !clips.iter().any(|c| c["name"] == visual["animation"]) {
            return Err("Select an animation present in the model".into());
        }
        if let Some(spec) = parts.iter_mut().find_map(|part| part.get_mut("animation")) {
            // Loom plays a model's clips; motion with no clip would be lost.
            let ik = &spec["ik"];
            if ["tail", "left_wing", "right_wing"]
                .iter()
                .any(|k| ik[k].as_array().is_some_and(|bones| !bones.is_empty()))
                || ["gait", "flight"].iter().any(|k| !ik[k].is_null())
                || ik["lean"].as_f64().is_some_and(|lean| lean > 0.0)
            {
                return Err(
                    "Loom can't play a tail, walk, flight or lean with no clip yet: remove them from the animation's IK"
                        .into(),
                );
            }
            name_bones(spec, &mesh["skeleton"]);
            // The web IK schema has no tail controls. A real tail was rejected
            // above, and so is every block that moves a hand. A look turns
            // only the head there.
            if let Some(ik) = spec.get_mut("ik").and_then(Value::as_object_mut) {
                for key in "tail_sway tail_wag left_eye right_eye eye_limit head_share left_hand right_hand"
                    .split_whitespace()
                {
                    ik.remove(key);
                }
            }
            if let Some(rag) = spec.get("ragdoll") {
                let names = mesh["skeleton"]["names"]
                    .as_array()
                    .ok_or("Ragdoll physics needs a skinned GLB")?;
                let bones = rag["bones"].as_array().ok_or("Choose the ragdoll bones")?;
                if !(2..=32).contains(&bones.len()) || bones.iter().any(|b| !names.contains(b)) {
                    return Err("Choose 2 to 32 ragdoll bones from this model".into());
                }
            }
            for clip in spec["clips"].as_array().unwrap() {
                let name = if clip["rig_animation"] == "" {
                    &clip["name"]
                } else {
                    &clip["rig_animation"]
                };
                if !clips.iter().any(|c| {
                    c["name"] == *name
                        && (c["duration"].as_f64().unwrap()
                            - clip["seconds"].as_f64().unwrap_or(0.))
                        .abs()
                            < 0.0001
                }) {
                    return Err("Refresh the animation states to match this model’s clips".into());
                }
            }
        }
        return Ok(());
    }
    if let Some(part) = parts.iter_mut().find(|p| p["component"] == "Animation") {
        let (path, image) = sprite.ok_or("Animation needs a sprite: use an image visual")?;
        let a = &mut part["animation"];
        if a["rig"] != ""
            || a["skin"] != ""
            || a["slot_tints"] != json!([])
            || ["layers", "ik", "ragdoll"]
                .iter()
                .any(|k| a.get(k).is_some())
            || !within(&a["crossfade"], 0., 10.)
            || a["states"].as_array().unwrap().len() > 16
            || !(1..=16).contains(&a["clips"].as_array().unwrap().len())
        {
            return Err(
                "Unsupported animation: use up to 16 sprite clips and states without a rig".into(),
            );
        }
        for clip in a["clips"].as_array_mut().unwrap() {
            let s = &clip["sheet"];
            let (cols, rows, count) = (
                integer(s, "columns"),
                integer(s, "rows"),
                integer(s, "count"),
            );
            if !image.grid(cols, rows, 64)
                || !(1..=128).contains(&count)
                || integer(s, "first") + count > cols * rows
                || s["image"] != path
                || clip["frames"] != json!([])
                || clip["rig_animation"] != ""
                || clip["seconds"] != 0.0
                || !within(&clip["fps"], 0.1, 60.)
            {
                return Err("Unsupported clip: use the actor's image in a matching sprite grid with up to 128 frames at 0.1 to 60 fps".into());
            }
            clip["sheet"]["image"] = json!(image.id);
        }
    }
    Ok(())
}

/// Keeps the settings the browser player applies: input actions and sound buses.
fn web_settings(
    settings: &mut Value,
    defaults: &Value,
    root: Option<&Path>,
    images: &mut Images,
) -> Result<(), String> {
    // The browser picks its own render quality and output signal.
    for key in ["quality", "display"] {
        settings[key] = defaults[key].clone();
    }
    // An action's touch button names its picture by Library id, as a sprite does.
    for action in settings["input"]["actions"]
        .as_array_mut()
        .into_iter()
        .flatten()
    {
        if let Some(path) = action["touch_image"].as_str().map(str::to_owned) {
            action["touch_image"] = json!(images.embed(&path, root)?.id);
        }
    }
    let sound = &settings["sound"];
    if ["master_volume", "music_volume", "sfx_volume"]
        .iter()
        .any(|k| !within(&sound[*k], 0., 2.))
    {
        return Err("Invalid sound settings: keep each volume within 0 to 2".into());
    }
    let actions = settings["input"]["actions"].as_array().unwrap();
    let mut names = HashSet::new();
    if actions.len() > 64 {
        return Err("Too many input actions: use up to 64 for Loom".into());
    }
    for a in actions {
        let name = a["name"].as_str().unwrap_or_default();
        let bindings = |v: &Value| {
            v.as_array()
                .is_some_and(|list| list.len() <= 16 && list.iter().all(web_binding))
        };
        let composite = &a["composite"];
        let processors = a["processors"].as_array().map_or(&[][..], Vec::as_slice);
        if !short(name)
            || !names.insert(name.to_lowercase())
            || !bindings(&a["bindings"])
            || !(composite.is_null()
                || ["left", "right", "up", "down"]
                    .iter()
                    .all(|k| bindings(&composite[*k])))
            || processors.len() > 8
            || !processors.iter().all(|p| match p["processor"].as_str() {
                Some("DeadZone") => within(&p["min"], 0., 1.) && within(&p["max"], 0., 1.),
                Some("Scale") => within(&p["x"], -100., 100.) && within(&p["y"], -100., 100.),
                Some("Invert" | "Normalize") => true,
                _ => false,
            })
            || !(a["map"].is_null() || short(a["map"].as_str().unwrap_or_default()))
            || !(a["player"].is_null() || within(&a["player"], 0., 8.))
        {
            return Err(format!(
                "Invalid input action {name}: use a unique name up to 64 characters, known keys and buttons, up to 16 bindings per list and up to 8 processors"
            ));
        }
    }
    Ok(())
}

fn short(text: &str) -> bool {
    !text.trim().is_empty() && text.chars().count() <= 64 && !text.chars().any(char::is_control)
}

/// A binding to a key, button or axis the player knows by name.
fn web_binding(b: &Value) -> bool {
    use blockloom_core::input::{GAMEPAD_AXES, GAMEPAD_BUTTONS};
    let named = |k: &str, names: &[&str]| b[k].as_str().is_some_and(|n| names.contains(&n));
    match b["binding"].as_str() {
        // A single printable character works as itself.
        Some("Key") => b["key"].as_str().is_some_and(|k| {
            blockloom_core::sense::KEY_NAMES.contains(&k) || {
                let mut chars = k.chars();
                chars
                    .next()
                    .is_some_and(|c| !c.is_whitespace() && !c.is_control())
                    && chars.next().is_none()
            }
        }),
        Some("Mouse") => matches!(b["button"].as_str(), Some("Left" | "Right" | "Middle")),
        Some("GamepadButton") => named("button", GAMEPAD_BUTTONS),
        Some("GamepadAxis") => named("axis", GAMEPAD_AXES) && within(&b["direction"], -1., 1.),
        Some("MouseDelta") => named("axis", &["x", "y"]) && within(&b["direction"], -1., 1.),
        _ => false,
    }
}

/// Checks a physics material library and layer matrix the browser player can use.
fn web_library(physics: &Value) -> Result<(), String> {
    let layers = &physics["layers"];
    let pairs = |k: &str| {
        layers[k].as_array().is_none_or(|list| {
            list.len() <= 528
                && list.iter().all(|pair| {
                    within(&pair[0], 1., 32.)
                        && within(&pair[1], 1., 32.)
                        && pair[0].as_f64() <= pair[1].as_f64()
                })
        })
    };
    if physics.get("cooking").is_some()
        || !within(&physics["schema_version"], 0., 1.)
        || !pairs("disabled_3d")
        || !pairs("disabled_2d")
        || !layers["names"].as_array().is_none_or(|names| {
            names.len() <= 32
                && names
                    .iter()
                    .all(|n| n.as_str().is_some_and(|n| n.chars().count() <= 64))
        })
    {
        return Err(
            "Unsupported physics settings: reset collision cooking and keep 32 layers for Loom"
                .into(),
        );
    }
    let materials = physics["materials"]["materials"].as_array().unwrap();
    if materials.len() > 64 {
        return Err("Too many physics materials: use up to 64 for Loom".into());
    }
    for m in materials {
        let body = &m["material"];
        let fine = within(&body["bounciness"], 0., 1.)
            && if m["dimension"] == "Three" {
                within(&body["static_friction"], 0., 1000.)
                    && within(&body["dynamic_friction"], 0., 1000.)
            } else {
                within(&body["friction"], 0., 1000.)
            };
        if !fine
            || !valid_id(m["id"].as_str().unwrap_or_default())
            || !short(m["name"].as_str().unwrap_or_default())
        {
            return Err(format!(
                "Invalid physics material {}: check its name, friction and bounciness",
                m["name"]
            ));
        }
    }
    Ok(())
}

/// Checks a player camera the browser can turn, zoom and pull in from walls.
fn web_player_camera(rig: &Value, camera: bool) -> Result<(), String> {
    let flags = [
        "enabled",
        "look",
        "invert_y",
        "turn_body",
        "collision",
        "zoom",
        "eye_follows_stance",
    ];
    let ranges = [
        ("player", 0., 7.),
        ("sensitivity", 0., 100.),
        ("stick_speed", 0., 10_000.),
        ("min_pitch", -89., 89.),
        ("max_pitch", -89., 89.),
        ("smoothing", 0., 10.),
        ("collision_radius", 0., 100.),
        ("min_distance", 0., 1000.),
        ("zoom_min", 0.1, 1000.),
        ("zoom_max", 0.1, 1000.),
        ("zoom_speed", 0., 1000.),
        ("look_ahead", 0., 1000.),
        ("look_ahead_smoothing", 0., 10.),
    ];
    let fine = camera
        && flags.iter().all(|k| rig[*k].is_boolean())
        && ranges
            .iter()
            .all(|(k, low, high)| within(&rig[*k], *low, *high))
        && rig["player"].is_u64()
        && rig["min_pitch"].as_f64() <= rig["max_pitch"].as_f64()
        && (rig["zoom"] == false || rig["zoom_min"].as_f64() <= rig["zoom_max"].as_f64())
        && rig["dead_zone"]
            .as_array()
            .is_some_and(|d| d.len() == 2 && d.iter().all(|n| within(n, 0., 1000.)));
    if !fine {
        return Err("Invalid player camera: give the actor a Camera and keep pitch within -89 to 89 and zoom within 0.1 to 1000".into());
    }
    Ok(())
}

/// Checks a `Parent` the browser player can follow: another actor in this scene, with no loop.
fn web_parent(
    scene: &blockloom_core::project::Scene,
    actor: &blockloom_core::project::Actor,
) -> Result<(), String> {
    let Some(mut up) = actor.parent() else {
        return Ok(());
    };
    if actor
        .parent_offset()
        .is_some_and(|o| o.iter().any(|n| n.is_nan() || n.abs() > 1e6))
    {
        return Err("Invalid parent offset: keep it within ±1000000".into());
    }
    for _ in 0..=scene.actors.len() {
        if up == actor.id {
            return Err("Parent loop: hang the actor off one that isn't under it".into());
        }
        let Some(parent) = scene.actors.iter().find(|a| a.id == up) else {
            return Err(format!(
                "Missing parent {up}: choose an actor in this scene"
            ));
        };
        match parent.parent() {
            Some(next) => up = next,
            None => return Ok(()),
        }
    }
    Err("Parent loop: hang the actor off one that isn't under it".into())
}

/// Keeps a Material that Loom's `validateSurface` plays: its dials, normal map and built-in effect.
fn web_material(part: &mut Value, root: Option<&Path>, images: &mut Images) -> Result<(), String> {
    // An instance already holds its file's values, and Loom cannot follow the link.
    part.as_object_mut().unwrap().remove("source");
    let m = &mut part["material"];
    if !within(&m["metallic"], 0., 1.)
        || !within(&m["roughness"], 0., 1.)
        || !within(&m["emissive_energy"], 0., 100.)
        || !color(m["emissive"].as_str().unwrap_or_default())
    {
        return Err("Invalid material: keep metallic and roughness within 0 to 1, emission within 0 to 100 and its color #RRGGBB".into());
    }
    let normal = m["normal_texture"].as_str().unwrap_or_default().to_owned();
    if !normal.is_empty() {
        m["normal_texture"] = json!(images.embed(&normal, root)?.id);
    }
    let effect = &m["shader"];
    if !effect.is_null() {
        if !within(&effect["speed"], 0., 100.)
            || !within(&effect["strength"], 0., 1.)
            || !color(effect["color"].as_str().unwrap_or_default())
        {
            return Err("Invalid material effect: keep the speed within 0 to 100, the amount within 0 to 1 and the color #RRGGBB".into());
        }
        if effect["source"] != "" {
            return Err(format!(
                "Unsupported shader {}: clear the effect's shader file for the web",
                effect["source"]
            ));
        }
    }
    let mut expected = native(&SurfaceMaterial::default());
    for key in [
        "metallic",
        "roughness",
        "emissive",
        "emissive_energy",
        "double_sided",
        "normal_texture",
        "shader",
    ] {
        expected[key] = m[key].clone();
    }
    unplayable("material", m, &expected)
}

/// Keeps a point or spot Light with the dials Loom's `validateSurface` plays.
/// A 2D Sprite: Loom draws its flips, order and Y-sort. The settings that
/// need the desktop's sprite effect shader or extra quads are named.
fn web_sprite(part: &Value) -> Result<(), String> {
    let s = &part["sprite"];
    let mut set = Vec::new();
    if !s["slice"].is_null() {
        set.push("nine-slice");
    }
    if !s["stack"].is_null() {
        set.push("stack");
    }
    if s["palette"].as_str().is_some_and(|p| !p.is_empty()) {
        set.push("palette");
    }
    if s["outline_width"].as_f64().is_some_and(|w| w != 0.) {
        set.push("outline");
    }
    if s["glow"].as_f64().is_some_and(|g| g != 0.) {
        set.push("glow");
    }
    if s["casts_shadow"] == true {
        set.push("shadow casting");
    }
    if set.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "Loom does not support the sprite's {} yet",
            set.join(", ")
        ))
    }
}

fn web_light(part: &Value) -> Result<(), String> {
    let l = &part["light"];
    if !matches!(l["kind"].as_str(), Some("Point" | "Spot")) {
        return Err(format!(
            "Unsupported light kind {}: use a point or spot light for the web",
            l["kind"]
        ));
    }
    if !within(&l["intensity"], 0., 1e6)
        || !within(&l["range"], 0.01, 1e4)
        || !within(&l["inner_angle"], 0., 89.)
        || !within(&l["outer_angle"], 1., 89.)
        || l["inner_angle"].as_f64() > l["outer_angle"].as_f64()
        || !color(l["color"].as_str().unwrap_or_default())
    {
        return Err("Invalid light: keep the power within 1000000, the range within 0.01 to 10000, the cone within 89 degrees and the color #RRGGBB".into());
    }
    let mut expected = native(&LightSpec::default());
    for key in [
        "kind",
        "intensity",
        "color",
        "range",
        "inner_angle",
        "outer_angle",
        "shadows",
    ] {
        expected[key] = l[key].clone();
    }
    unplayable("light", l, &expected)
}

/// The browser runs an emitter on the native CPU pool, up to 4096 live
/// particles each, and draws soft round sprites.
fn web_emitter(part: &mut Value) -> Result<(), String> {
    use blockloom_core::{
        material::ParticleSpec,
        vfx::{Flipbook, RibbonSpec, SpawnShape, UpdateModule},
    };
    let spec: ParticleSpec = serde_json::from_value(part["emitter"].clone())
        .map_err(|_| "Invalid emitter: save the project again")?;
    let render = &spec.render;
    let unsupported = if spec.ribbon.enabled {
        Some("ribbons: turn the ribbon off")
    } else if spec.shape == SpawnShape::MeshSurface {
        Some("mesh-surface spawn shape: use a point, sphere, box or cone")
    } else if !render.flipbook.image.is_empty() {
        Some("particle images: clear the flipbook image")
    } else if render.lit {
        Some("lit particles: turn Lit off")
    } else if render.soft > 0. {
        Some("soft particles: set Soft to 0")
    } else {
        None
    };
    if let Some(what) = unsupported {
        return Err(format!("Unsupported emitter {what} for the Loom version"));
    }
    let mut normal = spec.clone();
    normal.normalize();
    let colors = [&spec.color_start, &spec.color_end]
        .into_iter()
        .chain(render.color.keys.iter().map(|k| &k.color))
        .all(|c| color(c));
    let targets = spec.modules.iter().all(|m| match m {
        UpdateModule::Attractor { target, .. } => valid_name(target) || target.is_empty(),
        _ => true,
    });
    if normal != spec || spec.speed.is_nan() || spec.speed > 1e5 || !colors || !targets {
        return Err("Invalid emitter: keep its dials in the inspector's ranges, its colors #RRGGBB and each attractor target a short actor name".into());
    }
    // Unused here, so reset to defaults Loom checks exactly.
    let e = &mut part["emitter"];
    e["ribbon"] = native(&RibbonSpec::default());
    e["render"]["flipbook"] = native(&Flipbook::default());
    e["render"]["translucency"] = json!(0.0);
    Ok(())
}

/// JSON as the project file writes it, so `f32` dials compare as their shortest text.
fn native(value: &impl serde::Serialize) -> Value {
    serde_json::from_slice(&serde_json::to_vec(value).unwrap()).unwrap()
}

fn unplayable(what: &str, actual: &Value, expected: &Value) -> Result<(), String> {
    let mut off = Vec::new();
    differences(actual, expected, "", &mut off);
    if off.is_empty() {
        return Ok(());
    }
    Err(format!(
        "Loom cannot play {what} {} yet: reset them for the web",
        off.join(", ")
    ))
}

fn integer(v: &Value, key: &str) -> u64 {
    v[key].as_u64().unwrap_or_default()
}
fn within(n: &Value, min: f64, max: f64) -> bool {
    n.as_f64().is_some_and(|x| (min..=max).contains(&x))
}

#[derive(Default)]
struct Images {
    meshes: serde_json::Map<String, Value>,
    model_paths: HashMap<String, (String, [f64; 3])>,
    paths: HashMap<String, Sprite>,
    items: serde_json::Map<String, Value>,
    area: u64,
    extra: usize,
    nodes: usize,
    sounds: usize,
}
#[derive(Clone)]
struct Sprite {
    id: String,
    width: u32,
    height: u32,
}
impl Sprite {
    fn grid(&self, cols: u64, rows: u64, max: u64) -> bool {
        (1..=max).contains(&cols)
            && (1..=max).contains(&rows)
            && u64::from(self.width).is_multiple_of(cols)
            && u64::from(self.height).is_multiple_of(rows)
    }
}

impl Images {
    fn embed(&mut self, path: &str, root: Option<&Path>) -> Result<Sprite, String> {
        if let Some(sprite) = self.paths.get(path) {
            return Ok(sprite.clone());
        }
        if self.paths.len() >= 64 {
            return Err("Too many images: use up to 64 distinct images".into());
        }
        let root = root.ok_or("Missing project folder: save the project with its images first")?;
        let bytes = read_asset(root, path, "image")?;
        let invalid = |e| format!("Invalid image {path} ({e}): reimport a still PNG, JPEG or WebP");
        let format = image::guess_format(&bytes).map_err(invalid)?;
        if !matches!(
            format,
            ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP
        ) || ImageFormat::from_path(path).ok() != Some(format)
        {
            return Err(format!(
                "Unsupported image {path}: use a PNG, JPEG or WebP with its correct extension"
            ));
        }
        let reader = || ImageReader::with_format(Cursor::new(&bytes), format);
        let (width, height) = reader().into_dimensions().map_err(invalid)?;
        let area = u64::from(width) * u64::from(height);
        if width > 8192
            || height > 8192
            || area > 16 * 1024 * 1024
            || self.area + area > 32 * 1024 * 1024
        {
            return Err(format!(
                "Oversized image {path}: keep each edge within 8192 pixels, each image within 16 Mi pixels and the game within 32 Mi pixels"
            ));
        }
        let animated = match format {
            ImageFormat::Png => image::codecs::png::PngDecoder::new(Cursor::new(&bytes))
                .map_err(invalid)?
                .is_apng()
                .map_err(invalid)?,
            ImageFormat::WebP => image::codecs::webp::WebPDecoder::new(Cursor::new(&bytes))
                .map_err(invalid)?
                .has_animation(),
            _ => false,
        };
        if animated {
            return Err(format!(
                "Animated image {path}: use a still sprite sheet instead"
            ));
        }
        let image = reader().decode().map_err(invalid)?;
        if image.color().bits_per_pixel() > 8 * u16::from(image.color().channel_count()) {
            return Err(format!(
                "High precision image {path}: convert to 8 bits per channel first"
            ));
        }
        let name = Path::new(path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        if name.encode_utf16().count() > 64 || private_text(name) {
            return Err(format!(
                "Unsupported image name {name}: use a short filename without links or credentials"
            ));
        }
        // FNV-1a over the normalized path keeps IDs stable without writing assets.index.
        let hash = path
            .bytes()
            .fold(0x6c62272e07bb014262b821756295c58d_u128, |h, b| {
                (h ^ u128::from(b)).wrapping_mul(0x1000000000000000000013b)
            });
        let id = format!("image-{hash:032x}");
        if self.items.contains_key(&id) {
            return Err(format!("Duplicate image ID for {path}: rename the file"));
        }
        let pixels = pack_image(image.into_rgba8().as_raw());
        let chars: usize = pixels.iter().map(String::len).sum();
        self.extra +=
            chars + pixels.len() * 3 + 1 - json!(["media1", pixels.len(), chars]).to_string().len();
        self.nodes += pixels.len() + 5;
        self.area += area;
        self.items.insert(
            id.clone(),
            json!({"name":name,"width":width,"height":height,"pixels":pixels}),
        );
        let sprite = Sprite { id, width, height };
        self.paths.insert(path.to_string(), sprite.clone());
        Ok(sprite)
    }
}

fn read_asset(root: &Path, path: &str, what: &str) -> Result<Vec<u8>, String> {
    let bad = || {
        format!(
            "Unsafe {what} path {path}: use an ordinary file under assets/ without hidden folders, links or traversal"
        )
    };
    if !path.starts_with("assets/")
        || assets::normalize(path).as_deref() != Some(path)
        || path.split('/').any(|p| p.starts_with('.'))
    {
        return Err(bad());
    }
    let mut file = root
        .canonicalize()
        .map_err(|_| "Missing project folder: reopen the original project")?;
    let base = file.join("assets");
    for part in path.split('/') {
        file.push(part);
        let meta = file.symlink_metadata().map_err(|_| {
            format!("Missing {what} {path}: restore it in the original project folder")
        })?;
        if meta.is_symlink() {
            return Err(bad());
        }
    }
    if !file.is_file() || !file.canonicalize().map_err(|_| bad())?.starts_with(base) {
        return Err(bad());
    }
    let mut bytes = Vec::new();
    fs::File::open(file)
        .and_then(|f| f.take((64 * MIB + 1) as u64).read_to_end(&mut bytes))
        .map_err(|_| format!("Unreadable {what} {path}: check file permissions"))?;
    if bytes.len() > 64 * MIB {
        return Err(format!(
            "Large {what} {path}: reduce the source file to 64 MiB or less"
        ));
    }
    Ok(bytes)
}

// rgba1 accepts raw blocks when stored and decoded lengths match.
fn pack_image(bytes: &[u8]) -> Vec<String> {
    let mut data = (bytes.len() as u32).to_le_bytes().to_vec();
    for block in bytes.chunks(65536) {
        let (mut a, mut b) = (1u32, 0u32);
        for &byte in block {
            a = (a + u32::from(byte)) % 65521;
            b = (b + a) % 65521;
        }
        data.extend((block.len() as u32).to_le_bytes());
        data.extend(((b << 16) | a).to_le_bytes());
        data.extend(block);
    }
    std::iter::once("rgba1".to_owned())
        .chain(
            data.chunks(6144)
                .map(|chunk| STANDARD.encode(chunk).replace('/', ".")),
        )
        .collect()
}

// Use the instruction set supported by the editable project format.
const BLOCKS: &str = "WhenStarted SetPrecipitation StrikeLightning SetLightningRate PuffSmoke SetTrailEnabled SetParallax SetSpriteDial BindAction ClearActionBindings RumbleGamepad CameraShake SetLetterbox FadeScreen CastRay CastBall OverlapBall FindClosest AddTorque ControllerMove JointAct SetLightShadows SetExposure SetFogDensity SetWind SetLightIntensity SetEmissiveStrength SetTimeOfDay AdvanceTime BlendWeather WhenWeather SetClouds SetCloudLayer SetRayTracing SetGiBounces SetGiSamples SetParent SetTimeScale Hitstop NavigateTo TweenScale TweenRotation TweenColor PluginBlock WhenPlugin SetRenderSetting SetShadowDistance PlaySound PlaySoundAt StopSound StopEmitterSound RetuneEmitterSound SetReverb SetSoundVolume SetSoundPitch SetBusVolume PauseGame ResumeGame SetMouseLocked MotorAct SetMotor SetController WhenMotor SetCameraView SetCameraPitch SetCameraFov SetLook2d SaveVariable ClearSavedVariable SwitchSaveSlot DeleteSaveSlot WhenTouched WhenClicked WhenKeyPressed WhenActionPressed WhenMessage WhenCollision WhenEnterRoom WhenAnimationEnds WhenAnimationMarker WhenSceneStarts WhenSceneEnds WhenParticles Broadcast Wait WaitUntil If While IfElse Repeat Forever Return EscapeLoop ContinueLoop StopAll SwitchScene CreateClone CreateActor DeleteActor WhenCloned Move GoTo ChangePosition Glide Turn SetRotation PointTowards SetScale SetBody SetTrigger SetCollisionLayer SetCollisionMask SetDensity SetMass AddForce ApplyImpulse SetVelocity SetGravity Say SetVisible SetColor BurstParticles SetEmitterDial SetEmitterPlaying StopTweens PlayAnimation StopAnimation SetAnimationSpeed FireAnimationTrigger PaintTile SetVariable ChangeVariable AddToList DeleteOfList DeleteAllOfList ReverseList ShiftList InsertIntoList ReplaceItemOfList LoadJsonIntoList LoadJsonIntoDict SetDictValue DeleteDictKey DeleteAllOfDict CallBlock BranchCallBlock RunBranch BlockHeader";
const REPORTERS: &str = "TimeOfDay CurrentWeather IsNight SunElevation Atmosphere ActorLocalPosition MyLocalPosition MyParent IsClone NewActor TouchCount TouchX TouchY LightLevel QueryNumber QueryText RayHit RayDistance AngularVelocity JointNumber ActionDown ActionPressed ActionReleased ActionValue ActorCount ActorPosition Add And AnimationPlaying BusVolume CameraAtBounds CameraDirection CameraPosition CameraZoom Case CircleHit CollisionLayer ControllerNumber ControllerText CurrentClip CurrentFrame CurrentQuality CurrentScene DictAsJson DictHasKey DictKeys DictLength DictValue DistanceTo Div Eq False GamePaused GamepadAxis GamepadButtonDown GamepadConnected Gt Gte IndexOf IsGrounded IsScreenShaking IsTrigger IsTweening Join KeyDown LastIndexOf Length LetterOf ListAmount ListAsJson ListContains ListIsEmpty ListItem ListItemExists ListItemNumber ListLength Lt Lte Mass Math Mod MotorNumber MotorText MouseButtonDown MouseDeltaX MouseDeltaY MouseDown MouseLocked MouseX MouseY Mul MyPosition MyRotation Neq NewLine Not Or ParticleCount ParticleEventCount ParticleEventPosition Random RoomContaining Round SaveSlot SaveSlots SceneNames SoundPlaying Sub Tab TileAt Timer Touching True Velocity";

/// The `set [look] to` dials the web player follows: the 2D camera's.
const LOOK_DIALS: &str = "Zoom ZoomHeight Shake Hitstop BoundsLeft BoundsRight BoundsBottom BoundsTop LockX LockY PixelSnap";

/// The `set sprite [dial] to` dials the web player follows: all but the
/// effect shader's palette and outline.
const SPRITE_DIALS: &str = "FlipX FlipY Order YSort Pop FloatNumber";

/// Layers and ragdolls may name a body part (`left arm`), which Loom doesn't
/// know: puts the bone's own name there.
fn name_bones(spec: &mut Value, skeleton: &Value) {
    let Ok(ik) = serde_json::from_value::<ModelIk>(spec["ik"].clone()) else {
        return;
    };
    let names: Vec<&str> = skeleton["names"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let bone = |word: &str| {
        if names.contains(&word) {
            return None;
        }
        let (named, climb) = ik.part(word)?;
        let mut at = names.iter().position(|name| *name == named)?;
        for _ in 0..climb {
            at = usize::try_from(skeleton["parents"][at].as_i64()?).ok()?;
        }
        names.get(at).map(|name| json!(name))
    };
    let rename = |bones: Option<&mut Value>| {
        for name in bones.and_then(Value::as_array_mut).into_iter().flatten() {
            if let Some(own) = name.as_str().and_then(bone) {
                *name = own;
            }
        }
    };
    let layers = spec.get_mut("layers").and_then(Value::as_array_mut);
    for layer in layers.into_iter().flatten() {
        rename(layer.get_mut("bones"));
    }
    if let Some(ragdoll) = spec.get_mut("ragdoll") {
        rename(ragdoll.get_mut("bones"));
    }
}

/// Whether a script anywhere under `v` uses the `kind` block.
fn uses_block(v: &Value, kind: &str) -> bool {
    match v {
        Value::Object(map) => {
            v["kind"]["type"] == kind || map.values().any(|child| uses_block(child, kind))
        }
        Value::Array(items) => items.iter().any(|child| uses_block(child, kind)),
        _ => false,
    }
}

fn audit_blocks(v: &Value, at: &str, errors: &mut Vec<String>) {
    match v {
        Value::Object(map) => {
            if v["kind"]["type"] == "SetReverb" {
                let preset = v["kind"]["preset"].as_str().unwrap_or_default();
                if blockloom_core::soundscape::ReverbSpec::preset(preset).is_none() {
                    errors.push(format!(
                        "{at}: unknown reverb preset {preset}: choose an existing room"
                    ));
                }
            }
            if v["kind"]["type"] == "SetScoreIntensity" {
                errors.push(format!(
                    "{at}: SetScoreIntensity needs desktop Play: remove this block before exporting to Loom"
                ));
            } else if let Some(kind) = v["kind"]["type"].as_str()
                && !BLOCKS.split_whitespace().any(|k| k == kind)
                && !(kind == "Verb"
                    && matches!(
                        v["kind"]["verb"].as_str(),
                        Some("go_limp" | "get_up" | "look_at" | "stop_looking")
                    ))
            {
                errors.push(format!(
                    "{at}: Loom does not support the {} block yet",
                    v["kind"]["verb"].as_str().unwrap_or(kind)
                ));
            }
            // Loom draws a sprite's flips, order, Y-sort, pop and floating
            // numbers, not its palette or outline.
            if v["kind"]["type"] == "SetSpriteDial" {
                let dial = v["kind"]["dial"].as_str().unwrap_or_default();
                if !SPRITE_DIALS.split_whitespace().any(|d| d == dial) {
                    errors.push(format!(
                        "{at}: Loom does not support the {dial} sprite dial yet"
                    ));
                }
            }
            // Loom draws the 2D camera's pose, zoom and shake, but not its
            // roll or the screen effects on top.
            if v["kind"]["type"] == "SetLook2d" {
                let dial = v["kind"]["dial"].as_str().unwrap_or_default();
                if dial == "Rotation" {
                    errors.push(format!("{at}: Loom cannot turn the 2D view yet"));
                } else if !LOOK_DIALS.split_whitespace().any(|d| d == dial) {
                    errors.push(format!(
                        "{at}: Loom does not support the {dial} 2D look dial yet"
                    ));
                }
            }
            if v["kind"] == "Structured" {
                errors.push(format!(
                    "{at}: replace structured data with a number, text or boolean"
                ));
            }
            if let Some(kind @ ("PluginBlock" | "WhenPlugin")) = v["kind"]["type"].as_str() {
                let shape = if kind == "PluginBlock" {
                    "statement"
                } else {
                    "hat"
                };
                let plugin = v["kind"]["plugin"].as_str().unwrap_or_default();
                let block = v["kind"]["block"].as_str().unwrap_or_default();
                if let Err(reason) = plugins::block(plugin, block, shape) {
                    errors.push(format!("{at}: {reason}"));
                }
            }
            if v["kind"] == "Op" && v["op"] == "PluginRead" {
                let text = |i: usize| match &v["args"][i] {
                    arg if arg["kind"] == "Text" => arg["value"].as_str(),
                    _ => None,
                };
                match (text(0), text(1)) {
                    (Some(plugin), Some(block)) => {
                        if let Err(reason) = plugins::block(plugin, block, "reporter") {
                            errors.push(format!("{at}: {reason}"));
                        }
                    }
                    _ => errors.push(format!(
                        "{at}: name the plugin and its reporter as text for Loom"
                    )),
                }
            } else if v["kind"] == "Op" && !REPORTERS.split_whitespace().any(|k| v["op"] == k) {
                errors.push(format!("{at}: replace unsupported reporter {}", v["op"]));
            }
            for child in map.values() {
                audit_blocks(child, at, errors);
            }
        }
        Value::Array(items) => {
            for child in items {
                audit_blocks(child, at, errors);
            }
        }
        _ => {}
    }
}

fn private_text(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    [
        "http:",
        "https:",
        "file:",
        "javascript:",
        "data:",
        "\\",
        "../",
        "assets/",
        "<script",
        "-----begin ",
        "github_pat_",
        "ghp_",
        "gho_",
        "ghu_",
        "ghs_",
        "ghr_",
    ]
    .iter()
    .any(|token| lower.contains(token))
        || lower.split_whitespace().any(|w| {
            (w.starts_with('/') && w.len() > 1)
                || (w.contains('/') && w.rsplit('/').next().is_some_and(|t| t.contains('.')))
                || (w.contains("sk-") && w.len() >= 15)
                || (w.contains("akia") && w.len() >= 20)
        })
        || lower
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .any(|w| w == "bearer")
            && lower.contains(char::is_whitespace)
        || [
            "password", "token", "secret", "apikey", "api-key", "api_key", "api key",
        ]
        .iter()
        .any(|key| {
            lower
                .match_indices(key)
                .any(|(i, _)| lower[i + key.len()..].trim_start().starts_with([':', '=']))
        })
}

fn inspect(v: &Value, at: &str, depth: usize, nodes: &mut usize) -> Result<(), String> {
    if *nodes == 0 || depth > 48 {
        return Err(format!(
            "{at}: reduce block nesting or split up the project"
        ));
    }
    *nodes -= 1;
    match v {
        Value::Object(map) => {
            for (key, value) in map {
                if key.encode_utf16().count() > 80
                    || matches!(key.as_str(), "constructor" | "prototype" | "__proto__")
                {
                    return Err(format!("{at}: rename the reserved or oversized key"));
                }
                inspect(value, &format!("{at}.{key}"), depth + 1, nodes)?;
            }
        }
        Value::Array(items) => {
            let limit = match at.rsplit('.').next().unwrap_or_default() {
                "tiles" => 4096,
                "variables" | "lists" | "dicts" | "globals" | "global_lists" | "global_dicts"
                | "block_defs" => 256,
                "floating_values" | "comments" => 512,
                "args" => 128,
                "branches" | "transitions" | "points" => 16,
                _ => 2048,
            };
            if items.len() > limit {
                return Err(format!("{at}: keep at most {limit} items"));
            }
            for (i, item) in items.iter().enumerate() {
                inspect(item, &format!("{at}[{i}]"), depth + 1, nodes)?;
            }
        }
        Value::String(s) => {
            let scene_path = depth == 3 && at.starts_with("game.scenes[") && at.ends_with("].path");
            if s.encode_utf16().count() > 8192
                || s.contains('\0')
                || (!scene_path && private_text(s))
            {
                return Err(format!(
                    "{at}: shorten the text and remove credentials, links or file paths before publishing"
                ));
            }
        }
        Value::Number(n) if n.as_f64().is_none_or(|x| x.abs() > 1e15) => {
            return Err(format!("{at}: reduce the number to within ±1e15"));
        }
        _ => {}
    }
    Ok(())
}

#[test]
fn simulation_loom_copy_only_hides_with_permission_and_keeps_the_original() {
    use blockloom_core::simulation::{Fallback, Graph, Preset};
    let mut project = Project::starter("Rain", Mode::TwoD);
    let ordinary = web_copy(&project, None).unwrap();
    project.simulation = Some(Graph::preset(Preset::Ink));
    assert!(
        web_copy(&project, None)
            .unwrap_err()
            .contains("CPU simulation")
    );
    project.simulation.as_mut().unwrap().fallback = Fallback::Hide;
    let source = project.clone();
    assert_eq!(web_copy(&project, None).unwrap(), ordinary);
    assert_eq!(project, source);
}
