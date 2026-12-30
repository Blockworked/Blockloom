//! Looks for the smallest change that makes a machine do what its author
//! wants of it.
//!
//! Every change it knows is something anyone could do by hand. It tries them
//! one at a time and then two together, and checks each result from scratch.
//! What the author wants (the goal, every [`Want`], ways that have to keep
//! working) is never touched, a rule is only given up as a last resort and
//! said to be, and nothing is changed until somebody takes a repair.

use super::check::{compile, digest, ports};
use super::kits::Kit;
use super::solve::{Budget, Tags, confirm, solve, tell};
use super::spec::*;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// Before a part that isn't there yet has an actor, it goes by this and its
/// place in [`Fix::adds`].
pub const NEW: &str = "new:";

/// Something a repair puts in the scene, near a place.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Add {
    pub kit: Kit,
    pub label: String,
    /// The place's id.
    pub place: String,
}

/// One way to put a machine right.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Fix {
    /// What it changes, in words.
    pub about: String,
    pub machine: MachineSpec,
    pub adds: Vec<Add>,
    /// Smaller is less of a change.
    pub cost: f32,
    /// The way through afterwards.
    pub steps: Vec<Step>,
    /// The machine it was made for, by [`super::check::digest`] and revision.
    pub made_for: (u64, u64),
}

#[derive(Clone)]
struct Edit {
    about: String,
    cost: f32,
    machine: MachineSpec,
    adds: Vec<Add>,
}

/// Repairs for a machine, smallest first. Empty when it needs none, and an
/// error when nothing it knows of helps.
pub fn repairs(spec: &MachineSpec) -> Result<Vec<Fix>, String> {
    if works(spec).is_ok() {
        return Ok(Vec::new());
    }
    let whole = Edit {
        about: String::new(),
        cost: 0.0,
        machine: spec.clone(),
        adds: Vec::new(),
    };
    let singles = edits(&whole);
    let made_for = (digest(spec), spec.revision);
    let mut out: Vec<Fix> = Vec::new();
    let mut seen = HashSet::new();
    let mut tried = |edit: Edit, out: &mut Vec<Fix>| {
        if !seen.insert(digest(&edit.machine)) {
            return;
        }
        if let Ok(steps) = works(&edit.machine) {
            out.push(Fix {
                about: edit.about,
                machine: edit.machine,
                adds: edit.adds,
                cost: edit.cost,
                steps,
                made_for,
            });
        }
    };
    for edit in &singles {
        tried(edit.clone(), &mut out);
    }
    if out.is_empty() {
        let mut pairs: Vec<Edit> = singles.iter().flat_map(edits).collect();
        pairs.sort_by(|a, b| a.cost.total_cmp(&b.cost));
        for edit in pairs.into_iter().take(1500) {
            // Nothing dearer can come first any more.
            if out.len() >= 3 && out.iter().all(|f| f.cost < edit.cost) {
                break;
            }
            tried(edit, &mut out);
        }
    }
    if out.is_empty() {
        let why = works(spec).err().unwrap_or_default();
        return Err(format!(
            "No small change puts it right. {why}. Change what you want of it, or where the ways go"
        ));
    }
    out.sort_by(|a, b| (a.cost.total_cmp(&b.cost)).then(a.steps.len().cmp(&b.steps.len())));
    out.truncate(4);
    Ok(out)
}

/// The way through, if a machine does everything wanted of it, or why not.
fn works(spec: &MachineSpec) -> Result<Vec<Step>, String> {
    let (plan, _) = compile(spec).map_err(|troubles| {
        let first = troubles.into_iter().find(|t| !t.warning);
        first.map_or(String::new(), |t| t.message)
    })?;
    if spec.goal.is_empty() && spec.wants.is_empty() {
        return Ok(Vec::new());
    }
    let tags = Tags::of(spec);
    let verdict = solve(&plan, tags.clone(), Budget { states: 6000 });
    if !verdict.holds() {
        let first = verdict.troubles(&plan).into_iter().find(|t| !t.warning);
        return Err(first.map_or("Nobody can say whether it works".into(), |t| t.message));
    }
    let played = confirm(&plan, &tags, &verdict.steps, &|_| 2.0);
    if played.through {
        Ok(verdict.steps)
    } else {
        Err(played.why)
    }
}

