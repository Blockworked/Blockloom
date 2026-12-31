use crate::Result;
use crate::{graph, model::*};
use blockloom_core::{pack::GamePack, project::Project};
use serde::{Deserialize, Serialize};
use std::{path::Path, process::Command};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trace {
    pub ticks: u64,
    pub walk_end: u16,
    pub received: u16,
    pub pressed: u16,
    pub observed: String,
    pub choice: String,
    pub ticket: String,
    pub switch: String,
    pub arrival: String,
    pub presented: String,
    pub board: String,
    pub parcel: String,
    pub custody: String,
    pub receipt: String,
    pub success: bool,
    pub previous: String,
    pub remaining: String,
}
#[derive(Deserialize)]
struct Verdict {
    name: String,
    passed: bool,
    reason: String,
    ticks: u64,
}

pub fn run(player: &Path, doc: &Project) -> Result<Trace> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("probe.pack");
    let mut copy = doc.clone();
    graph::inspect(&mut copy);
    GamePack::new(copy).write(&path)?;
    let out = Command::new(player)
        .current_dir(dir.path())
        .env("HOME", dir.path())
        .env("XDG_DATA_HOME", dir.path())
        .env("XDG_CONFIG_HOME", dir.path())
        .env("XDG_CACHE_HOME", dir.path())
        .arg("--test")
        .arg(path)
        .args(["--name", "Inspect", "--ticks", "420"])
        .output()?;
    let stdout = String::from_utf8(out.stdout)?;
    let Some(v) = stdout
        .lines()
        .find_map(|l| serde_json::from_str::<Verdict>(l).ok())
    else {
        return Err(format!(
            "No playmode verdict: check the native runtime. {stdout} {}",
            String::from_utf8_lossy(&out.stderr)
        )
        .into());
    };
    // The stock test API carries text only on the diagnostic channel.
    let fields: Vec<_> = v.reason.split('|').collect();
    if out.status.code() != Some(1)
        || v.passed
        || v.name != "Inspect"
        || fields.len() != 19
        || fields[0] != "trace"
        || !(1..=420).contains(&v.ticks)
    {
        return Err(format!(
            "Incomplete evidence at tick {}: inspect the graph. {}",
            v.ticks, v.reason
        )
        .into());
    }
    let t = Trace {
        ticks: v.ticks,
        observed: fields[1..3].join("/"),
        choice: fields[3].into(),
        ticket: fields[4].into(),
        switch: fields[5..7].join("/"),
        arrival: fields[7].into(),
        presented: fields[8].into(),
        board: fields[9].into(),
        parcel: fields[10].into(),
        custody: fields[11].into(),
        receipt: fields[12].into(),
        success: fields[13] == "delivered",
        previous: fields[14].into(),
        walk_end: fields[15].parse()?,
        received: fields[16].parse()?,
        pressed: fields[17].parse()?,
        remaining: fields[18].into(),
    };
    if !matches!(fields[13], "delivered" | "refused") {
        return Err("Bad terminal: inspect service".into());
    }
    Ok(t)
}

pub fn episode(player: &Path, w: &Workshop, c: &Case, p: Policy) -> Result<Trace> {
    let trace = run(player, &graph::build(w, c, p))?;
    let goal = w
        .goal(c.signal ^ u8::from(c.fault == Fault::Concealed))
        .key();
    let observed = match w.observed(c) {
        Some(0) => "low/low",
        Some(1) => "low/high",
        Some(2) => "high/low",
        Some(3) => "high/high",
        _ => "unknown/unknown",
    };
    let route = if goal == "left" { &w.left } else { &w.right };
    let paid = trace.walk_end > 0
        && trace.walk_end <= trace.received
        && trace.received < w.budget.min(c.family.window)
        && u64::from(trace.received) <= trace.ticks
        && route.switch_at.is_none_or(|open| {
            (open..open + 45).contains(&trace.pressed) && trace.pressed < trace.walk_end
        })
        && trace.board == "accepted"
        && trace.arrival == "arrived"
        && trace.choice == goal
        && trace.custody == goal
        && trace.parcel == w.parcel
        && trace.ticket.starts_with(&format!("{goal}#"))
        && trace.presented == trace.ticket
        && trace.receipt == trace.ticket
        && trace.remaining.is_empty();
    if trace.observed != observed
        || trace.choice != w.choose(p, w.observed(c)).key()
        || trace.success != paid
        || (!paid
            && (trace.receipt != "none"
                || trace.board != "none"
                || matches!(trace.custody.as_str(), "left" | "right")))
        || (trace.choice == "wait"
            && (!trace.ticket.is_empty() || trace.walk_end != 0 || trace.pressed != 0))
        || (c.fault == Fault::Stale
            && !trace.ticket.is_empty()
            && (trace.remaining.is_empty() || trace.remaining == trace.ticket))
        || (c.fault == Fault::Retry
            && paid
            && (trace.previous == trace.ticket || trace.previous == "none"))
        || (c.fault != Fault::Stale && !trace.remaining.is_empty())
        || (paid && !matches!(c.fault, Fault::Clear | Fault::Retry))
    {
        return Err(format!("Unsafe or inconsistent receipt: inspect {c:?} {trace:?}").into());
    }
    Ok(trace)
}
