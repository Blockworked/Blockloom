//! A portable sound family is a folder of WAVs and its bake manifest.
use super::{SharedState, auto_save, emit, graph_mut, lock, project_dir, push_undo, reindex};
use crate::{
    AppHandle,
    sfx::{Recipe, VARIANTS, VERSION},
};
use blockloom_core::{
    assets,
    blocks::{
        ActorGraph, BlockPiece, BlockShape, Instruction, InstructionKind as K, default_block_color,
    },
    files, pipeline,
    sound::SoundBus,
    value::{Op, Value},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u32,
    name: String,
    recipe: Recipe,
    variants: Vec<Clip>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Clip {
    id: u8,
    file: String,
    sha256: String,
}

#[derive(Debug, Serialize)]
pub(crate) struct Family {
    path: String,
    name: String,
    recipe: Recipe,
    sounds: Vec<String>,
}

fn check_name(name: &str) -> Result<(), String> {
    if !name.is_empty()
        && name.len() <= 48
        && name.trim() == name
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || " _-".contains(c))
    {
        Ok(())
    } else {
        Err("Invalid sound name: use up to 48 bytes of letters, numbers, spaces, hyphens or underscores".into())
    }
}

/// Walk each component so a linked folder cannot redirect a bake or verification.
fn folder(root: &Path, relative: &str, create: bool) -> Result<PathBuf, String> {
    let bad = || {
        "Invalid sound folder: choose a folder under assets without links or hidden files"
            .to_string()
    };
    if !relative.starts_with("assets/") || assets::normalize(relative).as_deref() != Some(relative)
    {
        return Err(bad());
    }
    let mut path = root.to_owned();
    for part in relative.split('/') {
        if !assets::is_valid_name(part) || part.starts_with('.') {
            return Err(bad());
        }
        path.push(part);
        if create && !path.try_exists().map_err(|_| bad())? {
            fs::create_dir(&path)
                .map_err(|e| format!("Cannot create {relative} ({e}): check folder permissions"))?;
        }
        if !path.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            return Err(bad());
        }
    }
    Ok(path)
}

