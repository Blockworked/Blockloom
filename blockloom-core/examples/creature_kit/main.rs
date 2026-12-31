//! Offline creature authoring. See README.md for the authoring and Play workflow.
mod encounter;
mod interop;
mod keywing;
mod marsh;
mod play;
mod recipe;
mod rig;
mod studio;
mod wildlife;
mod witness;
use blockloom_core::{
    creature_kit::history::{self, Base, accept},
    pack::GamePack,
};
use recipe::Pair;
use rig::Plan::*;

use std::{error::Error, fs, path::Path, process::Command, time::Instant};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn review(out: &Path, pair: &Pair, blocked: bool, base: Option<Base>) -> Result<String> {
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
    history::seal(
        out,
        base,
        &serde_json::to_string_pretty(&play::bindings(&GamePack::read(&path)?.project)?)?,
    )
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
    let usage = "Choose wildlife, template, witness, family, review, dam, bird, compare, undo, accept, reject, reimport, export or sweep: see examples/creature_kit/README.md";
    match args.as_slice() {
        [cmd, source, dir] if cmd == "template" => interop::part(source.as_ref(), dir.as_ref()),
        [cmd, rest @ ..] if cmd == "wildlife" => wildlife::run(rest),
        [cmd, rest @ ..] if cmd == "witness" => witness::run(rest),
        [cmd, source, out] if cmd == "family" => studio::family(source.as_ref(), out.as_ref()),
        [cmd, dir, out] if cmd == "reimport" => studio::reimport(dir.as_ref(), out.as_ref()),
        [cmd, rest @ ..] if cmd == "bird" => studio::run(rest),
        [cmd, a, b] if cmd == "compare" => history::compare(a.as_ref(), b.as_ref()),
        [cmd, dir, out] if cmd == "undo" => history::undo(dir.as_ref(), out.as_ref()),
        [cmd, dir] if cmd == "reject" => history::reject(dir.as_ref()),
        [cmd, dir, digest, out] if cmd == "accept" => accept(dir.as_ref(), digest, out.as_ref()),
        [cmd, dir, player, out] if cmd == "export" => {
            studio::export(dir.as_ref(), player.as_ref(), out.as_ref())
        }
        [cmd, count, player] if cmd == "sweep" => sweep(count.parse()?, player),
        [cmd, out, rest @ ..] if cmd == "review" || cmd == "dam" => {
            let base = rest
                .get(1)
                .filter(|p| *p != "-")
                .map(|p| Base::read(p.as_ref()))
                .transpose()?;
            review(out.as_ref(), &propose(rest)?, cmd == "dam", base)?;
            Ok(())
        }
        _ => Err(usage.into()),
    }
}

fn native_test(player: &str, path: &Path, test: &str) -> Result<(bool, u128)> {
    let start = Instant::now();
    let run = Command::new(player).arg("--test").arg(path).output()?;
    let elapsed = start.elapsed().as_millis();
    let log = String::from_utf8_lossy(&run.stdout);
    let passed = run.status.success()
        && log.lines().any(|line| {
            serde_json::from_str::<serde_json::Value>(line)
                .is_ok_and(|r| r["name"] == test && r["passed"] == true)
        });
    if !passed {
        eprintln!("{log}{}", String::from_utf8_lossy(&run.stderr));
    }
    Ok((passed, elapsed))
}

fn sweep(count: u32, player: &str) -> Result<()> {
    let stage = marsh::habitat();
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("game.pack");
    let mut failures = 0;
    println!("sample,plan,generation_us,clearance_us,rejection,play,native_ms");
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
                    println!("{label},{plan:?},{generation},0,{reason},unplayed,");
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
                println!("{reason},unplayed,");
                if seed.is_none() {
                    failures += 1;
                }
                continue;
            }
            GamePack::new(play::project(&[(plan, walk)], &stage, false)?).write(&path)?;
            let (passed, ms) = native_test(player, &path, "Marsh crossing")?;
            if passed {
                println!(",arrived,{ms}")
            } else {
                failures += 1;
                println!(",failed,{ms}")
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
