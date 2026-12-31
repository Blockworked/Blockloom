//! Local editor tool. No editor code is linked into the project or player.
mod checks;
mod compare;
mod graph;
mod model;
mod revisions;
mod runner;
#[path = "../../editor/skill.rs"]
mod skill;

use model::*;
use revisions::{current, hash, read};
use std::{
    fs,
    io::{self, Write},
    path::Path,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn input() -> Result<String> {
    print!("> ");
    io::stdout().flush()?;
    let mut line = String::new();
    if io::stdin().read_line(&mut line)? == 0 {
        return Ok("quit".into());
    }
    Ok(line.trim().to_owned())
}

fn edit(root: &Path, mut w: Workshop) -> Result<()> {
    println!("Edit one field as JSON or edit workshop.json directly. Example: budget 140");
    println!("{}", serde_json::to_string_pretty(&w)?);
    let line = input()?;
    let (key, raw) = line
        .split_once(' ')
        .ok_or("Missing value: enter field and JSON")?;
    let mut value = serde_json::to_value(&w)?;
    *value
        .get_mut(key)
        .ok_or("Unknown field: use a displayed name")? = serde_json::from_str(raw)?;
    let _lock = revisions::lock(root)?;
    if read(root)? != w {
        return Err("Workshop changed: reload before editing".into());
    }
    w = serde_json::from_value(value)?;
    w.validate()?;
    blockloom_core::files::write_atomic(
        &root.join("workshop.json"),
        serde_json::to_vec_pretty(&w)?,
    )?;
    Ok(())
}

fn review(root: &Path, player: &Path, train: bool) -> Result<bool> {
    let base = current(root)?;
    let w = read(root)?;
    let digest = revisions::file_hash(player)?;
    let panel = if train {
        Some(compare::practice(player, &w)?)
    } else {
        None
    };
    let evidence = serde_json::to_vec_pretty(&(&base, &w, &digest, &panel))?;
    println!("Review {}", hash(&evidence));
    if let Some(panel) = &panel {
        panel.panel(&w)
    } else {
        println!(
            "Manual {:?}  Rule {:?}",
            w.manual,
            (0..4)
                .map(|i| w.choose(Policy::Rule, Some(i)))
                .collect::<Vec<_>>()
        )
    }
    loop {
        println!(
            "replay NUMBER | preview | reject | edit | accept rule | accept manual | accept fit | quit"
        );
        let line = input()?;
        if let Some(index) = line.strip_prefix("replay ") {
            panel
                .as_ref()
                .ok_or("No comparison: run practice")?
                .replay(player, &w, index.parse()?)?;
            continue;
        }
        let p = match line.as_str() {
            "preview" => {
                let c = Case {
                    family: w.play.clone(),
                    signal: w.signal,
                    fault: Fault::Clear,
                };
                for p in [Policy::Rule, Policy::Table(w.manual)] {
                    println!("{p:?} {:?}", runner::episode(player, &w, &c, p)?)
                }
                continue;
            }
            "reject" => {
                println!("Review discarded. Active project unchanged.");
                return Ok(false);
            }
            "quit" => return Ok(true),
            "edit" => {
                edit(root, w)?;
                return Ok(false);
            }
            "accept manual" => Policy::Table(w.manual),
            "accept rule" => Policy::Rule,
            "accept fit" => {
                let panel = panel.as_ref().ok_or("No candidate: run practice")?;
                if let Some(reason) = panel.veto() {
                    println!("{reason}");
                    continue;
                }
                let verify = compare::practice(player, &w)?;
                if serde_json::to_vec(&verify)? != serde_json::to_vec(panel)? {
                    return Err("Evidence changed: review again".into());
                }
                panel.arms[3]
            }
            _ => continue,
        };
        if read(root)? != w || revisions::file_hash(player)? != digest {
            return Err("Workshop or runtime changed: run a new review".into());
        }
        revisions::accept(root, &base, player, &w, p, &evidence)?;
        return Ok(false);
    }
}

fn main() -> Result<()> {
    blockloom_core::init();
    let args: Vec<_> = std::env::args().collect();
    if args.len() == 3 && args[1] == "--check" {
        return checks::check(&fs::canonicalize(&args[2])?);
    }
    let [_, dir, runtime] = args.as_slice() else {
        return Err("Skill Lab: supply a new lab folder or existing lab and the native blockloom-runtime path".into());
    };
    let root = Path::new(dir);
    let player = fs::canonicalize(runtime)?;
    if !root.try_exists()? {
        println!("Choose a starter to copy into your own practice folder. orchard | gatehouse");
        let template = match input()?.as_str() {
            "orchard" => include_str!("orchard.json"),
            "gatehouse" => include_str!("gatehouse.json"),
            _ => return Ok(()),
        };
        fs::create_dir(root)?;
        fs::write(root.join("workshop.json"), template)?;
    }
    loop {
        let w = read(root)?;
        let base = current(root)?;
        println!(
            "\nSkill Lab / {} / {} and {} / {} ticks / active {:?}",
            w.helper,
            w.left.station,
            w.right.station,
            w.budget,
            base.as_ref().map(|b| b.active)
        );
        println!("edit | author | practice | rollback NUMBER | quit");
        let cmd = input()?;
        let result = match cmd.as_str() {
            "quit" => break,
            "author" | "practice" => review(root, &player, cmd == "practice"),
            "edit" => edit(root, w).map(|_| false),
            _ if cmd.starts_with("rollback ") => {
                revisions::rollback(root, &base, cmd[9..].parse()?).map(|_| false)
            }
            _ => continue,
        };
        match result {
            Ok(true) => break,
            Err(e) => eprintln!("{e}"),
            _ => {}
        }
    }
    Ok(())
}
