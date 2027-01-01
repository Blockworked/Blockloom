use super::{
    Result, encounter,
    history::{self, Base},
    keywing::*,
};
use blockloom_core::{
    build,
    creature_kit::{
        Profile::{self, *},
        Rig, family,
    },
    pack::GamePack,
    project,
};
use std::{fs, path::Path, time::Instant};

fn checked(dir: &Path) -> Result<project::Project> {
    let game = project::read_project_dir(dir)?;
    let data = fs::read(dir.join("rig.json"))?;
    if dir.join("surfaces.json").exists() {
        use blockloom_core::creature_kit::surface;
        let rig = serde_json::from_slice::<Rig>(&data)?;
        let book = surface::load(dir)?;
        surface::verify(dir, &game, &rig, &book)?;
        if rig.motion == "socket-slides.v1" {
            let spec = serde_json::from_slice(&fs::read(dir.join("recipe.json"))?)?;
            book.review_family(&spec, &game, &rig)?;
        }
        return Ok(game);
    }
    if data.starts_with(b"[") {
        let rigs: Vec<Rig> = serde_json::from_slice(&data)?;
        if rigs != super::play::bindings(&game)? {
            return Err("Marsh binding mismatch: review the role changes".into());
        }
    } else {
        let rig = serde_json::from_slice::<Rig>(&data)?;
        if rig.motion == "socket-slides.v1" {
            let spec = serde_json::from_slice(&fs::read(dir.join("recipe.json"))?)?;
            family::review_project(&spec, &game, &rig)?;
            return Ok(game);
        }
        rig.verify(&game, REQUIRED)?;
        for (key, binding) in &rig.roles {
            if game
                .active_scene()
                .actor(&binding.actor)
                .is_none_or(|a| &a.name != key)
            {
                return Err(format!("Role {key} moved: restore the named binding").into());
            }
        }
    }
    Ok(game)
}

pub fn reimport(dir: &Path, out: &Path) -> Result<()> {
    let base = Base::read(&dir.join("recipe.json"))?;
    let mut game = checked(dir)?;
    let current = game.active_scene();
    let mut scene = project::read_scene_file(&dir.join(current.asset_path()))?;
    scene.path = current.path.clone();
    if scene != *current {
        return Err("Scene differs from the project: resolve the saved revision first".into());
    }
    *game.active_scene_mut() = scene;
    fs::create_dir(out)?;
    fs::copy(dir.join("recipe.json"), out.join("recipe.json"))?;
    history::copy_assets(dir, out)?;
    GamePack::new(game).write(&out.join("game.pack"))?;
    history::seal(out, Some(base), &fs::read_to_string(dir.join("rig.json"))?)?;
    Ok(())
}

pub fn export(dir: &Path, player: &Path, out: &Path) -> Result<()> {
    let game = checked(dir)?;
    fs::create_dir(out)?;
    let built = build::build(
        &game,
        dir,
        build::host().ok_or("Unknown platform: use a supported desktop host")?,
        player,
        out,
        build::BuildOptions {
            extras: history::collision_files(&game, dir)?,
            ..Default::default()
        },
    )?;
    println!("Launch {}", built.binary.display());
    Ok(())
}

pub fn run(args: &[String]) -> Result<()> {
    match args {
        [cmd, count, player] if cmd == "sweep" => sweep(count.parse()?, player),
        [name, path, options @ ..] => {
            let profile = match name.as_str() {
                "smooth" => Smooth,
                "cubic" => Cubic,
                "paper" => Planar,
                "voxel" => return Err(blockloom_core::creature_kit::provider::ACTOR_LIMIT.into()),
                _ => return Err("Unsupported profile: choose smooth, cubic or paper".into()),
            };
            propose(profile, Path::new(path), options)
        }
        _ => Err("Choose a profile and new folder".into()),
    }
}

