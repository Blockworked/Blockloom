//! Generate a playable hall and optionally export it with the host player.
//! cargo run -p blockloom-core --example acoustic_station -- <project> [<output> <player>]

mod controls;
mod station;

use blockloom_core::{
    build, hearing,
    physics::presets::PlayerPreset,
    project::{self, Actor, Project},
    resources::ResourceIndex,
    scene::Mode,
    value::register_blockloom_operators,
};
use serde_json::json;
use std::{error::Error, f64::consts::TAU, fs, io::Cursor, path::PathBuf};

const STOCK: &str = "assets/sounds/stock.wav";
const PILOT: &str = "assets/sounds/pilot.wav";
const FULL: &str = "assets/sounds/full.wav";
const LOOP: &str = "assets/sounds/loop.wav";
const IMPULSE: &str = "assets/sounds/impulse.wav";

// An inharmonic brass strike with a short broadband attack. The three bell files
// have identical bytes so only their playback policies differ.
fn signal(impulse: bool) -> Result<Vec<u8>, hound::Error> {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 48_000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut bytes = Vec::new();
    let mut wav = hound::WavWriter::new(Cursor::new(&mut bytes), spec)?;
    let mut state = 479u32;
    for frame in 0..if impulse { 12_000 } else { 43_200 } {
        let t = f64::from(frame) / 48_000.;
        let sample = if impulse {
            if frame == 0 { 1. } else { 0. }
        } else {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            let noise = 2. * f64::from(state) / f64::from(u32::MAX) - 1.;
            let mode =
                |frequency: f64, decay: f64| (TAU * t * frequency).sin() * (-decay * t).exp();
            let brass = 0.38 * mode(508., 9.)
                + 0.20 * mode(1322., 13.)
                + 0.13 * mode(2365., 23.)
                + 0.09 * mode(4190., 37.);
            brass * (1. - (-4000. * t).exp()) + 0.2 * noise * (-500. * t).exp()
        };
        wav.write_sample((sample * 7200.).round() as i16)?;
    }
    wav.finalize()?;
    Ok(bytes)
}

fn create(project_dir: PathBuf, export: Option<(PathBuf, PathBuf)>) -> Result<(), Box<dyn Error>> {
    register_blockloom_operators();
    let mut project = Project::starter("The parcel hall", Mode::ThreeD);
    project.physics.stamp();
    controls::globals(&mut project);
    let library = project.physics.materials.clone();
    let (scene, settings) = project.active_scene_and_settings();
    scene.actors.clear();
    let mut player = Actor::blank("Player", Mode::ThreeD);
    player.components.placement_mut().position = [0., 1.08, 3.4];
    player.components.set_visible(false);
    let player_id = scene.add_actor(player);
    scene.apply_player_preset(
        &mut settings.input,
        &player_id,
        PlayerPreset::FirstPerson3d,
        true,
        &library,
    )?;
    let surfaces = station::build(scene, &library)?;
    controls::install(scene)?;
    hearing::validate(&scene.world.soundscape.hearing, true)?;
    let profile = json!({
        "version": 1,
        "scene": scene.id,
        "sounds": {(PILOT): "Pilot", (FULL): "Full", (LOOP): "Full", (IMPULSE): "Full"},
        "materials": {
            "tile": {"absorption": [0.06, 0.09, 0.12]},
            "timber": {"absorption": [0.28, 0.34, 0.48]},
            "felt": {"absorption": [0.72, 0.94, 0.99]}
        },
        "surfaces": surfaces
    });
    if let Some(error) = project
        .active_scene()
        .physics_plan(&project.physics)
        .errors()
        .next()
    {
        return Err(error.message.clone().into());
    }

    // Only create new destinations. Never replace an edited copy.
    for dir in std::iter::once(&project_dir).chain(export.as_ref().map(|(dir, _)| dir)) {
        fs::create_dir(dir).map_err(|err| {
            format!(
                "Cannot create {} ({err}): choose a new folder in an existing directory",
                dir.display()
            )
        })?;
    }
    let bell = signal(false)?;
    fs::create_dir_all(project_dir.join("assets/sounds"))?;
    for path in [STOCK, PILOT, FULL, LOOP] {
        fs::write(project_dir.join(path), &bell)?;
    }
    fs::write(project_dir.join(IMPULSE), signal(true)?)?;
    fs::write(
        project_dir.join("assets/acoustics.json"),
        serde_json::to_vec_pretty(&profile)?,
    )?;
    project::save_project(&project, &project_dir)?;
    ResourceIndex::update(&project_dir, |index| index.reconcile(&project_dir))?;
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(issue) = blockloom_core::checkout::validate(&project_dir).first() {
        return Err(issue.message.clone().into());
    }
    println!("Open {} in Blockloom", project_dir.display());
    if let Some((dir, player)) = export {
        let target = build::host().ok_or("Unknown host: export from a desktop build")?;
        let output = build::build(
            &project::read_project_dir(&project_dir)?,
            &project_dir,
            target,
            &player,
            &dir,
            build::BuildOptions::default(),
        )?;
        println!("Launch {}", output.binary.display());
        println!("Archive {}", output.archive.display());
    }
    println!("Press R for a comparison. Walk with WASD and look with the mouse.");
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args_os().skip(1).map(PathBuf::from);
    match (args.next(), args.next(), args.next(), args.next()) {
        (Some(project), None, None, None) => create(project, None),
        (Some(project), Some(output), Some(player), None) if player.is_file() => {
            create(project, Some((output, player)))
        }
        _ => Err("Missing or invalid arguments: pass a new project folder and optionally a new output folder and a runtime binary".into()),
    }
}