/// Every single change to a machine that is worth trying.
fn edits(from: &Edit) -> Vec<Edit> {
    let spec = &from.machine;
    let mut out = Vec::new();
    let mut offer = |about: String, cost: f32, machine: MachineSpec, adds: Vec<Add>| {
        let about = if from.about.is_empty() {
            about
        } else {
            format!("{}, and {}", from.about, lower(&about))
        };
        let mut all = from.adds.clone();
        all.extend(adds);
        out.push(Edit {
            about,
            cost: from.cost + cost,
            machine,
            adds: all,
        });
    };
    let title = |id: &str| spec.title(id).to_string();
    let known = |end: &End, output: bool| {
        spec.part(&end.part).is_some_and(|p| {
            ports(&p.does)
                .iter()
                .any(|q| q.name == end.port && q.output == output)
        })
    };
    for (n, wire) in spec.wires.iter().enumerate() {
        let from_to = format!("{} to {}", title(&wire.from.part), title(&wire.to.part));
        if wire.cut {
            let mut next = spec.clone();
            next.wires[n].cut = false;
            offer(
                format!("Mend the wire from {from_to}"),
                1.0,
                next,
                Vec::new(),
            );
        }
        if !known(&wire.from, true) || !known(&wire.to, false) {
            let mut next = spec.clone();
            next.wires.remove(n);
            offer(
                format!("Take away the wire from {from_to}, which leads nowhere"),
                1.0,
                next,
                Vec::new(),
            );
            continue;
        }
        // Two wires into one input: either will do.
        let single = spec.part(&wire.to.part).is_some_and(|p| {
            ports(&p.does)
                .iter()
                .any(|q| q.name == wire.to.port && !q.many)
        });
        let twin = spec.wires[..n].iter().position(|w| w.to == wire.to);
        if let (true, Some(twin)) = (single, twin) {
            for (op, word) in [(LogicOp::Any, "either"), (LogicOp::All, "both")] {
                let mut next = spec.clone();
                let id = next.fresh_id(word);
                let does = Does::Logic(Logic {
                    op,
                    ..Logic::default()
                });
                next.parts.push(Part::new(&id, "", "", does));
                next.wires[n].to = End::new(&id, "in");
                next.wires[twin].to = End::new(&id, "in");
                next.wire((&id, "out"), (&wire.to.part, &wire.to.port));
                offer(
                    format!(
                        "Let {word} of {} and {} work {}",
                        title(&spec.wires[twin].from.part),
                        title(&wire.from.part),
                        title(&wire.to.part)
                    ),
                    2.0,
                    next,
                    Vec::new(),
                );
            }
        }
        // Logic that waits for itself gets a moment to think.
        let logic = |id: &str| matches!(spec.part(id).map(|p| &p.does), Some(Does::Logic(_)));
        if logic(&wire.from.part) && logic(&wire.to.part) {
            let mut next = spec.clone();
            let id = next.fresh_id("moment");
            let does = Does::Logic(Logic {
                op: LogicOp::Delay,
                seconds: 0.2,
            });
            next.parts.push(Part::new(&id, "", "", does));
            next.wires[n].to = End::new(&id, "in");
            next.wire((&id, "out"), (&wire.to.part, &wire.to.port));
            offer(
                format!("Put a short Delay between {from_to}"),
                1.6,
                next,
                Vec::new(),
            );
        }
        // A plate that has to be held down can be remembered instead.
        let plate = matches!(
            spec.part(&wire.from.part).map(|p| &p.does),
            Some(Does::Plate(_))
        );
        if plate && wire.to.port == "drive" {
            let mut next = spec.clone();
            let id = next.fresh_id("stays");
            let does = Does::Logic(Logic {
                op: LogicOp::Latch,
                ..Logic::default()
            });
            next.parts.push(Part::new(&id, "", "", does));
            next.wires[n].to = End::new(&id, "set");
            next.wire((&id, "out"), (&wire.to.part, &wire.to.port));
            offer(
                format!(
                    "Let {} stay as it is once {} was stepped on",
                    title(&wire.to.part),
                    title(&wire.from.part)
                ),
                2.5,
                next,
                Vec::new(),
            );
        }
        // Another control, on the far side of what it opens.
        if wire.to.port == "drive" && single && twin.is_none() {
            for (place, kit) in far_sides(spec, &wire.to.part, &wire.from.part) {
                let mut next = spec.clone();
                let label = format!("Button at {}", spec.title(&place));
                let id = next.fresh_id(&label);
                let either = {
                    next.parts.push(Part::new(
                        &id,
                        &label,
                        &format!("{NEW}{}", from.adds.len()),
                        Does::Control(Control {
                            press: Press::Pulse,
                            seconds: 8.0,
                            place: place.clone(),
                            ..Control::default()
                        }),
                    ));
                    next.fresh_id("either")
                };
                next.parts.push(Part::new(
                    &either,
                    "",
                    "",
                    Does::Logic(Logic {
                        op: LogicOp::Any,
                        ..Logic::default()
                    }),
                ));
                next.wires[n].to = End::new(&either, "in");
                next.wire((&id, "on"), (&either, "in"));
                next.wire((&either, "out"), (&wire.to.part, "drive"));
                offer(
                    format!(
                        "Put a button at {} that opens {} too",
                        spec.title(&place),
                        title(&wire.to.part)
                    ),
                    3.0,
                    next,
                    vec![Add { kit, label, place }],
                );
            }
        }
    }
    unfed(spec, from.adds.len(), &mut offer);
    for (n, part) in spec.parts.iter().enumerate() {
        let mut change = |about: String, cost: f32, does: Does| {
            let mut next = spec.clone();
            next.parts[n].does = does;
            offer(about, cost, next, Vec::new());
        };
        match &part.does {
            Does::Control(control) => {
                let with = |press, seconds| {
                    Does::Control(Control {
                        press,
                        seconds,
                        ..control.clone()
                    })
                };
                let name = part.title();
                if control.press != Press::Toggle {
                    let about = format!("Let {name} be switched on and off");
                    change(about, 1.5, with(Press::Toggle, control.seconds));
                }
                if control.press != Press::Once {
                    let about = format!("Let {name} stay on once it was worked");
                    change(about, 1.5, with(Press::Once, control.seconds));
                }
                if control.press == Press::Pulse {
                    for times in [2.0, 4.0] {
                        let seconds = (control.seconds * times).ceil();
                        change(
                            format!("Let {name} stay on for {seconds} s"),
                            0.5 + times * 0.1,
                            with(Press::Pulse, seconds),
                        );
                    }
                }
            }
            Does::Plate(plate) => {
                if plate.count > 1 {
                    let plate = Plate {
                        count: plate.count - 1,
                        ..plate.clone()
                    };
                    let about = format!("Let {} on {} be enough", plate.count, part.title());
                    change(about, 1.5, Does::Plate(plate));
                }
                if !plate.takes.is_empty() {
                    let plate = Plate {
                        takes: String::new(),
                        ..plate.clone()
                    };
                    change(
                        format!("Let anything count on {}", part.title()),
                        2.0,
                        Does::Plate(plate),
                    );
                }
                // Something to put on it, where a player begins.
                let mut next = spec.clone();
                let label = format!("Crate for {}", part.title());
                let id = next.fresh_id("crate");
                let place = if spec.start.is_empty() {
                    plate.place.clone()
                } else {
                    spec.start.clone()
                };
                if !place.is_empty() {
                    next.cargo.push(Cargo {
                        id: id.clone(),
                        label: label.clone(),
                        actor: format!("{NEW}{}", from.adds.len()),
                        place: place.clone(),
                        counts_as: label.clone(),
                    });
                    if let Does::Plate(plate) = &mut next.parts[n].does
                        && !plate.takes.is_empty()
                    {
                        plate.takes = format!("{}, {label}", plate.takes);
                    }
                    let about =
                        format!("Put a crate at {} for {}", spec.title(&place), part.title());
                    offer(
                        about,
                        3.0,
                        next,
                        vec![Add {
                            kit: Kit::Crate,
                            label,
                            place,
                        }],
                    );
                }
            }
            Does::Store(store) if !store.endless => {
                let mut offered = HashSet::new();
                for more in [1, 2, 4] {
                    let amount = (store.amount + more).min(store.capacity.max(store.amount + more));
                    if offered.insert(amount) {
                        let capacity = store.capacity.max(amount);
                        change(
                            format!("Begin with {amount} {} in {}", store.resource, part.title()),
                            1.4 + more as f32 * 0.3,
                            Does::Store(Store {
                                amount,
                                capacity,
                                ..store.clone()
                            }),
                        );
                    }
                }
            }
            Does::Mover(mover) if mover.cost.amount > 0 => {
                let mut next = (**mover).clone();
                next.cost.amount -= 1;
                let about = format!("Let {} need {} less", part.title(), 1);
                change(about, 2.0, Does::Mover(Box::new(next)));
            }
            _ => {}
        }
    }
    for (n, rule) in spec.rules.iter().enumerate() {
        let mut next = spec.clone();
        next.rules.remove(n);
        let name = if rule.label.is_empty() {
            &rule.id
        } else {
            &rule.label
        };
        offer(
            format!("Give up the rule \"{name}\""),
            6.0,
            next,
            Vec::new(),
        );
    }
    out
}