fn read(path: &Path, limit: usize) -> Result<Vec<u8>, String> {
    let bad = || {
        format!(
            "Missing or invalid {}: restore the baked file or bake a new family",
            path.display()
        )
    };
    if !path.symlink_metadata().is_ok_and(|m| m.is_file()) {
        return Err(bad());
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .and_then(|f| f.take(limit as u64 + 1).read_to_end(&mut bytes))
        .map_err(|_| bad())?;
    if bytes.len() > limit {
        return Err(bad());
    }
    Ok(bytes)
}

fn family(path: &str, manifest: Manifest) -> Family {
    let parent = assets::parent_of(path);
    Family {
        path: path.into(),
        name: manifest.name,
        recipe: manifest.recipe,
        sounds: manifest
            .variants
            .into_iter()
            .map(|clip| format!("{parent}/{}", clip.file))
            .collect(),
    }
}

fn write(root: &Path, name: &str, recipe: Recipe) -> Result<Family, String> {
    check_name(name)?;
    recipe.validate()?;
    let parent = folder(root, "assets/sounds", true)?;
    let destination = parent.join(name);
    if destination.symlink_metadata().is_ok() {
        return Err(format!(
            "A sound folder named {name} already exists: choose a new name"
        ));
    }
    let failed =
        |e| format!("Cannot bake {name} ({e}): check folder permissions, free space and the name");
    let staged = tempfile::Builder::new()
        .prefix(".sfx-")
        .tempdir_in(&parent)
        .map_err(failed)?;
    let mut variants = Vec::new();
    for id in 1..=VARIANTS {
        let file = format!("{name}-{id}.wav");
        let wav = recipe.wav(id)?;
        files::write_atomic(&staged.path().join(&file), &wav)?;
        variants.push(Clip {
            id,
            file,
            sha256: format!("{:x}", Sha256::digest(wav)),
        });
    }
    let manifest = Manifest {
        version: VERSION,
        name: name.into(),
        recipe,
        variants,
    };
    let filename = format!("{name}.sfx.json");
    files::write_atomic(
        &staged.path().join(&filename),
        serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?,
    )?;
    fs::rename(staged.path(), &destination).map_err(failed)?;
    Ok(family(
        &format!("assets/sounds/{name}/{filename}"),
        manifest,
    ))
}

fn verify(root: &Path, path: &str) -> Result<Family, String> {
    let bad = || {
        "Invalid sound manifest: select the original .sfx.json file or bake a new family"
            .to_string()
    };
    let (parent, filename) = path.rsplit_once('/').ok_or_else(bad)?;
    if !filename.ends_with(".sfx.json") || !assets::is_valid_name(filename) {
        return Err(bad());
    }
    let dir = folder(root, parent, false)?;
    let manifest: Manifest =
        serde_json::from_slice(&read(&dir.join(filename), 4096)?).map_err(|_| bad())?;
    if manifest.version != VERSION || manifest.variants.len() != usize::from(VARIANTS) {
        return Err(bad());
    }
    check_name(&manifest.name)?;
    for (id, clip) in (1..=VARIANTS).zip(&manifest.variants) {
        if clip.id != id || clip.file != format!("{}-{id}.wav", manifest.name) {
            return Err(bad());
        }
        let wav = manifest.recipe.wav(id)?;
        if clip.sha256 != format!("{:x}", Sha256::digest(&wav))
            || read(&dir.join(&clip.file), wav.len())? != wav
        {
            return Err(format!(
                "{} differs from the recipe: restore the original or bake a new family",
                clip.file
            ));
        }
    }
    Ok(family(path, manifest))
}

pub(crate) fn bake(
    state: &SharedState,
    name: String,
    recipe: Recipe,
    project: Option<PathBuf>,
) -> Result<Family, String> {
    let s = lock(state)?;
    let root = project_dir(&s)?;
    if project.as_ref().is_some_and(|expected| expected != &root) {
        return Err("Project changed: open Sound effects in the intended project".into());
    }
    let result = write(&root, name.trim(), recipe)?;
    reindex(&root);
    for file in &result.sounds {
        let _ = pipeline::note_imported(&root, file, "baked sound effect");
    }
    Ok(result)
}

pub(crate) fn check(state: &SharedState, path: String) -> Result<Family, String> {
    let s = lock(state)?;
    verify(&project_dir(&s)?, &path)
}

/// Literal asset slots keep rename, usage counts and Loom's embed pass working.
fn insert(graph: &mut ActorGraph, family: &Family) -> Result<String, String> {
    let label = format!("Play {} for event", family.name);
    if graph.block_defs.iter().any(
        |def| matches!(def.pieces.first(), Some(BlockPiece::Label { text, .. }) if *text == label),
    ) {
        return Err(format!(
            "{label} already exists: use it under My blocks or rename the existing block"
        ));
    }
    let pieces = vec![
        BlockPiece::Label {
            id: "label".into(),
            text: label,
        },
        BlockPiece::Input {
            id: "event".into(),
            name: "event".into(),
            value_type: Default::default(),
            component: false,
            default_value: None,
            multiline: false,
            ui: None,
        },
    ];
    // Keep the first definition visible beside the open Assets and Inspector panels.
    let (x, y) = if graph.strands.is_empty()
        && graph.floating_values.is_empty()
        && graph.comments.is_empty()
    {
        (0, 0)
    } else {
        graph.next_strand_position()
    };
    let id = graph.create_block(
        pieces,
        BlockShape::Normal,
        default_block_color(),
        x,
        y,
        |block_id| K::BlockHeader {
            block_id: block_id.to_string(),
        },
    );
    let strand = Arc::make_mut(
        graph
            .strands
            .last_mut()
            .expect("create_block adds a header"),
    );
    let event = Value::op(
        Op::Round,
        vec![Value::Param {
            name: "event".into(),
        }],
    );
    let choice = Value::op(Op::Mod, vec![event, Value::number(f64::from(VARIANTS))]);
    for (index, sound) in family.sounds.iter().enumerate() {
        strand.instructions.push(Instruction::new(K::If {
            condition: Value::op(Op::Eq, vec![choice.clone(), Value::number(index as f64)]),
            body: vec![Instruction::new(K::PlaySound {
                sound: Value::text(sound),
                volume: Value::number(100.),
                pitch: Value::number(1.),
                loop_: false,
                bus: SoundBus::Sfx,
            })]
            .into(),
        }));
    }
    Ok(id)
}

pub(crate) fn add_block(
    state: &SharedState,
    app: &AppHandle,
    path: String,
    actor_id: Option<String>,
) -> Result<String, String> {
    let mut s = lock(state)?;
    if s.running || s.paused {
        return Err("Game is running: stop playback before adding a sound block".into());
    }
    if actor_id.is_some() && actor_id != s.actor_id() {
        return Err("Selection changed: select the intended actor again".into());
    }
    let family = verify(&project_dir(&s)?, &path)?;
    let mut graph = graph_mut(&mut s)
        .ok_or("No actor selected: choose an actor for the sound block")?
        .clone();
    let id = insert(&mut graph, &family)?;
    push_undo(&mut s);
    *graph_mut(&mut s).unwrap() = graph;
    auto_save(&mut s);
    emit(app, &mut s);
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sfx::Preset;
    use blockloom_core::{
        blocks::Strand,
        project::Project,
        scene::Mode,
        vm::{Effect, Event, Vm},
    };

    #[test]
    fn verification_refuses_stale_missing_and_untrusted_inputs_without_rebaking() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let recipe = Recipe::new(Preset::Pickup);
        for invalid in ["", "../sfx", "a/b", "x:y", ".hidden", "trailing "] {
            assert!(write(root, invalid, recipe).is_err());
        }
        let original = write(root, "Token", recipe).unwrap();
        let family = verify(root, &original.path).unwrap();
        assert_eq!(family.sounds, original.sounds);
        assert_eq!(family.recipe, original.recipe);
        let path = root.join(&family.path);
        let bytes = fs::read(&path).unwrap();
        for (key, value) in [
            ("/version", serde_json::json!(0)),
            ("/recipe/seed", serde_json::json!(2)),
            ("/variants/1/id", serde_json::json!(1)),
            ("/variants/0/file", serde_json::json!("../other.wav")),
        ] {
            let mut doc: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            *doc.pointer_mut(key).unwrap() = value;
            fs::write(&path, serde_json::to_vec(&doc).unwrap()).unwrap();
            assert!(verify(root, &family.path).is_err());
        }
        fs::write(&path, bytes).unwrap();
        let wav = root.join(&family.sounds[3]);
        fs::write(&wav, b"hand edited").unwrap();
        assert!(verify(root, &family.path).unwrap_err().contains("differs"));
        assert!(write(root, "Token", recipe).is_err());
        assert_eq!(fs::read(&wav).unwrap(), b"hand edited");
        fs::remove_file(&wav).unwrap();
        assert!(verify(root, &family.path).unwrap_err().contains("Missing"));
        assert!(write(root, "Bad", Recipe { pitch: 0, ..recipe }).is_err());
        assert_eq!(fs::read_dir(root.join("assets/sounds")).unwrap().count(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn linked_folders_and_files_are_never_followed() {
        use std::os::unix::fs::symlink;
        let outer = tempfile::tempdir().unwrap();
        let inner = tempfile::tempdir().unwrap();
        let root = inner.path();
        symlink(outer.path(), root.join("assets")).unwrap();
        let recipe = Recipe::new(Preset::Landing);
        assert!(write(root, "Step", recipe).is_err());
        assert!(outer.path().read_dir().unwrap().next().is_none());
        fs::remove_file(root.join("assets")).unwrap();
        let family = write(root, "Step", recipe).unwrap();
        let wav = root.join(&family.sounds[0]);
        let target = outer.path().join("same.wav");
        fs::rename(&wav, &target).unwrap();
        symlink(&target, &wav).unwrap();
        assert!(verify(root, &family.path).is_err());
    }

    fn selector_project(family: &Family) -> Project {
        let mut project = Project::starter("Chimes", Mode::TwoD);
        project.actors.truncate(1);
        project.create_global("sequence").unwrap();
        let graph = &mut project.actors[0].graph;
        *graph = ActorGraph::new();
        let block_id = insert(graph, family).unwrap();
        assert_eq!((graph.strands[0].x, graph.strands[0].y), (0, 0));
        assert!(insert(graph, family).is_err());
        let (x, y) = graph.next_strand_position();
        graph.push_strand(Strand::with_instructions(
            x,
            y,
            vec![
                Instruction::new(K::WhenStarted),
                Instruction::new(K::SetVariable {
                    name: "sequence".into(),
                    value: Value::number(0.),
                }),
                Instruction::new(K::Repeat {
                    count: Value::number(1000.),
                    body: vec![
                        Instruction::new(K::CallBlock {
                            block_id,
                            args: vec![Value::Var {
                                name: "sequence".into(),
                            }],
                        }),
                        Instruction::new(K::ChangeVariable {
                            name: "sequence".into(),
                            value: Value::number(1.),
                        }),
                    ]
                    .into(),
                }),
            ],
        ));
        project
    }

    #[test]
    fn replay_selects_exactly_one_literal_sound_per_event_even_after_an_asset_move() {
        blockloom_core::init();
        let dir = tempfile::tempdir().unwrap();
        let mut family = write(dir.path(), "Step", Recipe::new(Preset::Landing)).unwrap();
        let mut project = selector_project(&family);
        blockloom_core::codegen::compile(&project).unwrap();
        for run in 0..3 {
            if run == 2 {
                let moved = "assets/sounds/changed.wav";
                assert!(project.repoint_asset(&family.sounds[2], moved));
                family.sounds[2] = moved.into();
            }
            let mut vm = Vm::new();
            vm.load(&project);
            vm.fire(Event::Started);
            let mut effects = Vec::new();
            for i in 0..1000 {
                effects.clear();
                vm.tick_at(i as f64, i as f64, &mut effects);
                let [
                    Effect::PlaySound {
                        sound,
                        loop_: false,
                        bus: SoundBus::Sfx,
                        ..
                    },
                ] = effects.as_slice()
                else {
                    panic!("event {i} produced {effects:?}");
                };
                assert_eq!(sound, &family.sounds[i % 4]);
            }
        }
    }

    #[test]
    fn native_and_standalone_web_packages_retain_the_original_wavs() {
        use base64::{Engine, engine::general_purpose::STANDARD};
        use blockloom_core::{build, pack, web_build};

        blockloom_core::init();
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("project");
        fs::create_dir(&root).unwrap();
        let pickup = write(&root, "Coin", Recipe::new(Preset::Pickup)).unwrap();
        let landing = write(&root, "Fall", Recipe::new(Preset::Landing)).unwrap();
        let mut project = selector_project(&pickup);
        insert(&mut project.actors[0].graph, &landing).unwrap();

        // Exercise the real packagers without needing installed players.
        let player = temp.path().join(web_build::PLAYER_WASM);
        fs::write(&player, b"\0asm-player").unwrap();
        fs::write(
            temp.path().join(web_build::PLAYER_GLUE),
            "function init() {}\nexport { init as default };",
        )
        .unwrap();
        let package = |target| {
            build::build(
                &project,
                &root,
                build::target(target).unwrap(),
                &player,
                &temp.path().join("out"),
                Default::default(),
            )
            .unwrap()
        };
        let native = package("x86_64-unknown-linux-gnu");
        let web = package("wasm32-unknown-unknown");
        let html = fs::read_to_string(web.binary).unwrap();
        let (_, data) = html.split_once("id=\"blockloom-data\">").unwrap();
        let bytes = STANDARD
            .decode(data.split_once("</script>").unwrap().0)
            .unwrap();
        let mut decoded = Vec::new();
        flate2::read::GzDecoder::new(&bytes[..])
            .read_to_end(&mut decoded)
            .unwrap();
        for family in [&pickup, &landing] {
            verify(&pack::game_dir(&native.dir), &family.path).unwrap();
            for file in &family.sounds {
                let wav = fs::read(root.join(file)).unwrap();
                let path = format!("game/{file}");
                let offset = decoded
                    .windows(path.len())
                    .position(|name| name == path.as_bytes())
                    .unwrap()
                    + path.len();
                assert_eq!(
                    &decoded[offset..offset + 4],
                    &(wav.len() as u32).to_le_bytes()
                );
                assert_eq!(&decoded[offset + 4..offset + 4 + wav.len()], wav);
            }
        }
    }

    #[test]
    fn loom_embeds_every_variant_with_a_matching_duration_and_onset() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut project = Project::starter("Chimes", Mode::TwoD);
        let pickup = write(root, "Coin", Recipe::new(Preset::Pickup)).unwrap();
        let landing = write(root, "Fall", Recipe::new(Preset::Landing)).unwrap();
        for family in [&pickup, &landing] {
            insert(&mut project.actors[0].graph, family).unwrap();
        }
        let copy = crate::loom_export::web_copy(&project, Some(root)).unwrap();
        let library = copy["plugin_resources"][0]["payload"].as_object().unwrap();
        let mut total = 0;
        for family in [&pickup, &landing] {
            for path in &family.sounds {
                let name = Path::new(path).file_stem().unwrap().to_str().unwrap();
                let entry = library.values().find(|v| v["name"] == name).unwrap();
                let hex = entry["audio"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|s| s.as_str().unwrap())
                    .collect::<String>();
                let pcm: Vec<u8> = (0..hex.len())
                    .step_by(2)
                    .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
                    .collect();
                total += pcm.len();
                let frames = (f64::from(family.recipe.duration_ms) * 22.05).round() as usize;
                assert_eq!(pcm.len(), frames * 2);
                let wav = fs::read(root.join(path)).unwrap();
                let onset_ms = |data: &[u8], rate: f64| {
                    let frame = data
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .position(|b| i16::from_le_bytes(*b).unsigned_abs() >= 1000)
                        .unwrap();
                    frame as f64 * 1000. / rate
                };
                assert!((onset_ms(&pcm, 22_050.) - onset_ms(&wav[44..], 48_000.)).abs() <= 5.);
            }
        }
        assert_eq!(total, 114_664);
        fs::remove_file(root.join(&pickup.sounds[0])).unwrap();
        assert!(crate::loom_export::web_copy(&project, Some(root)).is_err());
    }
}
