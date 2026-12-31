//! Export the unfiltered proposal for independent scoring. Only approved packs can play.
use super::{Result, encounter, keywing, marsh, play, recipe::Pair, rig};
use blockloom_core::{
    creature_kit::{
        Profile,
        family::{self, Action, Call, Family, Role},
    },
    pack::GamePack,
};
use serde_json::{Value, json};
use std::{fs, path::Path, time::Instant};

pub fn run(args: &[String]) -> Result<()> {
    let [profile, sample, habitat, output, extra @ ..] = args else {
        return Err("Incomplete case: supply form, sample, habitat and a new folder".into());
    };
    let dir = Path::new(output);
    fs::create_dir(dir)?;
    let seed = if sample == "control" {
        None
    } else {
        Some(sample.parse::<u32>()?)
    };
    let inlet = match habitat.as_str() {
        "original" => false,
        "inlet" => true,
        "narrows" if matches!(profile.as_str(), "Lift" | "Store") => false,
        _ => {
            return Err(
                "Invalid habitat: use original, inlet or narrows for socket families".into(),
            );
        }
    };
    let start = Instant::now();
    let (source, check, draw_us, check_us, game) = match profile.as_str() {
        "Lift" | "Store" => {
            let [recipe] = extra else {
                return Err("No family: provide the authored recipe".into());
            };
            let mut base: Family = serde_json::from_slice(&fs::read(recipe)?)?;
            (base.action, base.call) = if profile == "Lift" {
                (Action::Lift, Call::Hold)
            } else {
                (Action::Store, Call::Tap)
            };
            // Freeze habitat choices before drawing any dimensions.
            if inlet {
                base.habitat = family::Habitat {
                    gap: 24,
                    shift: -6,
                    target: 32,
                };
            }
            if habitat == "narrows" {
                base.habitat = family::Habitat {
                    gap: 18,
                    shift: 1,
                    target: 8,
                };
            }
            let selection = base
                .parts
                .iter()
                .filter(|p| p.role != Role::Eye)
                .map(|p| p.id)
                .collect();
            let start = Instant::now();
            let spec = if let Some(seed) = seed {
                base.propose(seed, &selection)?
            } else {
                base
            };
            let draw_us = start.elapsed().as_micros();
            let now = Instant::now();
            let check = spec.qualify().map(|_| ());
            let check_us = now.elapsed().as_micros();
            let game = if check.is_ok() {
                Some(family::build(&spec)?.0)
            } else {
                None
            };
            (json!({"spec":spec}), check, draw_us, check_us, game)
        }
        "Crawler" | "Wader" => {
            let plan = if profile == "Crawler" {
                rig::Plan::Crawler
            } else {
                rig::Plan::Wader
            };
            let mut pair = Pair::controls();
            if let Some(n) = seed {
                pair.roll(n.into());
            }
            pair.validate()?;
            let form = if plan == rig::Plan::Crawler {
                &pair.crawler
            } else {
                &pair.wader
            };
            let walk = rig::walk(plan, form)?;
            let draw_us = start.elapsed().as_micros();
            let mut stage = marsh::habitat();
            if inlet {
                for p in &mut stage {
                    match p.role.as_str() {
                        "Shelf" | "Moss" => {
                            p.at.y += 0.022;
                            p.at.x += 0.29;
                        }
                        name if name.starts_with("Post") => {
                            p.at.x += 0.29;
                            p.at.z += 0.033;
                        }
                        name if name.starts_with("Reef") => {
                            p.at.x += 0.023;
                            p.at.y -= 0.013;
                            p.half.y -= 0.013;
                        }
                        _ => {}
                    }
                }
            }
            let now = Instant::now();
            let check = marsh::qualify(plan, &walk, &stage);
            let check_us = now.elapsed().as_micros();
            let walls: Vec<_> = stage
                .iter()
                .map(|p| json!([p.role, p.at, p.half]))
                .collect();
            let paths: Vec<_> = walk[0]
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    let keys: Vec<_> = walk.iter().map(|pose| pose[i].at).collect();
                    json!([p.role, p.half, false, keys])
                })
                .collect();
            let game = if check.is_ok() {
                Some(play::project(&[(plan, walk)], &stage, false)?)
            } else {
                None
            };
            (
                json!({"walls":walls,"paths":paths,"spec":form}),
                check,
                draw_us,
                check_us,
                game,
            )
        }
        "Smooth" | "Cubic" | "Planar" => {
            let kind = match profile.as_str() {
                "Smooth" => Profile::Smooth,
                "Cubic" => Profile::Cubic,
                _ => Profile::Planar,
            };
            let mut bird = keywing::Bird::authored(kind);
            if let Some(n) = seed {
                bird.roll(n.into(), &[])?;
            }
            let clip = keywing::compile(&bird)?;
            let draw_us = start.elapsed().as_micros();
            let mut port = keywing::Port::new(false);
            if inlet {
                port.gap = 4.25;
            }
            let now = Instant::now();
            let check = keywing::clearance(&clip, &port, kind);
            let check_us = now.elapsed().as_micros();
            let walls: Vec<_> = port
                .blocks()
                .into_iter()
                .enumerate()
                .map(|(i, (at, size))| json!([format!("port {i}"), at, size * 0.5]))
                .collect();
            let paths: Vec<_> = clip[0]
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    let keys: Vec<_> = clip.iter().map(|pose| pose[i].at).collect();
                    json!([p.key, p.size * 0.5, p.round && kind != Profile::Cubic, keys])
                })
                .collect();
            let game = if check.is_ok() {
                Some(encounter::bake(&bird, &clip, &port, false)?.0)
            } else {
                None
            };
            (
                json!({"walls":walls,"paths":paths,"spec":bird}),
                check,
                draw_us,
                check_us,
                game,
            )
        }
        _ => {
            return Err(
                "Unknown profile: use Crawler, Wader, Smooth, Cubic, Planar, Lift or Store".into(),
            );
        }
    };
    let mut report: Value = source;
    report["reason"] = json!(check.err());
    report["draw_us"] = json!(draw_us);
    report["check_us"] = json!(check_us);
    fs::write(dir.join("witness.json"), serde_json::to_vec(&report)?)?;
    if let Some(game) = game {
        GamePack::new(game).write(&dir.join("game.pack"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    #[ignore = "build a native player and set BLOCKLOOM_KIT_PLAYER"]
    fn freshly_bound_graphs_finish_on_the_same_ticks() -> Result<()> {
        let player =
            std::env::var_os("BLOCKLOOM_KIT_PLAYER").ok_or("Supply BLOCKLOOM_KIT_PLAYER")?;
        let mut source: Family = serde_json::from_str(include_str!("books/bellroot.json"))?;
        let scratch = tempfile::tempdir()?;
        let path = scratch.path().join("game.pack");
        let mut projects = std::collections::BTreeSet::new();
        for (action, call) in [(Action::Lift, Call::Hold), (Action::Store, Call::Tap)] {
            (source.action, source.call) = (action, call);
            let mut reference = None;
            for run in 0..5 {
                let (mut game, _) = family::build(&source)?;
                assert!(projects.insert(game.id.clone()));
                if run % 2 == 1 {
                    game.actors.reverse();
                }
                GamePack::new(game).write(&path)?;
                let output = Command::new(&player)
                    .env("BLOCKLOOM_DATA_DIR", scratch.path().join("profile"))
                    .arg("--test")
                    .arg(&path)
                    .args(["--ticks", "1000"])
                    .output()?;
                let log = String::from_utf8(output.stdout)?;
                assert!(
                    output.status.success(),
                    "{log} {}",
                    String::from_utf8_lossy(&output.stderr)
                );
                let mut ticks = Vec::new();
                for line in log.lines().filter(|line| line.starts_with('{')) {
                    let pass: Value = serde_json::from_str(line)?;
                    assert_eq!(pass["passed"], true, "{log}");
                    let t = pass["ticks"].as_u64().ok_or("Missing ticks")?;
                    assert!(t > 0);
                    ticks.push((pass["name"].as_str().unwrap().to_owned(), t));
                }
                ticks.sort();
                assert_eq!(ticks.len(), 2);
                assert_eq!(ticks[0].0, "Live response");
                assert_eq!(ticks[1].0, "Unload and return");
                assert_eq!(reference.get_or_insert_with(|| ticks.clone()), &ticks);
            }
        }
        Ok(())
    }
}