/// Something that would go by a signal and has none: wire it to what is
/// there, or put a lever by it.
fn unfed(
    spec: &MachineSpec,
    added: usize,
    offer: &mut impl FnMut(String, f32, MachineSpec, Vec<Add>),
) {
    let fed = |part: &str, port: &str| {
        (spec.wires.iter()).any(|w| w.to.part == part && w.to.port == port)
    };
    let used = |part: &str| spec.wires.iter().any(|w| w.from.part == part);
    for part in &spec.parts {
        let port = match &part.does {
            Does::Mover(mover) => {
                let goes = |stop: &Stop| fed(&part.id, &format!("go:{}", stop.id));
                if fed(&part.id, "follow") || mover.stops.iter().any(goes) {
                    continue;
                }
                "drive"
            }
            Does::Logic(logic) if logic.op == LogicOp::Latch => "set",
            Does::Logic(_) => "in",
            Does::Flow(_) => "run",
            _ => continue,
        };
        if fed(&part.id, port) {
            continue;
        }
        for other in spec.parts.iter().filter(|p| p.id != part.id) {
            let out = match &other.does {
                Does::Control(_) | Does::Plate(_) => "on",
                Does::Logic(_) => "out",
                _ => continue,
            };
            let mut next = spec.clone();
            next.wire((&other.id, out), (&part.id, port));
            let cost = if used(&other.id) { 2.2 } else { 1.0 };
            let about = format!("Wire {} to {}", other.title(), part.title());
            offer(about, cost, next, Vec::new());
        }
        for (place, _) in far_sides(spec, &part.id, "") {
            let mut next = spec.clone();
            let label = format!("Lever at {}", spec.title(&place));
            let id = next.fresh_id(&label);
            let does = Does::Control(Control {
                place: place.clone(),
                ..Control::default()
            });
            let actor = format!("{NEW}{added}");
            next.parts.push(Part::new(&id, &label, &actor, does));
            next.wire((&id, "on"), (&part.id, port));
            let about = format!("Put a lever at {} for {}", spec.title(&place), part.title());
            let kit = Kit::Lever;
            offer(about, 3.0, next, vec![Add { kit, label, place }]);
        }
    }
}

fn lower(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or(String::new(), |c| {
        c.to_lowercase().collect::<String>() + chars.as_str()
    })
}

/// Places on either side of the ways that `mover` opens, but for the one its
/// own control is at.
fn far_sides(spec: &MachineSpec, mover: &str, control: &str) -> Vec<(String, Kit)> {
    let own = match spec.part(control).map(|p| &p.does) {
        Some(Does::Control(c)) => c.place.as_str(),
        Some(Does::Plate(p)) => p.place.as_str(),
        _ => "",
    };
    let mut out: Vec<(String, Kit)> = Vec::new();
    for way in &spec.ways {
        if !way.when.iter().any(|t| t.part == mover) {
            continue;
        }
        for end in [&way.from, &way.to] {
            if end != own && !out.iter().any(|(p, _)| p == end) {
                out.push((end.clone(), Kit::Button));
            }
        }
    }
    out
}

/// A repair in a few lines.
pub fn describe(fix: &Fix) -> String {
    match compile(&fix.machine) {
        Ok((plan, _)) if !fix.steps.is_empty() => {
            format!("{}. Then: {}", fix.about, tell(&plan, &fix.steps))
        }
        _ => fix.about.clone(),
    }
}
