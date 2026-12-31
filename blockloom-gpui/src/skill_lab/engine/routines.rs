//! Invoke named message strands in place. Validate all writers before dispatch.
use super::*;
use std::collections::{BTreeMap, HashSet};

pub const TEST: &str = "Check bound routine";

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Binding {
    pub names: [String; 2],
    pub radius: u8,
    pub proximity: bool,
    pub approved: bool,
    pub cancel_key: bool,
}

fn kinds(s: &Strand) -> Vec<&K> {
    s.instructions.iter().map(|i| &i.kind).collect()
}

pub fn options(worker: &Actor, index: usize) -> Vec<String> {
    worker
        .graph
        .strands
        .iter()
        .filter_map(|s| match kinds(s).as_slice() {
            [K::WhenMessage { name }, K::Verb { verb, .. }] if index == 0 && verb == "approach" => {
                Some(name.clone())
            }
            [K::WhenMessage { name }, K::Broadcast { .. }] if index == 1 => Some(name.clone()),
            _ => None,
        })
        .collect()
}

impl Binding {
    pub fn new(worker: &Actor) -> Self {
        Self {
            names: [0, 1].map(|i| options(worker, i).into_iter().next().unwrap_or_default()),
            radius: 4,
            proximity: true,
            approved: false,
            cancel_key: true,
        }
    }
}

struct Plan {
    target: String,
    listeners: Vec<(String, String, String)>,
    cancel: Option<String>,
    summary: String,
    effects: Vec<String>,
}

fn operation(k: &K) -> String {
    if let K::Verb { verb, .. } = k {
        return verb.clone();
    }
    serde_json::to_value(k)
        .ok()
        .and_then(|json| json["type"].as_str().map(String::from))
        .unwrap_or_else(|| "unknown block".into())
}

fn valid(s: &str) -> bool {
    !s.is_empty() && s.trim() == s && s.len() <= 80 && !s.contains('|')
}