fn propose(profile: Profile, dir: &Path, options: &[String]) -> Result<()> {
    let mut bird = Bird::authored(profile);
    let mut base = None;
    let mut subset = vec![];
    let mut seed = None;
    let mut blocked = false;
    let mut far = false;
    if let Some(path) = options.iter().find_map(|s| s.strip_prefix("from=")) {
        base = Some(Base::read(Path::new(path))?);
        bird = serde_json::from_slice(&fs::read(path)?)?;
        if bird.profile != profile {
            return Err("Profile changed: author its separate part and marking chart".into());
        }
    }
    for arg in options {
        if arg.starts_with("from=") || arg == "-" {
            continue;
        }
        if arg == "blocked" {
            blocked = true;
            continue;
        }
        if arg == "far" {
            far = true;
            continue;
        }
        if let Some(only) = arg.strip_prefix("only=") {
            subset = only.split(',').collect();
            continue;
        }
        let Some((field, value)) = arg.split_once('=') else {
            seed = Some(arg.parse()?);
            continue;
        };
        if !FIELDS.contains(&field) {
            return Err(format!("Unknown trait {field}: choose from {FIELDS:?}").into());
        }
        match value {
            "unlock" => {
                bird.locks.remove(field);
            }
            "lock" => {
                bird.locks.insert(field.into());
            }
            _ => {
                let mut obj = serde_json::to_value(&bird)?;
                obj[field] = if field == "badge" {
                    value.into()
                } else {
                    value.parse::<u32>()?.into()
                };
                bird = serde_json::from_value(obj)?;
                bird.locks.insert(field.into());
            }
        }
    }
    if let Some(s) = seed {
        bird.roll(s, &subset)?
    } else if !subset.is_empty() {
        return Err("Missing seed: specify a seed with only=".into());
    }
    fs::create_dir(dir)?;
    let recipe = serde_json::to_string_pretty(&bird)?;
    println!("{recipe}");
    fs::write(dir.join("recipe.json"), recipe)?;
    let port = Port::new(blocked);
    let result = compile(&bird).and_then(|clip| encounter::bake(&bird, &clip, &port, far));
    let (game, rig) = match result {
        Ok(r) => r,
        Err(e) => {
            fs::write(dir.join("rejected.txt"), &e)?;
            return Err(e.into());
        }
    };
    GamePack::new(game).write(&dir.join("game.pack"))?;
    history::seal(dir, base, &serde_json::to_string_pretty(&rig)?)?;
    Ok(())
}

fn sweep(count: u32, player: &str) -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("game.pack");
    let mut failures = 0;
    println!("sample,profile,generation_us,clearance_us,native_ms,outcome,reason");
    for profile in [Smooth, Cubic, Planar] {
        for seed in std::iter::once(None).chain((0..count).map(Some)) {
            let label = seed.map_or("control".into(), |s| s.to_string());
            let start = Instant::now();
            let mut bird = Bird::authored(profile);
            if let Some(s) = seed {
                bird.roll(s.into(), &[])?;
            }
            let clip = compile(&bird)?;
            let generation = start.elapsed().as_micros();
            let port = Port::new(false);
            let start = Instant::now();
            let check = clearance(&clip, &port, profile);
            let validation = start.elapsed().as_micros();
            print!("{label},{profile:?},{generation},{validation},");
            if let Err(reason) = check {
                println!(",unplayed,{reason}");
                if seed.is_none() {
                    failures += 1;
                }
                continue;
            }
            let (game, rig) = encounter::bake(&bird, &clip, &port, false)?;
            GamePack::new(game).write(&path)?;
            rig.verify(&GamePack::read(&path)?.project, REQUIRED)?;
            let (passed, ms) = super::native_test(player, &path, "Key delivery")?;
            if passed {
                println!("{ms},delivered,")
            } else {
                println!("{ms},failed,see native log");
                failures += 1;
            }
        }
    }
    if failures > 0 {
        return Err(format!("{failures} failed encounters: inspect native log").into());
    }
    Ok(())
}

pub fn family(source: &Path, out: &Path) -> Result<()> {
    let base = Base::read(source)?;
    let bytes = fs::read(source)?;
    let spec = serde_json::from_slice(&bytes)?;
    fs::create_dir(out)?;
    fs::write(out.join("recipe.json"), bytes)?;
    let (game, rig) = family::build(&spec).inspect_err(|e| {
        let _ = fs::write(out.join("rejected.txt"), e);
    })?;
    GamePack::new(game).write(&out.join("game.pack"))?;
    history::seal(out, Some(base), &serde_json::to_string_pretty(&rig)?)?;
    Ok(())
}
