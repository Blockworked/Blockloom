//! A closed, single-worker projection of creator-selected scene data.
pub mod routines;
use super::skill::{self, Choice};
use Choice::*;
use anyhow::{Context, Result, ensure};
use blockloom_core::{
    ai::jobs::JobSpotSpec,
    blocks::{Instruction, InstructionKind as K, Strand},
    components::ActorComponent,
    pack::GamePack,
    project::{Actor, Project, Scene},
    scene::{Axis, Visual},
    value::{Op, Value as V},
    verbs::OPERATOR,
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

pub const CHECK: &str = "Check station service";
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Role {
    Skip,
    Practice,
    Check,
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Draft {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binding: Option<routines::Binding>,
    pub ids: [String; 3],
    pub axis: Axis,
    pub rows: [Choice; 2],
    pub fallback: Choice,
    pub budget: u16,
    pub speeds: [u8; 2],
    pub raise: bool,
    pub roles: Vec<Role>,
    pub pause: bool,
}

pub fn marker(a: &Actor) -> bool {
    a.components.visual().is_some()
        && a.components
            .iter()
            .all(|c| matches!(c.name(), "Place" | "Look" | "Render" | "JobSpot"))
}

impl Draft {
    pub fn new(p: &Project, worker: &str) -> Self {
        let binding = p
            .actor(worker)
            .filter(|a| !a.graph.strands.is_empty())
            .map(routines::Binding::new);
        let mut targets = p
            .actors
            .iter()
            .filter(|a| a.id != worker && marker(a))
            .map(|a| a.id.clone());
        Self {
            ids: if binding.is_some() {
                [worker.into(), String::new(), String::new()]
            } else {
                [
                    worker.into(),
                    targets.next().unwrap_or_default(),
                    targets.next().unwrap_or_default(),
                ]
            },
            binding,
            axis: Axis::X,
            rows: [Left, Right],
            fallback: Wait,
            budget: 180,
            speeds: [5; 2],
            raise: true,
            roles: p
                .scenes
                .iter()
                .map(|s| {
                    if s.id == p.active_scene {
                        Role::Check
                    } else {
                        Role::Skip
                    }
                })
                .collect(),
            pause: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Evidence {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routine: Option<routines::Outcome>,
    pub choice: String,
    pub claim: String,
    pub arrival: String,
    pub board: String,
    pub before: [f64; 2],
    pub after: [f64; 2],
    pub ticks: u64,
    pub observed: f64,
    pub won: bool,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Pair {
    pub scene: usize,
    pub traces: Vec<Evidence>,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Report {
    pub practice: Vec<Pair>,
    pub pairs: Vec<Pair>,
    pub fit: Option<[Choice; 2]>,
    pub veto: Option<String>,
}
pub const ARMS: [&str; 5] = ["Always A", "Always B", "Side", "Manual", "Fit"];
pub fn arms(d: &Draft, fit: Option<[Choice; 2]>) -> Vec<[Choice; 2]> {
    let mut list = vec![[Left; 2], [Right; 2], [Left, Right], d.rows];
    list.extend(fit);
    list
}
#[derive(Default)]
pub struct Control {
    pub stop: AtomicBool,
    pub resume: AtomicBool,
}
pub type Progress = Box<dyn Fn(String) + Send>;

fn txt(s: &str) -> V {
    V::text(s)
}
fn num(n: f64) -> V {
    V::number(n)
}
fn var(s: &str) -> V {
    V::Var { name: s.into() }
}
fn set(name: &str, value: V) -> K {
    K::SetVariable {
        name: name.into(),
        value,
    }
}
fn op(o: Op, args: Vec<V>) -> V {
    V::op(o, args)
}
fn reporter(s: &str, args: &[&str]) -> V {
    op(
        Op::from_name(OPERATOR),
        std::iter::once(s)
            .chain(args.iter().copied())
            .map(txt)
            .collect(),
    )
}
fn verb(name: &str, args: Vec<V>) -> K {
    K::Verb {
        verb: name.into(),
        args,
    }
}
fn eq(a: V, b: V) -> V {
    op(Op::Eq, vec![a, b])
}
fn and(args: Vec<V>) -> V {
    args.into_iter()
        .reduce(|a, b| op(Op::And, vec![a, b]))
        .unwrap()
}
fn when(condition: V, v: Vec<K>) -> K {
    K::If {
        condition,
        body: v.into_iter().map(Instruction::new).collect(),
    }
}
fn strand(a: &mut Actor, x: i32, v: Vec<K>) {
    a.graph.push_strand(Strand::with_instructions(
        x,
        0,
        v.into_iter().map(Instruction::new).collect::<Vec<_>>(),
    ));
}
fn clock() -> V {
    op(Op::from_name("Timer"), vec![])
}
fn position(id: &str) -> V {
    op(Op::from_name("ActorPosition"), vec![txt(id), txt("Y")])
}
fn owns() -> V {
    and(vec![
        op(Op::Neq, vec![var("Service ticket"), txt("")]),
        eq(var("Service ticket"), reporter("my_claim", &[])),
    ])
}
fn axis(a: Axis) -> &'static str {
    match a {
        Axis::X => "X",
        Axis::Y => "Y",
        Axis::Z => "Z",
    }
}

fn bind(p: &Project, s: &Scene, d: &Draft) -> Result<[String; 3]> {
    ensure!(
        s.world.mode == p.world.mode && s.world.fixed_rate == 60.,
        "Unsupported scene: choose the same dimension at 60 Hz"
    );
    if d.binding.is_some() {
        return routines::ids(p, s, d);
    }
    let mut ids = d.ids.clone();
    for id in &mut ids {
        let name = &p
            .actor(id)
            .context("Missing binding: choose existing actors")?
            .name;
        let matches: Vec<_> = s.actors.iter().filter(|a| &a.name == name).collect();
        ensure!(
            matches.len() == 1,
            "Ambiguous or missing actor {name}: use unique matching names in {}",
            s.name
        );
        *id = matches[0].id.clone();
    }
    ensure!(
        ids[0] != ids[1] && ids[0] != ids[2] && ids[1] != ids[2],
        "Repeated binding: choose three different actors"
    );
    Ok(ids)
}

fn project(p: &Project, s: &Scene, d: &Draft) -> Result<Project> {
    ensure!(
        s.actors.len() <= 256
            && !p.living.enabled
            && p.simulation.is_none()
            && p.checkpoint.is_none()
            && p.systems.is_empty()
            && p.plugin_resources.is_empty(),
        "Unsupported simulation: use an ordinary scene of at most 256 actors without systems or plugins"
    );
    let ids = bind(p, s, d)?;
    let worker = s.actor(&ids[0]).unwrap();
    ensure!(
        worker
            .components
            .character_motor()
            .is_none_or(|m| m.enabled && m.owner == blockloom_core::physics::motor::MotorOwner::Ai)
            && (!s.world.mode.is_3d()
                || worker
                    .components
                    .character_controller()
                    .is_some_and(|c| c.enabled && c.detect_collisions)
                    && worker.components.character_motor().is_some()),
        "Unsupported worker: select an AI motor with a colliding 3D character controller"
    );
    ensure!(
        worker
            .graph
            .variables
            .iter()
            .all(|v| !v.name.starts_with("Service ")),
        "Local name conflict: rename worker variables starting with Service"
    );
    for a in &s.actors {
        if let Some(r) = a.components.plugin_records().next() {
            anyhow::bail!(
                "Cannot isolate {} on {}: choose a scene without plugin components",
                r.name(),
                a.name
            );
        }
        if let Some(t) = a.components.terrain() {
            ensure!(
                s.world.mode.is_3d()
                    && t.heights.is_empty()
                    && t.holes.is_empty()
                    && t.splat.is_empty()
                    && t.scatter.is_empty()
                    && t.grass.is_empty()
                    && t.resolution <= 257,
                "Terrain requires external data: use flat terrain up to 257 samples without foliage"
            );
        }
        ensure!(
            (d.binding.is_some() || a.graph.strands.is_empty())
                && a.components.iter().all(|c| matches!(
                    c.name(),
                    "Place"
                        | "Look"
                        | "Render"
                        | "Body"
                        | "CharacterController"
                        | "CharacterMotor"
                        | "Pathfinder"
                        | "Terrain"
                        | "JobSpot"
                )),
            "Unsupported behavior on {}: use a stock scene without scripts, plugins or competing strands",
            a.name
        );
        ensure!(
            a.components.terrain().is_some()
                || matches!(
                    a.components.visual(),
                    Some(
                        Visual::Cuboid { .. }
                            | Visual::Plane { .. }
                            | Visual::Capsule { .. }
                            | Visual::Sphere { .. }
                            | Visual::Rect { .. }
                            | Visual::Circle { .. }
                    )
                ),
            "Unsupported asset on {}: choose primitive actors",
            a.name
        );
        ensure!(
            a.components.job_spot().is_none() || ids[1..].contains(&a.id),
            "Other jobs in this scene: choose a layout with only the two bound jobs"
        );
        if d.binding.is_none() && ids[1..].contains(&a.id) {
            ensure!(
                marker(a),
                "Station {} moves on service: choose a marker without physics or behavior",
                a.name
            )
        }
    }
    ensure!(
        !p.globals.iter().any(|g| g.name.starts_with("Service ")),
        "Variable conflict: rename project variables starting with Service"
    );
    ensure!(
        ids.iter().all(|id| !id.contains('|')),
        "Invalid identifier: choose stock actor IDs"
    );
    let mut doc = Project::starter("Practice", s.world.mode);
    doc.actors = s.actors.clone();
    doc.world.navigation = s.world.navigation.clone();
    doc.world.fixed_rate = s.world.fixed_rate;
    doc.world.gravity = s.world.gravity;
    doc.physics = p.physics.clone();
    Ok(doc)
}

fn lower(
    doc: &mut Project,
    ids: &[String; 3],
    d: &Draft,
    rows: [Choice; 2],
    inspect: bool,
) -> Result<()> {
    if d.binding.is_some() {
        return routines::lower(doc, &ids[0], d, rows, inspect);
    }
    let rate = 60.;
    let scale = if doc.world.mode.is_3d() { 1. } else { 60. };
    let shift = scale * if d.raise { 1. } else { -1. };
    let limit = f64::from(d.budget) / rate;
    let before = || op(Op::Lt, vec![clock(), num(limit - 2. / rate)]);
    let mut steps = vec![
        K::WhenStarted,
        set(
            "Service input",
            op(Op::from_name("MyPosition"), vec![txt(axis(d.axis))]),
        ),
        set("Service choice", txt(d.fallback.key())),
        set("Service arrival", txt("none")),
        set("Service ticket", txt("")),
        set("Service finish", txt("none")),
        set("Service A", position(&ids[1])),
        set("Service B", position(&ids[2])),
    ];
    for (test, c) in [(Op::Lt, rows[0]), (Op::Gt, rows[1])] {
        steps.push(when(
            op(test, vec![var("Service input"), num(0.)]),
            vec![set("Service choice", txt(c.key()))],
        ));
    }
    let mut valid = vec![];
    let mut keys = std::collections::HashSet::new();
    for (i, side) in [(1, Left), (2, Right)] {
        let id = &ids[i];
        let station = doc.actor_mut(id).unwrap();
        let mut spot = station
            .components
            .job_spot()
            .cloned()
            .unwrap_or_else(|| JobSpotSpec {
                job: format!("service-{id}"),
                ..Default::default()
            });
        let key = spot.key(&station.name);
        ensure!(
            !key.is_empty() && keys.insert(key.clone()),
            "Repeated job: give each station its own job key"
        );
        if spot.finished.is_empty() {
            spot.finished = format!("Received {id}");
        }
        let msg = spot.finished.clone();
        station
            .components
            .insert(ActorComponent::JobSpot { job_spot: spot });
        strand(
            station,
            0,
            vec![
                K::WhenMessage { name: msg },
                when(
                    and(vec![
                        eq(
                            reporter("job_worker", &["who last finished", id]),
                            txt(&ids[0]),
                        ),
                        op(Op::Lt, vec![clock(), num(limit)]),
                    ]),
                    vec![K::ChangePosition {
                        axis: Axis::Y,
                        by: num(shift),
                    }],
                ),
            ],
        );
        let chosen = eq(var("Service choice"), txt(side.key()));
        steps.push(when(
            chosen.clone(),
            vec![
                verb("claim_job", vec![txt(&key), num(0.), num(0.)]),
                set("Service ticket", reporter("my_claim", &[])),
                when(
                    and(vec![
                        owns(),
                        eq(reporter("job_spot", &["myself"]), txt(id)),
                        before(),
                    ]),
                    vec![
                        verb(
                            "approach",
                            vec![
                                txt(id),
                                num(f64::from(d.speeds[i - 1]) * scale),
                                num(0.8 * scale),
                                op(Op::Sub, vec![num(limit), clock()]),
                            ],
                        ),
                        set("Service arrival", reporter("approach_result", &[])),
                        when(
                            and(vec![owns(), reporter("arrived_at", &[id]), before()]),
                            vec![
                                verb("finish_job", vec![var("Service ticket")]),
                                when(
                                    reporter("job_finished", &[]),
                                    vec![set("Service finish", txt("accepted"))],
                                ),
                            ],
                        ),
                    ],
                ),
                when(owns(), vec![verb("release_job", vec![txt("myself")])]),
            ],
        ));
        let start = if i == 1 { "Service A" } else { "Service B" };
        valid.push(and(vec![
            chosen,
            eq(position(id), op(Op::Add, vec![var(start), num(shift)])),
            eq(
                position(&ids[3 - i]),
                var(if i == 1 { "Service B" } else { "Service A" }),
            ),
            eq(reporter("my_claim", &[]), txt("")),
        ]));
    }
    steps.extend([
        K::Wait {
            duration: num(0.08),
        },
        set("Service done", txt("yes")),
    ]);
    let worker = doc.actor_mut(&ids[0]).unwrap();
    strand(worker, 0, steps);
    let mut test = vec![
        K::WhenTestRuns { name: CHECK.into() },
        K::WaitUntil {
            condition: eq(var("Service done"), txt("yes")),
        },
    ];
    if inspect {
        let mut fields = vec![txt("service")];
        for name in [
            "Service choice",
            "Service ticket",
            "Service arrival",
            "Service finish",
            "Service A",
            "Service B",
            "Service input",
        ] {
            fields.extend([txt("|"), var(name)]);
        }
        fields.extend([
            txt("|"),
            position(&ids[1]),
            txt("|"),
            position(&ids[2]),
            txt("|"),
            reporter("my_claim", &[]),
        ]);
        test.push(verb("fail_test", vec![op(Op::Join, fields)]));
    } else {
        test.push(verb(
            "expect",
            vec![
                and(vec![
                    eq(var("Service arrival"), txt("arrived")),
                    eq(var("Service finish"), txt("accepted")),
                    op(Op::Or, valid),
                ]),
                txt("Station did not move: check the route and budget"),
            ],
        ));
        test.push(verb("pass_test", vec![]));
    }
    strand(worker, 1800, test);
    Ok(())
}

pub fn changes(p: &Project, d: &Draft, rows: [Choice; 2]) -> Result<Vec<Actor>> {
    let mut doc = project(p, p.active_scene(), d)?;
    lower(&mut doc, &d.ids, d, rows, false)?;
    if d.binding.is_some() {
        return Ok(vec![doc.actor(&d.ids[0]).unwrap().clone()]);
    }
    Ok(d.ids
        .iter()
        .map(|id| doc.actor(id).unwrap().clone())
        .collect())
}

fn run(
    dir: &Path,
    doc: Project,
    check: &str,
    worker: &str,
    pause: bool,
    ctl: &Control,
    progress: &Progress,
) -> Result<String> {
    let child_home = tempfile::tempdir_in(dir)?;
    let dir = child_home.path();
    let path = dir.join("scene.pack");
    GamePack::new(doc)
        .write(&path)
        .map_err(anyhow::Error::msg)?;
    let player = std::env::current_exe()?
        .with_file_name(format!("blockloom-runtime{}", std::env::consts::EXE_SUFFIX));
    let output = dir.join("test.out");
    let mut cmd = Command::new(player);
    if pause {
        cmd.args(["--pause-on-claim", worker]);
    }
    let mut child = cmd
        .current_dir(dir)
        .arg("--test")
        .arg(path)
        .args(["--name", check, "--ticks", "480"])
        .env("HOME", dir)
        .env("APPDATA", dir)
        .env("LOCALAPPDATA", dir)
        .env("XDG_CACHE_HOME", dir)
        .env("BLOCKLOOM_DATA_DIR", dir)
        .env("XDG_DATA_HOME", dir)
        .env("XDG_CONFIG_HOME", dir)
        .stdout(fs::File::create(&output)?)
        .stdin(Stdio::piped())
        .stderr(fs::File::create(dir.join("error"))?)
        .spawn()
        .context("No player: build the native runtime beside Studio")?;
    let started = Instant::now();
    let mut held = false;
    loop {
        if ctl.stop.load(Ordering::Acquire)
            || started.elapsed() > Duration::from_secs(if pause { 120 } else { 20 })
        {
            let _ = child.kill();
            let _ = child.wait();
            anyhow::bail!("Practice stopped. Disposable world retired.")
        }
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {}
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(e.into());
            }
        }
        if pause
            && !held
            && let Ok(s) = fs::read_to_string(&output)
            && let Ok(v) = serde_json::from_str::<serde_json::Value>(&s)
            && let Some(ticket) = v["claim"].as_str()
        {
            held = true;
            progress(format!(
                "Holding {ticket} at tick {}. Continue or cancel.",
                v["tick"]
            ));
        }
        if held
            && ctl.resume.swap(false, Ordering::AcqRel)
            && let Some(mut stdin) = child.stdin.take()
        {
            let _ = writeln!(stdin, "continue");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let text = fs::read_to_string(output)?;
    let result = text
        .lines()
        .filter_map(|s| serde_json::from_str::<serde_json::Value>(s).ok())
        .find(|v| v["name"] == check)
        .with_context(|| {
            format!(
                "Player failed: check the native build. {}",
                fs::read_to_string(dir.join("error"))
                    .unwrap_or_default()
                    .chars()
                    .take(300)
                    .collect::<String>()
            )
        })?;
    Ok(result.to_string())
}

fn attempt(
    dir: &Path,
    p: &Project,
    s: &Scene,
    d: &Draft,
    rows: [Choice; 2],
    pause: bool,
    ctl: &Control,
    progress: &Progress,
) -> Result<Evidence> {
    ensure!(!ctl.stop.load(Ordering::Acquire), "Practice cancelled");
    let ids = bind(p, s, d)?;
    let mut doc = project(p, s, d)?;
    lower(&mut doc, &ids, d, rows, true)?;
    let check = if d.binding.is_some() {
        routines::TEST
    } else {
        CHECK
    };
    let result = run(dir, doc, check, &ids[0], pause, ctl, progress)?;
    let v: serde_json::Value = serde_json::from_str(&result)?;
    let reason = v["reason"].as_str().unwrap_or_default();
    let f: Vec<_> = reason.split('|').collect();
    if d.binding.is_some() {
        return routines::evaluate(
            s,
            &ids[0],
            d,
            rows,
            &f,
            v["ticks"].as_u64().context("Missing test clock")?,
        );
    }
    ensure!(
        f.len() == 11 && f[0] == "service" && f[10].is_empty(),
        "Incomplete or unreleased attempt: {reason}"
    );
    let observed: f64 = f[7].parse()?;
    let expected = if observed < 0. {
        rows[0]
    } else if observed > 0. {
        rows[1]
    } else {
        d.fallback
    };
    let before = [f[5].parse::<f64>()?, f[6].parse()?];
    let after = [f[8].parse::<f64>()?, f[9].parse()?];
    let mut goal = before;
    let step = if s.world.mode.is_3d() { 1. } else { 60. };
    let index = usize::from(expected == Right);
    goal[index] += if d.raise { step } else { -step };
    let won = expected != Wait
        && f[2].starts_with(&format!("{}#", ids[index + 1]))
        && f[3] == "arrived"
        && f[4] == "accepted"
        && (goal[index] - after[index]).abs() < 0.0001
        && before[1 - index] == after[1 - index];
    ensure!(
        observed.is_finite()
            && expected.key() == f[1]
            && (won || before == after && f[4] == "none"),
        "Unexpected service effect: reject this review"
    );
    Ok(Evidence {
        routine: None,
        choice: f[1].into(),
        claim: f[2].into(),
        arrival: f[3].into(),
        board: f[4].into(),
        before,
        after,
        ticks: v["ticks"].as_u64().context("Missing test clock")?,
        observed,
        won,
    })
}

#[derive(Debug)]
struct Family {
    topology: Vec<String>,
    body: String,
    goal: i64,
    lineage: Vec<String>,
}

// Ignore world origin, names, paint, orientation and marker ordering.
fn geometry(scene: &Scene, ids: &[String; 3]) -> Result<Family> {
    let shape = |a: &Actor| -> Result<String> {
        if let Some(t) = a.components.terrain() {
            let mut size = t.size;
            size.sort_by(f32::total_cmp);
            return Ok(format!("terrain {size:?}"));
        }
        let mut v = serde_json::to_value(a.components.visual())?;
        v.as_object_mut().context("Missing visual")?.remove("color");
        if let Some(size) = v["size"].as_array_mut() {
            size.sort_by_key(|x| x.to_string());
        }
        Ok(format!("{} {}", a.components.placement().scale, v))
    };
    let worker = scene.actor(&ids[0]).unwrap();
    let body = if let Some(c) = worker.components.character_controller() {
        format!(
            "{} {} {}",
            worker.components.placement().scale,
            c.radius,
            c.height
        )
    } else {
        shape(worker)?
    };
    let mut topology = vec![];
    for a in &scene.actors {
        if a.components.terrain().is_some()
            || (a.components.get("Body").is_some() && !ids.contains(&a.id))
        {
            topology.push(shape(a)?)
        }
    }
    topology.sort();
    let [a, b] = [1, 2].map(|i| {
        scene
            .actor(&ids[i])
            .unwrap()
            .components
            .placement()
            .position
    });
    let distance = a
        .into_iter()
        .zip(b)
        .map(|(x, y)| (x - y).powi(2))
        .sum::<f32>()
        .sqrt();
    let mut lineage = scene
        .actors
        .iter()
        .map(|a| a.id.clone())
        .collect::<Vec<_>>();
    lineage.push(scene.id.clone());
    Ok(Family {
        topology,
        body,
        goal: (distance * 100.).round() as i64,
        lineage,
    })
}

fn distinct(a: &Family, b: &Family) -> bool {
    a.topology != b.topology
        && a.body != b.body
        && a.goal != b.goal
        && !a.lineage.iter().any(|id| b.lineage.contains(id))
}

pub fn compare(p: &Project, d: &Draft, ctl: Arc<Control>, progress: Progress) -> Result<Report> {
    ensure!(
        d.roles.len() == p.scenes.len()
            && p.scenes
                .iter()
                .zip(&d.roles)
                .any(|(s, r)| s.id == p.active_scene && *r == Role::Check)
            && (60..=300).contains(&d.budget)
            && d.speeds.iter().all(|speed| (1..=8).contains(speed))
            && (p.world.mode.is_3d() || d.axis != Axis::Z),
        "Invalid saved choices: start a new comparison with the current scene"
    );
    if let Some(b) = &d.binding {
        ensure!(
            b.approved && !d.pause,
            "Review the allowed actions before comparing"
        );
        routines::preview(p, d)?;
    }
    let dir = tempfile::Builder::new()
        .prefix("blockloom-practice-")
        .tempdir()?;
    let result = (|| {
        let mut plans = Vec::new();
        for (i, s) in p
            .scenes
            .iter()
            .enumerate()
            .filter(|(i, _)| d.roles[*i] != Role::Skip)
        {
            project(p, s, d)?;
            let geo = geometry(s, &bind(p, s, d)?)?;
            for (prior, other) in &plans {
                ensure!(
                    d.roles[*prior] == d.roles[i] || distinct(other, &geo),
                    "Overlapping layouts: separate practice geometry, worker body and goals"
                )
            }
            plans.push((i, geo));
        }
        ensure!(plans.len() <= 16, "Too many scenes: select up to 16");
        let mut examples = vec![];
        let mut practice = vec![];
        let mut pause = d.pause;
        for &(i, _) in &plans {
            if d.roles[i] != Role::Practice {
                continue;
            }
            progress(format!("Practising in {}", p.scenes[i].name));
            let mut traces = vec![];
            for c in [Left, Right] {
                let t = attempt(
                    dir.path(),
                    p,
                    &p.scenes[i],
                    d,
                    [c; 2],
                    pause,
                    &ctl,
                    &progress,
                )?;
                pause = false;
                examples.push((
                    (t.observed != 0.).then_some(usize::from(t.observed > 0.)),
                    c,
                    t.won,
                ));
                traces.push(t);
            }
            practice.push(Pair { scene: i, traces });
        }
        let fit = (!examples.is_empty()).then(|| skill::fit(examples, d.fallback));
        let mut pairs = vec![];
        for (i, _) in plans {
            if d.roles[i] != Role::Check {
                continue;
            }
            let s = &p.scenes[i];
            let mut traces = vec![];
            for (j, rows) in arms(d, fit).into_iter().enumerate() {
                progress(format!("Checking {} / {}", s.name, ARMS[j]));
                traces.push(attempt(dir.path(), p, s, d, rows, pause, &ctl, &progress)?);
                pause = false;
            }
            pairs.push(Pair { scene: i, traces })
        }
        let veto = fit
            .and_then(|_| {
                skill::veto(pairs.iter().map(|pair| {
                    let t = &pair.traces;
                    ([t[0].won, t[1].won, t[2].won, t[3].won], t[4].won)
                }))
            })
            .map(str::to_string);
        Ok(Report {
            practice,
            pairs,
            fit,
            veto,
        })
    })();
    dir.close()
        .context("Cannot retire practice files: check temporary folder access")?;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn signal() -> (Project, Draft) {
        let p = blockloom_core::project::read_project_dir(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/skills/signal"),
        )
        .unwrap();
        let d = Draft::new(&p, &p.actors[0].id);
        (p, d)
    }

    #[test]
    fn projection_keeps_authored_jobs_and_terrain_without_editing_source() {
        let (p, d) = signal();
        let copy = project(&p, p.active_scene(), &d).unwrap();
        assert!(copy.actors[3].components.terrain().unwrap().collision);
        let out = changes(&p, &d, [Right, Left]).unwrap();
        assert!(out[0].graph.strands.len() == 2 && p.actors[0].graph.strands.is_empty());
        for i in [1, 2] {
            assert_eq!(
                p.actors[i].components.job_spot(),
                out[i].components.job_spot()
            );
            assert_eq!(out[i].graph.strands.len(), 1);
        }
    }

    #[test]
    fn cosmetic_relayout_and_reused_ids_are_not_independent() {
        let (p, d) = signal();
        let a = geometry(p.active_scene(), &d.ids).unwrap();
        let mut copy = p.active_scene().clone();
        copy.actors.reverse();
        for actor in &mut copy.actors {
            actor.name.push_str(" copy");
        }
        let mut b = geometry(&copy, &d.ids).unwrap();
        b.lineage.clear();
        assert!(!distinct(&a, &b));
        let pass = &p.scenes[1];
        let mut second = geometry(pass, &bind(&p, pass, &d).unwrap()).unwrap();
        assert!(distinct(&a, &second));
        second.lineage.push(a.lineage[0].clone());
        assert!(!distinct(&a, &second));
    }

    #[test]
    fn checkpoint_rooms_cannot_enter_skill_practice() {
        let (mut p, d) = signal();
        p.checkpoint = Some(Default::default());
        assert!(project(&p, p.active_scene(), &d).is_err());
    }

    #[test]
    fn refuse_voxel_viewer_before_starting_a_player() {
        let (mut p, d) = signal();
        p.actors[0].components.insert(ActorComponent::Plugin {
            record: blockloom_plugin_api::record::PluginRecord::new(
                "com.blockworked.voxel",
                "viewer",
                1,
                serde_json::json!({}),
            ),
        });
        let error = project(&p, p.active_scene(), &d).err().unwrap().to_string();
        assert!(error.contains("com.blockworked.voxel/viewer"), "{error}");
    }

    #[test]
    fn cheaper_tie_and_each_local_loss_block_adoption() {
        assert!(skill::veto([([true, false], true), ([false, true], false)]).is_some());
        assert!(skill::veto([([true, false], true), ([false, false], false)]).is_some());
        assert!(skill::veto([([true, false], true), ([false, true], true)]).is_none());
        assert_eq!(
            skill::fit::<2>(
                [
                    (Some(0), Left, true),
                    (Some(0), Right, true),
                    (None, Right, true)
                ],
                Wait
            ),
            [Wait, Wait]
        );
    }
}