// Only literal leaf actions can be started. No open-ended message chains.
fn plan(s: &Scene, worker: &str, b: &Binding, budget: u16) -> Result<Plan> {
    ensure!(
        s.world.mode.is_3d(),
        "Bound routines require 3D: choose a 3D scene"
    );
    let mut entries = HashSet::new();
    let mut acknowledgements = HashSet::new();
    let mut destinations = BTreeMap::new();
    let mut sends = BTreeMap::new();
    let mut listeners = BTreeMap::<String, Vec<_>>::new();
    let mut cancel = None;
    let mut timers = vec![];
    let mut effects = vec![];
    let mut moving = HashSet::new();
    let mut actor_names = HashSet::new();
    let mut ids = HashSet::new();
    for a in &s.actors {
        ensure!(
            valid(&a.id)
                && valid(&a.name)
                && !a.id.eq_ignore_ascii_case("mouse")
                && ids.insert(&a.id)
                && actor_names.insert(a.name.to_lowercase()),
            "Ambiguous actor: use unique names and IDs"
        );
        ensure!(
            a.components.job_spot().is_none(),
            "Unrelated job on {}: use a layout without jobs",
            a.name
        );
        for strand in &a.graph.strands {
            let ops = kinds(strand);
            if a.id == worker {
                let [K::WhenMessage { name }, action] = ops.as_slice() else {
                    anyhow::bail!(
                        "Unsupported strand on {} ({}): start with When message and use one Approach or Broadcast",
                        a.name,
                        ops.iter()
                            .take(5)
                            .map(|k| operation(k))
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                };
                ensure!(
                    valid(name) && entries.insert(name.clone()),
                    "Repeated or invalid entry on {}: use distinct literal messages",
                    a.name
                );
                match action {
                    K::Verb { verb, args } if verb == "approach" => {
                        let [
                            V::Text { value: target },
                            V::Number { value: speed },
                            V::Number { value: reach },
                            V::Number { value: timeout },
                        ] = args.as_slice()
                        else {
                            anyhow::bail!(
                                "{name}: bind literal destination, speed, reach and timeout"
                            )
                        };
                        ensure!(
                            *speed > 0.
                                && *speed <= 20.
                                && *reach > 0.
                                && *reach <= 2.
                                && *timeout > 0.
                                && *timeout <= 5.,
                            "Invalid walk {name}: use speed up to 20, reach up to 2 and timeout up to 5 seconds"
                        );
                        destinations
                            .insert(name.clone(), (target.clone(), *speed, *reach, *timeout));
                    }
                    K::Broadcast { name: msg } if valid(msg) => {
                        sends.insert(name.clone(), msg.clone());
                    }
                    K::Verb { verb, args }
                        if verb == "stop_approach" && args.is_empty() && cancel.is_none() =>
                    {
                        cancel = Some(name.clone())
                    }
                    _ => anyhow::bail!(
                        "Unsupported {} in {name}: use literal Approach, Broadcast or Stop approach",
                        operation(action)
                    ),
                }
            } else {
                match ops.as_slice() {
                    [
                        K::WhenMessage { name },
                        K::Say {
                            text: V::Text { value: words },
                        },
                        K::Broadcast { name: ack },
                    ] => {
                        ensure!(
                            valid(name)
                                && valid(ack)
                                && valid(words)
                                && acknowledgements.insert(ack.clone()),
                            "Invalid receipt on {}: use a unique acknowledgment after Say",
                            a.name
                        );
                        listeners.entry(name.clone()).or_default().push((
                            a.id.clone(),
                            ack.clone(),
                            words.clone(),
                        ));
                    }
                    [
                        K::WhenStarted,
                        K::Wait {
                            duration: V::Number { value: delay },
                        },
                        effect,
                    ] if *delay >= 0.1 && *delay <= 60. => {
                        let description = match effect {
                            K::ChangePosition {
                                axis,
                                by: V::Number { value },
                            } if value.abs() <= 100. && a.components.get("Body").is_some() => {
                                moving.insert(&a.id);
                                format!("move {axis:?} by {value}")
                            }
                            K::Say {
                                text: V::Text { value },
                            } if valid(value) => format!("say {value}"),
                            K::Broadcast { name } => {
                                timers.push(name.clone());
                                format!("send {name}")
                            }
                            _ => anyhow::bail!(
                                "Unsupported timed {} on {}: use a literal obstacle move, Say or walk cancellation",
                                operation(effect),
                                a.name
                            ),
                        };
                        effects.push(format!("{} at {delay}s: {description}", a.name));
                    }
                    _ => anyhow::bail!(
                        "Unsupported strand on {} ({}): use When message, Say, Broadcast receipt or a literal start timer",
                        a.name,
                        ops.iter()
                            .take(5)
                            .map(|k| operation(k))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                }
            }
        }
    }
    ensure!(
        entries.len() <= 16 && effects.len() <= 8,
        "Too many routines or timers: keep at most 16 entries and 8 timers"
    );
    ensure!(
        timers.iter().all(|n| Some(n) == cancel.as_ref()),
        "Unexpected timed broadcast: only trigger the worker's Stop approach entry"
    );
    ensure!(
        listeners
            .keys()
            .all(|n| !entries.contains(n) && sends.values().any(|v| v == n))
            && sends.values().all(|n| listeners.contains_key(n))
            && acknowledgements
                .iter()
                .all(|n| !entries.contains(n) && !listeners.contains_key(n)),
        "Ambiguous messages: keep entry, delivery and receipt channels separate and give every broadcast a receiver"
    );
    let (target, speed, reach, timeout) = destinations
        .get(&b.names[0])
        .context("Choose an existing When message with one Approach")?;
    ensure!(
        *timeout * 60. + 8. <= f64::from(budget),
        "Walk timeout exceeds budget: shorten the routine or increase ticks"
    );
    // Studio's actor picker stores names. The verb also accepts direct IDs.
    ensure!(
        valid(target)
            && !["me", "myself"]
                .iter()
                .any(|n| target.eq_ignore_ascii_case(n)),
        "Self target: select another actor in Approach"
    );
    let goal = s
        .actor(target)
        .or_else(|| {
            s.actors
                .iter()
                .find(|a| a.name.eq_ignore_ascii_case(target))
        })
        .context("Unknown destination: select the target actor in Approach")?;
    let target = &goal.id;
    ensure!(
        target != worker && goal.components.terrain().is_none(),
        "Invalid destination: select another actor"
    );
    ensure!(
        !moving.contains(target),
        "Moving destination: keep the selected target fixed during the walk"
    );
    let msg = sends
        .get(&b.names[1])
        .context("Choose an existing When message with one Broadcast")?;
    let mut group = listeners.remove(msg).unwrap();
    group.sort_by_key(|(id, _, _)| s.actor(id).unwrap().name.clone());
    ensure!(
        (1..=8).contains(&group.len()) && (1..=12).contains(&b.radius),
        "Invalid audience: use 1 to 8 receivers within 1 to 12 metres"
    );
    let mut unique = HashSet::new();
    let mut details = vec![];
    for (id, ack, words) in &group {
        ensure!(
            !moving.contains(id) && id != target && unique.insert(id),
            "Ambiguous audience: use distinct fixed recipients and destination"
        );
        details.push(format!(
            "{} says {words} then {ack}",
            s.actor(id).unwrap().name
        ));
    }
    let summary = format!(
        "A requires arrival at {} within {reach} m, speed {speed}, timeout {timeout}s. B sends {msg} and requires all receipts: {}",
        goal.name,
        details.join(", ")
    );
    Ok(Plan {
        target: target.clone(),
        listeners: group,
        cancel,
        summary,
        effects,
    })
}

pub(super) fn ids(p: &Project, s: &Scene, d: &Draft) -> Result<[String; 3]> {
    let worker = &p
        .actor(&d.ids[0])
        .context("Missing worker: reselect the NPC")?
        .name;
    let actor = s
        .actors
        .iter()
        .find(|a| &a.name == worker)
        .context("Missing NPC: match its name in each layout")?;
    let plan = plan(s, &actor.id, d.binding.as_ref().unwrap(), d.budget)?;
    Ok([actor.id.clone(), plan.target, plan.listeners[0].0.clone()])
}

pub fn preview(p: &Project, d: &Draft) -> Result<Vec<String>> {
    let b = d.binding.as_ref().context("Select routines")?;
    let mut details = vec![];
    let mut contract = None;
    let mut timers = BTreeMap::<String, Vec<&str>>::new();
    for (s, role) in p.scenes.iter().zip(&d.roles) {
        if *role == Role::Skip {
            continue;
        }
        project(p, s, d).with_context(|| format!("Cannot use {}", s.name))?;
        let ids = bind(p, s, d)?;
        let plan = plan(s, &ids[0], b, d.budget)?;
        if let Some(old) = &contract {
            ensure!(
                old == &plan.summary,
                "Different actions or recipients in {}: match the selected routines across layouts",
                s.name
            );
        } else {
            contract = Some(plan.summary.clone());
            details.push(plan.summary);
        }
        for effect in plan
            .effects
            .into_iter()
            .chain(plan.cancel.map(|n| format!("{n} stops the walk")))
        {
            timers.entry(effect).or_default().push(&s.name)
        }
    }
    let total = d.roles.iter().filter(|r| **r != Role::Skip).count();
    for (effect, layouts) in timers {
        let where_ = if layouts.len() == total {
            "All layouts".into()
        } else {
            layouts.join(", ")
        };
        details.push(format!("{where_}: {effect}"))
    }
    Ok(details)
}

fn distance(id: &str) -> V {
    op(Op::from_name("DistanceTo"), vec![txt(id)])
}
fn any(args: Vec<V>) -> V {
    args.into_iter()
        .reduce(|a, b| op(Op::Or, vec![a, b]))
        .unwrap()
}

pub(super) fn lower(
    doc: &mut Project,
    worker: &str,
    d: &Draft,
    rows: [Choice; 2],
    inspect: bool,
) -> Result<()> {
    let b = d.binding.as_ref().unwrap();
    ensure!(
        b.approved,
        "Actions not approved: review the actions and conditions"
    );
    let plan = plan(doc.active_scene(), worker, b, d.budget)?;
    let actor = doc.actor_mut(worker).unwrap();
    let near = and(plan
        .listeners
        .iter()
        .map(|(id, _, _)| op(Op::Lt, vec![distance(id), num(b.radius.into())]))
        .collect());
    let mut actions = vec![
        K::WhenStarted,
        set("Service choice", txt(d.fallback.key())),
        set("Service near", num(0.)),
        when(near, vec![set("Service near", num(1.))]),
    ];
    let input = if b.proximity {
        op(
            Op::Sub,
            vec![
                op(Op::Add, vec![var("Service near"), var("Service near")]),
                num(1.),
            ],
        )
    } else {
        op(Op::from_name("MyPosition"), vec![txt(axis(d.axis))])
    };
    actions.push(set("Service input", input));
    for (test, c) in [(Op::Lt, rows[0]), (Op::Gt, rows[1])] {
        actions.push(when(
            op(test, vec![var("Service input"), num(0.)]),
            vec![set("Service choice", txt(c.key()))],
        ));
    }
    let chosen = |c: Choice| eq(var("Service choice"), txt(c.key()));
    let mut receipts = vec![];
    for (i, (_, ack, _)) in plan.listeners.iter().enumerate() {
        let slot = format!("Service receipt {i}");
        actions.push(set(&slot, num(0.)));
        strand(
            actor,
            2200 + i as i32 * 480,
            vec![K::WhenMessage { name: ack.clone() }, set(&slot, num(1.))],
        );
        receipts.push(var(&slot));
    }
    if b.cancel_key {
        strand(
            actor,
            1650,
            vec![
                K::WhenKeyPressed { key: "x".into() },
                verb("stop_approach", vec![]),
            ],
        );
    }
    let all = and(receipts.iter().map(|v| eq(v.clone(), num(1.))).collect());
    let expired = || op(Op::Gt, vec![clock(), num((d.budget as f64 - 2.) / 60.)]);
    let result = || reporter("approach_result", &[]);
    actions.push(when(
        chosen(Left),
        vec![
            K::Broadcast {
                name: b.names[0].clone(),
            },
            K::WaitUntil {
                condition: any(vec![
                    expired(),
                    and(vec![
                        op(Op::Neq, vec![result(), txt("")]),
                        op(Op::Neq, vec![result(), txt("walking")]),
                    ]),
                ]),
            },
            when(
                eq(result(), txt("walking")),
                vec![verb("stop_approach", vec![])],
            ),
        ],
    ));
    actions.push(when(
        and(vec![chosen(Right), eq(var("Service near"), num(1.))]),
        vec![
            K::Broadcast {
                name: b.names[1].clone(),
            },
            K::WaitUntil {
                condition: any(vec![expired(), all.clone()]),
            },
        ],
    ));
    actions.push(set("Service done", num(1.)));
    strand(actor, 1000, actions);
    let mut check = vec![
        K::WhenTestRuns { name: TEST.into() },
        K::WaitUntil {
            condition: eq(var("Service done"), num(1.)),
        },
    ];
    let arrived = reporter("arrived_at", &[&plan.target]);
    if inspect {
        let mut fields = vec![txt("routine")];
        for v in [
            var("Service choice"),
            var("Service input"),
            var("Service near"),
            result(),
            arrived,
            distance(&plan.target),
            clock(),
        ]
        .into_iter()
        .chain(receipts)
        {
            fields.extend([txt("|"), v]);
        }
        check.push(verb("fail_test", vec![op(Op::Join, fields)]));
    } else {
        check.push(verb(
            "expect",
            vec![
                and(vec![
                    op(Op::Lt, vec![clock(), num(d.budget as f64 / 60.)]),
                    any(vec![
                        and(vec![chosen(Left), arrived]),
                        and(vec![chosen(Right), eq(var("Service near"), num(1.)), all]),
                    ]),
                ]),
                txt("Routine incomplete: check arrival, interruption and receipts"),
            ],
        ));
        check.push(verb("pass_test", vec![]));
    }
    strand(actor, 3200, check);
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Outcome {
    pub near: bool,
    pub remaining: f64,
    pub receipts: Vec<String>,
    pub terminal: String,
    pub elapsed: f64,
}

pub(super) fn evaluate(
    s: &Scene,
    worker: &str,
    d: &Draft,
    rows: [Choice; 2],
    f: &[&str],
    ticks: u64,
) -> Result<Evidence> {
    let b = d.binding.as_ref().unwrap();
    let plan = plan(s, worker, b, d.budget)?;
    ensure!(
        f.len() == 8 + plan.listeners.len() && f[0] == "routine",
        "Missing routine proof: inspect the native player output {f:?}"
    );
    let observed = f[2].parse::<f64>()?;
    let near = match f[3] {
        "0" => false,
        "1" => true,
        _ => anyhow::bail!("Invalid range reading: inspect the player"),
    };
    let expected = if observed < 0. {
        rows[0]
    } else if observed > 0. {
        rows[1]
    } else {
        d.fallback
    };
    let arrived = f[5].parse::<bool>()?;
    let remaining = f[6].parse::<f64>()?;
    let elapsed = f[7].parse::<f64>()?;
    ensure!(
        observed.is_finite()
            && remaining.is_finite()
            && elapsed.is_finite()
            && f[1] == expected.key()
            && (!b.proximity || observed == if near { 1. } else { -1. }),
        "Observation mismatch: reject this comparison"
    );
    let mut receipts = vec![];
    for (flag, (id, ack, _)) in f[8..].iter().zip(&plan.listeners) {
        match *flag {
            "1" => receipts.push(format!("{} ({ack})", s.actor(id).unwrap().name)),
            "0" => {}
            _ => anyhow::bail!("Malformed receipt: reject this comparison"),
        }
    }
    ensure!(
        (expected == Left || f[4].is_empty())
            && arrived == (f[4] == "arrived")
            && (receipts.is_empty()
                || expected == Right && near && receipts.len() == plan.listeners.len()),
        "Unexpected or partial effect: inspect the actor messages"
    );
    let (terminal, complete) = match expected {
        Left => (f[4].to_owned(), arrived),
        Right if !near => ("Outside range".to_owned(), false),
        Right => (
            format!("{}/{} acknowledged", receipts.len(), plan.listeners.len()),
            receipts.len() == plan.listeners.len(),
        ),
        Wait => ("Wait".to_owned(), false),
    };
    ensure!(
        !complete || elapsed < d.budget as f64 / 60.,
        "Late action: shorten the routine"
    );
    Ok(Evidence {
        choice: f[1].into(),
        claim: String::new(),
        arrival: f[4].into(),
        board: String::new(),
        before: [0.; 2],
        after: [0.; 2],
        ticks,
        observed,
        won: complete,
        routine: Some(Outcome {
            near,
            remaining,
            receipts,
            terminal,
            elapsed,
        }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (Project, Draft) {
        let p = blockloom_core::project::read_project_dir(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/skills/storm"),
        )
        .unwrap();
        let mut d = Draft::new(&p, &p.actors[0].id);
        d.roles.fill(Role::Check);
        let binding = d.binding.as_mut().unwrap();
        binding.names[0] = options(&p.actors[0], 0)[1].clone();
        (p, d)
    }

    #[test]
    fn picker_names_resolve_to_the_same_local_target_as_ids() {
        let (mut p, d) = fixture();
        let b = d.binding.as_ref().unwrap();
        let worker = &d.ids[0];
        let id = plan(p.active_scene(), worker, b, d.budget).unwrap().target;
        let name = p.actor(&id).unwrap().name.clone();
        let set_target = |p: &mut Project, value: &str| {
            let strand =
                std::sync::Arc::make_mut(&mut p.actor_mut(worker).unwrap().graph.strands[1]);
            let K::Verb { args, .. } = &mut strand.instructions[1].kind else {
                panic!()
            };
            args[0] = txt(value);
        };
        set_target(&mut p, &name);
        preview(&p, &d).unwrap();
        assert_eq!(
            plan(p.active_scene(), worker, b, d.budget).unwrap().target,
            id
        );
        for bad in ["myself", "me", "deleted actor"] {
            set_target(&mut p, bad);
            assert!(preview(&p, &d).is_err());
        }
    }

    #[test]
    fn binding_is_additive_and_requires_consent() {
        let (p, mut d) = fixture();
        preview(&p, &d).unwrap();
        assert!(changes(&p, &d, d.rows).is_err());
        d.binding.as_mut().unwrap().approved = true;
        let output = changes(&p, &d, d.rows).unwrap();
        assert_eq!(output.len(), 1);
        let old = &p.actors[0];
        let new = &output[0];
        assert_eq!(old.components, new.components);
        for (i, s) in old.graph.strands.iter().enumerate() {
            assert_eq!(s, &new.graph.strands[i]);
        }
        assert!(new.graph.strands.len() > old.graph.strands.len());
    }

    #[test]
    fn preflight_rejects_unsupported_writers_and_missing_receivers() {
        let (mut p, d) = fixture();
        let mut broken = p.clone();
        strand(&mut broken.actors[0], 0, vec![K::WhenStarted, K::StopAll]);
        assert!(format!("{:#}", preview(&broken, &d).unwrap_err()).contains("StopAll"));
        let mut broken = p.clone();
        broken.scenes[1].actors.remove(2);
        assert!(preview(&broken, &d).is_err());
        let dup = p.actors[1].graph.clone();
        p.actors[2].graph = dup;
        assert!(preview(&p, &d).is_err());
    }

    #[test]
    fn incomplete_receipts_and_false_arrival_never_win() {
        let (p, d) = fixture();
        let s = p.active_scene();
        let run = |proof: &str| {
            evaluate(
                s,
                &d.ids[0],
                &d,
                d.rows,
                &proof.split('|').collect::<Vec<_>>(),
                10,
            )
        };
        assert!(run("routine|right|1|1||false|8|0.1|1|0").is_err());
        assert!(run("routine|right|1|1||false|8|0.1|0|0").is_ok_and(|t| !t.won));
        assert!(run("routine|left|-1|0|walking|true|8|0.1|0|0").is_err());
        assert!(run("routine|left|-1|0|stopped|false|8|0.1|0|0").is_ok_and(|t| !t.won));
    }
}
