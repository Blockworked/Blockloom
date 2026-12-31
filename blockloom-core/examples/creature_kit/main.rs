//! Tide pools. See README.md for the authoring and Play workflow.
mod marsh;
mod play;
mod recipe;
mod rig;
use blockloom_core::{pack::GamePack, project};
use recipe::Pair;
use rig::Plan::*;
use sha2::{Digest, Sha256};
use std::{error::Error, fs, path::Path, process::Command, time::Instant};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn review(out: &Path, pair: &Pair, blocked: bool) -> Result<String> {
    fs::create_dir(out)?;
    let source = serde_json::to_string_pretty(pair)?;
    println!("{source}");
    fs::write(out.join("recipe.json"), &source)?;
    pair.validate()?;
    let stage = marsh::habitat();
    let mut walks = vec![];
    let mut errors = vec![];
    for (plan, f) in [(Crawler, &pair.crawler), (Wader, &pair.wader)] {
        let walk = match rig::walk(plan, f) {
            Ok(walk) => walk,
            Err(reason) => {
                errors.push(format!("{plan:?} {reason}"));
                continue;
            }
        };
        if let Err(why) = marsh::qualify(plan, &walk, &stage) {
            errors.push(why)
        }
        walks.push((plan, walk));
    }
    if !errors.is_empty() {
        let reason = errors.join("\n");
        fs::write(out.join("rejected.txt"), &reason)?;
        return Err(reason.into());
    }
    let path = out.join("game.pack");
    GamePack::new(play::project(&walks, &stage, blocked)?).write(&path)?;
    let digest = stamp(&source, &fs::read_to_string(path)?);
    println!(
        "Preview {} then accept {} {digest} NEW_FOLDER",
        out.join("game.pack").display(),
        out.display()
    );
    Ok(digest)
}

fn stamp(source: &str, pack: &str) -> String {
    let mut h = Sha256::new();
    h.update(source);
    h.update([0]);
    h.update(pack);
    format!("{:x}", h.finalize())
}

fn accept(dir: &Path, digest: &str, out: &Path) -> Result<()> {
    let source = fs::read_to_string(dir.join("recipe.json"))?;
    let pack = fs::read_to_string(dir.join("game.pack"))?;
    if stamp(&source, &pack) != digest {
        return Err("Draft changed: review it again".into());
    }
    let game = GamePack::from_json(&pack, "reviewed draft")?;
    fs::create_dir(out)?;
    let stage = tempfile::tempdir_in(out)?;
    let folder = project::create_project(&game.project, stage.path())?;
    fs::write(folder.join("recipe.json"), source)?;
    let loaded = project::read_project_dir(&folder)?;
    if loaded.scenes != game.project.scenes || loaded.physics != game.project.physics {
        return Err("Reopen mismatch: inspect the saved project".into());
    }
    let destination = out.join(project::folder_name(&loaded.name));
    fs::rename(folder, &destination)?;
    println!("Open {}", project::project_file(&destination).display());
    Ok(())
}

// Apply explicit edits before the draw. A typed value pins the role even
// when the new value equals the old one.
fn propose(args: &[String]) -> Result<Pair> {
    let mut pair = match args.get(1).map(String::as_str) {
        None | Some("-") => Pair::controls(),
        Some(path) => serde_json::from_slice::<Pair>(&fs::read(path)?)?,
    };
    for edit in args.iter().skip(2) {
        let (target, value) = edit
            .split_once('=')
            .ok_or("Missing value: try crawler.mark=bars")?;
        let (family, key) = target
            .split_once('.')
            .ok_or("Missing family: try wader.lift=300")?;
        let form = match family {
            "crawler" => &mut pair.crawler,
            "wader" => &mut pair.wader,
            _ => return Err("Unknown family: use crawler or wader".into()),
        };
        let field: recipe::Trait = serde_json::from_value(key.into())?;
        match value {
            "unlock" => {
                form.locks.remove(&field);
            }
            "lock" => {
                form.locks.insert(field);
            }
            _ => {
                let mut fields = serde_json::to_value(&*form)?;
                fields[key] = if field == recipe::Trait::Mark {
                    value.into()
                } else {
                    value.parse::<u16>()?.into()
                };
                *form = serde_json::from_value(fields)?;
                form.locks.insert(field);
            }
        }
    }
    pair.validate()?;
    if let Some(seed) = args.first()
        && seed != "-"
    {
        pair.roll(seed.parse()?);
    }
    Ok(pair)
}

fn main() -> Result<()> {
    blockloom_core::init();
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [cmd,dir,digest,out] if cmd=="accept"=>accept(dir.as_ref(),digest,out.as_ref()),
        [cmd,count,player] if cmd=="sweep"=>sweep(count.parse()?,player),
        [cmd,out,rest @ ..] if cmd=="review"||cmd=="dam"=>{
            review(out.as_ref(),&propose(rest)?,cmd=="dam")?;
            Ok(())
        },
        _=>Err(concat!("Use review|dam NEW_DIRECTORY [SEED|- [recipe.json|- [family.trait=value|lock|unlock ...]]], ",
            "accept DRAFT DIGEST NEW_DIRECTORY or sweep COUNT RUNTIME").into())
    }
}

fn sweep(count: u32, player: &str) -> Result<()> {
    let stage = marsh::habitat();
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("game.pack");
    let mut failures = 0;
    println!("sample,plan,generation_us,clearance_us,rejection,play");
    for seed in std::iter::once(None).chain((0..count).map(Some)) {
        for plan in [Crawler, Wader] {
            let label = seed.map_or("control".into(), |v| v.to_string());
            let start = Instant::now();
            let mut pair = Pair::controls();
            if let Some(s) = seed {
                pair.roll(s.into());
            }
            pair.validate()?;
            let walk = rig::walk(
                plan,
                match plan {
                    Crawler => &pair.crawler,
                    Wader => &pair.wader,
                },
            );
            let generation = start.elapsed().as_micros();
            let start = Instant::now();
            let walk = match walk {
                Ok(walk) => walk,
                Err(reason) => {
                    println!("{label},{plan:?},{generation},0,{reason},unplayed");
                    if seed.is_none() {
                        failures += 1;
                    }
                    continue;
                }
            };
            let result = marsh::qualify(plan, &walk, &stage);
            print!(
                "{label},{plan:?},{generation},{},",
                start.elapsed().as_micros()
            );
            if let Err(reason) = result {
                println!("{reason},unplayed");
                if seed.is_none() {
                    failures += 1;
                }
                continue;
            }
            GamePack::new(play::project(&[(plan, walk)], &stage, false)?).write(&path)?;
            let run = Command::new(player).arg("--test").arg(&path).output()?;
            let log = String::from_utf8_lossy(&run.stdout);
            let passed = log.lines().any(|line| {
                serde_json::from_str::<serde_json::Value>(line)
                    .is_ok_and(|r| r["name"] == "Marsh crossing" && r["passed"] == true)
            });
            if run.status.success() && passed {
                println!(",arrived")
            } else {
                failures += 1;
                eprintln!("{log}{}", String::from_utf8_lossy(&run.stderr));
                println!(",failed");
            }
        }
    }
    if failures > 0 {
        return Err(format!("{failures} failures: inspect the native results").into());
    }
    Ok(())
}

#[cfg(test)]
mod tests;
