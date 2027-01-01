//! Authoring-only, single-scene contracts. The player consumes ordinary actors.
use crate::{project::Project, scene::Mode};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

mod game;
mod geometry;
mod kit;
mod progress;
#[cfg(test)]
mod qualification;
mod search;
mod terrain;
pub use terrain::Site;

pub const SIZE: f32 = 320.;
pub const WALL: f32 = 12.;
pub const OPENING: f32 = 112.;
// The mesh rounds corners with straight chords. Leave space beyond the 18 px controller and skin.
const WALKER_RADIUS: f32 = 20.;
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spec {
    pub version: u32,
    pub id: String,
    pub revision: u64,
    pub seed: u32,
    pub rooms: Vec<Room>,
    pub links: Vec<Link>,
    pub start: String,
    pub exit: String,
    pub pickups: Vec<String>,
    pub required: u8,
    pub protected: Vec<String>,
    pub optional: Vec<String>,
    pub budget: u32,
    #[serde(default)]
    pub arrange: bool,
    pub intent: Option<Intent>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Room {
    pub id: String,
    pub cell: [i32; 2],
    pub pinned: bool,
    pub style: Style,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, PartialOrd, Ord)]
#[serde(deny_unknown_fields)]
pub struct Link {
    pub a: String,
    pub b: String,
    pub gate: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Intent {
    pub keyboard: bool,
    pub text_cues: bool,
    pub max_actors: u32,
    pub max_steps: u32,
    pub prefer: Style,
    pub weight: u16,
    pub prefer_short: u16,
    #[serde(default)]
    pub shortcuts: Vec<Link>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub site: Option<Site>,
    pub questions: Vec<String>,
    pub target: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Issue {
    pub status: Status,
    pub subject: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Change {
    pub actor: String,
    pub prior: crate::resources::ResourceRef,
    pub next: crate::resources::ResourceRef,
    pub override_kept: bool,
    pub before: String,
    pub after: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Visit {
    pub room: String,
    pub through_gate: bool,
    pub collected: bool,
    pub flowers: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Traversal {
    /// World-space bounds in pixels, keyed by the measured actor role.
    pub solids: BTreeMap<String, [i32; 4]>,
    pub links: Vec<Link>,
    pub reserved_radius: u32,
    pub opening: u32,
    /// Directed mesh routes around corners, counted for each checked gate state.
    pub turns: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Movement {
    pub actor: String,
    pub from: [f32; 2],
    pub to: [f32; 2],
    pub resized: Option<[[f32; 2]; 2]>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequirementChange {
    pub from: u8,
    pub to: u8,
    pub old_goal: String,
    pub new_goal: String,
    /// Actor name to the original condition's block ID.
    pub blocks: BTreeMap<String, String>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccessChecks {
    /// Normalized native movement from each required key, including H at rest.
    pub keyboard: BTreeMap<String, [i8; 2]>,
    /// Initial content of the required status and instruction labels.
    pub text_cues: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Report {
    pub verifier: String,
    pub request_digest: String,
    pub plan_digest: String,
    pub witness: Vec<Visit>,
    pub traversal: Traversal,
    pub previous_traversal: Option<Traversal>,
    pub previous_route: Option<Vec<String>>,
    pub required_access: AccessChecks,
    pub directions: BTreeMap<String, String>,
    pub replaced_directions: BTreeMap<String, String>,
    pub levels: BTreeMap<String, u8>,
    pub digest: String,
    /// Only the candidate preview has evidence of a completed search.
    pub optimal: Option<bool>,
    pub decisions: u32,
    pub route: Vec<String>,
    pub reachable_before_unlock: Vec<String>,
    pub states: usize,
    pub score: i64,
    pub added: Vec<String>,
    pub changed: Vec<String>,
    pub edits: Vec<Change>,
    pub requirement: Option<RequirementChange>,
    pub moved: Vec<Movement>,
    pub retired: Ids,
    pub retained: Vec<String>,
    pub spec: Spec,
    pub actors: usize,
    pub actor_ids: Ids,
    pub scope: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Style {
    Garden,
    Stone,
    Either,
}

impl Default for Intent {
    fn default() -> Self {
        Self {
            keyboard: true,
            text_cues: true,
            max_actors: 512,
            max_steps: 64,
            prefer: Style::Either,
            weight: 1,
            prefer_short: 1,
            shortcuts: vec![],
            site: None,
            questions: vec![],
            target: "native".into(),
        }
    }
}

impl Spec {
    /// The hand-built two-gate example is also a shell-ready authoring contract.
    pub fn district() -> Self {
        serde_json::from_str(include_str!("layout/district.json")).expect("built-in district")
    }
}

impl Default for Spec {
    fn default() -> Self {
        let room = |id: &str, cell, pinned, style| Room {
            id: id.into(),
            cell,
            pinned,
            style,
        };
        let passage = |b: &str, gate| Link {
            a: "entry".into(),
            b: b.into(),
            gate,
        };
        Self {
            version: 1,
            id: "garden".into(),
            revision: 1,
            seed: 1,
            rooms: vec![
                room("entry", [0, 0], true, Style::Garden),
                room("orchard", [0, 1], false, Style::Either),
                room("bell", [1, 0], true, Style::Stone),
                room("gallery", [-1, 0], false, Style::Either),
            ],
            links: vec![
                passage("orchard", false),
                passage("bell", true),
                passage("gallery", false),
            ],
            start: "entry".into(),
            exit: "bell".into(),
            pickups: vec!["orchard".into()],
            required: 1,
            protected: vec!["bell".into()],
            optional: vec!["gallery".into()],
            budget: 10_000,
            arrange: false,
            intent: Some(Intent::default()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Invalid,
    Unknown,
    Impossible,
}

impl Issue {
    pub fn invalid(subject: impl ToString, message: impl ToString) -> Self {
        Self {
            status: Status::Invalid,
            subject: subject.to_string(),
            message: message.to_string(),
        }
    }
    pub fn unknown(subject: impl ToString, message: impl ToString) -> Self {
        Self {
            status: Status::Unknown,
            ..Self::invalid(subject, message)
        }
    }
    fn impossible(subject: impl ToString, message: impl ToString) -> Self {
        Self {
            status: Status::Impossible,
            ..Self::invalid(subject, message)
        }
    }
}
impl std::fmt::Display for Issue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?} ({}): {}", self.status, self.subject, self.message)
    }
}
impl std::error::Error for Issue {}

type Ids = BTreeMap<String, String>;
type Files = BTreeMap<String, Vec<u8>>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub spec: Spec,
    pub resolved: Spec,
    pub ids: Ids,
    pub scene: String,
    pub sources: BTreeMap<String, crate::resources::ResourceRef>,
    decisions: u32,
}

#[derive(Debug, Clone)]
pub struct Candidate {
    pub project: Project,
    pub record: Record,
    pub files: Files,
    pub report: Report,
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn valid_id(s: &str) -> bool {
    (1..=48).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn canonical(spec: &Spec) -> Result<Spec, Issue> {
    if spec.version != 1 || !valid_id(&spec.id) || spec.revision == 0 {
        return Err(Issue::invalid(
            "Layout",
            "Use version 1, a short stable ID and a positive revision",
        ));
    }
    if !(2..=24).contains(&spec.rooms.len())
        || spec.links.len() > 48
        || spec.pickups.len() > 8
        || spec.protected.len() > 24
        || spec.optional.len() > 24
        || spec.budget > 100_000
    {
        return Err(Issue::invalid(
            "Limits",
            "Use 2 to 24 rooms, at most 48 links, 8 flowers and 100000 decisions",
        ));
    }
    if let Some(i) = &spec.intent {
        if i.shortcuts.len() > 6 || i.shortcuts.len() + spec.links.len() > 48 {
            return Err(Issue::invalid(
                "Passages",
                "Choose up to six optional shortcuts and 48 links in total",
            ));
        }
        if i.questions.len() > 16
            || i.questions.iter().any(|q| q.len() > 512)
            || i.target.len() > 64
        {
            return Err(Issue::invalid(
                "Intent",
                "Use a short target and at most 16 questions of 512 bytes each",
            ));
        }
    }
    let mut names = BTreeSet::new();
    let mut fixed = BTreeSet::new();
    for r in &spec.rooms {
        if !valid_id(&r.id) || !names.insert(&r.id) {
            return Err(Issue::invalid(
                &r.id,
                "Give every room a unique ID with 1 to 48 letters, digits, underscores or hyphens",
            ));
        }
        if r.cell.iter().any(|v| !(-32..=32).contains(v)) {
            return Err(Issue::invalid(
                &r.id,
                "Place this room within 32 cells of the origin",
            ));
        }
        if (!spec.arrange || r.pinned) && !fixed.insert(r.cell) {
            return Err(Issue::invalid(
                &r.id,
                "Overlapping rooms: move one to an empty cell",
            ));
        }
    }
    if spec.start == spec.exit || !names.contains(&spec.start) || !names.contains(&spec.exit) {
        return Err(Issue::invalid(
            "Route",
            "Choose distinct existing rooms for the start and bell",
        ));
    }
    for (role, list) in [
        ("Pickups", &spec.pickups),
        ("Optional", &spec.optional),
        ("Protected", &spec.protected),
    ] {
        let mut seen = BTreeSet::new();
        for id in list {
            if !names.contains(id) || !seen.insert(id) {
                return Err(Issue::invalid(
                    role,
                    format!("Check room {id}: use an existing ID only once"),
                ));
            }
        }
    }
    if spec.pickups.contains(&spec.start) || spec.pickups.contains(&spec.exit) {
        return Err(Issue::invalid(
            "Flowers",
            "Move flowers away from the player spawn and bell",
        ));
    }
    if usize::from(spec.required) > spec.pickups.len() {
        return Err(Issue::impossible(
            "Flowers",
            if spec.pickups.len() == 1 {
                "Only 1 flower exists: add flowers or lower the required count".into()
            } else {
                format!(
                    "Only {} flowers exist: add flowers or lower the required count",
                    spec.pickups.len()
                )
            },
        ));
    }
    if spec.required == 0 && (!spec.protected.is_empty() || spec.links.iter().any(|l| l.gate)) {
        return Err(Issue::invalid(
            "Gate",
            "Choose a positive flower threshold or remove gates and protected districts",
        ));
    }
    let mut out = spec.clone();
    out.rooms.sort_by(|a, b| a.id.cmp(&b.id));
    out.pickups.sort();
    out.protected.sort();
    out.optional.sort();
    let mut pairs = BTreeSet::new();
    for edge in out
        .links
        .iter_mut()
        .chain(out.intent.iter_mut().flat_map(|i| &mut i.shortcuts))
    {
        if edge.a == edge.b || !names.contains(&edge.a) || !names.contains(&edge.b) {
            return Err(Issue::invalid(
                "Passage",
                "Connect two distinct existing rooms",
            ));
        }
        if edge.a > edge.b {
            std::mem::swap(&mut edge.a, &mut edge.b);
        }
        if edge.gate && spec.required == 0 {
            return Err(Issue::invalid(
                "Gate",
                "Remove gates or set a positive flower threshold",
            ));
        }
        if !pairs.insert((edge.a.clone(), edge.b.clone())) {
            return Err(Issue::invalid(
                &edge.a,
                format!("Keep only one passage to {}", edge.b),
            ));
        }
    }
    out.links.sort();
    if let Some(i) = &mut out.intent {
        i.shortcuts.sort();
    }
    terrain::check(&out)?;
    Ok(out)
}

fn check_cells(spec: &Spec) -> Result<(), Issue> {
    let cells: BTreeMap<_, _> = spec.rooms.iter().map(|r| (&r.id, r.cell)).collect();
    for l in &spec.links {
        let [x, y] = cells[&l.a];
        let [u, v] = cells[&l.b];
        if (x - u).abs() + (y - v).abs() != 1 {
            return Err(Issue::invalid(
                &l.a,
                format!(
                    "Ports do not meet: put {} in a neighboring cell or arrange automatically",
                    l.b
                ),
            ));
        }
    }
    Ok(())
}

fn check_project(project: &Project) -> Result<(), Issue> {
    if project.simulation.is_some() {
        return Err(Issue::unknown(
            "Simulation",
            "This check cannot establish visibility with a simulation graph: keep editing the original or review a separate copy without the graph",
        ));
    }
    if project.scenes.len() != 1
        || project.scenes[0].id != project.default_scene
        || project.active_scene != project.default_scene
        || project.world.mode != Mode::TwoD
        || !project.plugin_resources.is_empty()
        || !project.systems.is_empty()
        || project.living != Default::default()
        || !project.planets.is_empty()
        || project.celestial.is_some()
        || project.multiplayer != Default::default()
        || project.workbench != Default::default()
        || !project.global_lists.is_empty()
        || !project.global_dicts.is_empty()
        || !project.icon.is_empty()
        || project.actors.len() > 1024
    {
        return Err(Issue::unknown(
            "Project",
            "Use a single local 2D scene with built-in shapes, no plugins or game systems and at most 1024 actors",
        ));
    }
    Ok(())
}

/// Rebuild evidence from the live scene and its exact on-disk prefab sources.
pub fn verify(project: &Project, dir: &Path, record: &Record) -> Result<Report, Issue> {
    inspect(project, dir, record, &Files::new())
}

fn inspect(project: &Project, dir: &Path, record: &Record, files: &Files) -> Result<Report, Issue> {
    check_project(project)?;
    let mut request = canonical(&record.spec)?;
    let request_bytes = serde_json::to_vec(&request).map_err(|e| Issue::unknown("Rules", e))?;
    let actual = canonical(&record.resolved)?;
    if actual.arrange
        || actual.rooms.len() != request.rooms.len()
        || record.scene != project.active_scene
        || record.decisions > request.budget
        || record.ids.len() > project.actors.len()
        || record.ids.values().any(|id| project.actor(id).is_none())
    {
        return Err(Issue::invalid(
            "Identity",
            "Restore the matching scene, actors and layout revision",
        ));
    }
    for (want, got) in request.rooms.iter_mut().zip(&actual.rooms) {
        if want.style == Style::Either {
            want.style = got.style;
        }
        if request.arrange && !want.pinned {
            want.cell = got.cell;
        }
        if got.style == Style::Either || want != got {
            return Err(Issue::invalid(
                &want.id,
                "Room placement or style conflicts with the request: review its pin",
            ));
        }
    }
    request.arrange = false;
    if let Some(intent) = &mut request.intent {
        for link in std::mem::take(&mut intent.shortcuts) {
            if actual.links.contains(&link) {
                request.links.push(link);
            }
        }
        request.links.sort();
    }
    if request != actual {
        return Err(Issue::invalid(
            "Contract",
            "The baked rules differ from the request: preview a new layout",
        ));
    }
    check_cells(&actual)?;
    let traversal = geometry::measure(&actual, project, &record.ids)?;
    let required_access = game::verify(&actual, project, &record.ids)?;
    kit::validate(project, dir, record, files)?;
    let levels = terrain::check(&actual)?;
    let proof = progress::check(&actual, &traversal.links)?;
    let score = assess(&actual, project.actors.len(), &proof)?;
    let verifier = "baked-2d-native-v1";
    let plan_bytes = serde_json::to_vec(&(verifier, &actual, &traversal, &proof.witness))
        .map_err(|e| Issue::unknown("Plan", e))?;
    let mut json = serde_json::to_value((verifier, record, project, &traversal))
        .map_err(|e| Issue::unknown("Snapshot", e))?;
    // Desktop builds can enable serde_json's preserve_order through other crates.
    json.sort_all_objects();
    let actor_ids: Ids = project
        .actors
        .iter()
        .map(|a| (a.name.clone(), a.id.clone()))
        .collect();
    if actor_ids.len() != project.actors.len() {
        return Err(Issue::invalid(
            "Actors",
            "Choose unique actor names so the preview identifies every edit",
        ));
    }
    let scope = concat!(
        "Static 2D walking, native keyboard and text cues. ",
        "Reversible paths with permanent unlocks. Play and export require separate checks."
    );
    Ok(Report {
        verifier: verifier.into(),
        request_digest: digest(&request_bytes),
        plan_digest: digest(&plan_bytes),
        witness: proof.witness,
        traversal,
        previous_traversal: None,
        previous_route: None,
        required_access,
        directions: actual
            .rooms
            .iter()
            .enumerate()
            .map(|(i, room)| (room.id.clone(), game::directions::sign(&actual, room, i)))
            .collect(),
        replaced_directions: BTreeMap::new(),
        levels,
        actor_ids,
        optimal: None,
        digest: digest(json.to_string().as_bytes()),
        decisions: record.decisions,
        route: proof.route,
        reachable_before_unlock: proof.reachable,
        states: proof.states,
        score,
        added: vec![],
        changed: vec![],
        edits: vec![],
        requirement: None,
        moved: vec![],
        retired: Ids::new(),
        retained: project.actors.iter().map(|a| a.name.clone()).collect(),
        spec: actual,
        actors: project.actors.len(),
        scope: scope.into(),
    })
}

fn assess(spec: &Spec, count: usize, proof: &progress::Proof) -> Result<i64, Issue> {
    let Some(intent) = &spec.intent else {
        return Ok(0);
    };
    if intent.max_actors == 0 || intent.max_actors > 1024 || intent.max_steps > 1024 {
        return Err(Issue::invalid(
            "Intent",
            "Use 1 to 1024 actors and at most 1024 crossings",
        ));
    }
    if count > intent.max_actors as usize {
        return Err(Issue::impossible(
            "Actor limit",
            format!("This kit needs {count} actors: increase the limit or remove rooms"),
        ));
    }
    if intent.target != "native" {
        return Err(Issue::unknown(
            "Target",
            "This profile has no evidence for that player: choose native keyboard or review another target manually",
        ));
    }
    if let Some(question) = intent.questions.first() {
        return Err(Issue::unknown(
            "Unresolved intent",
            format!("Clarify this rule before generating: {question}"),
        ));
    }
    let preferred = spec
        .rooms
        .iter()
        .filter(|r| r.style == intent.prefer)
        .count() as i64;
    Ok(preferred * i64::from(intent.weight)
        - (proof.route.len() as i64 - 1) * i64::from(intent.prefer_short))
}

fn prepare(
    project: &Project,
    dir: &Path,
    spec: &Spec,
    base: Option<&Record>,
) -> Result<(Spec, Option<Report>), Issue> {
    check_project(project)?;
    let mut request = canonical(spec)?;
    let mut before = None;
    if let Some(previous) = base {
        before = Some(verify(project, dir, previous)?);
        let prior = &previous.resolved;
        if request
            .intent
            .as_ref()
            .is_some_and(|i| !i.shortcuts.is_empty())
        {
            return Err(Issue::invalid(
                "Regeneration",
                "Keep all baked connections or arrange a fresh game",
            ));
        }
        if request.id != prior.id
            || prior.revision.checked_add(1) != Some(request.revision)
            || request.rooms.len() != prior.rooms.len()
            || request.links != prior.links
            || request.start != prior.start
            || request.exit != prior.exit
            || request.pickups != prior.pickups
        {
            return Err(Issue::invalid(
                "Regeneration",
                "Room or game roles changed: keep the current graph and next revision or start a new layout",
            ));
        }
        for (room, old) in request.rooms.iter_mut().zip(&prior.rooms) {
            if room.id != old.id || room.cell != old.cell {
                return Err(Issue::invalid(
                    &room.id,
                    "Keep the saved ID and starting cell: use Arrange unpinned rooms to move it",
                ));
            }
            if request.arrange && old.pinned && !room.pinned {
                return Err(Issue::invalid(
                    &room.id,
                    "This room is pinned: unpin it in a separate revision before rearranging",
                ));
            }
            if old.pinned || (room.pinned && room.style == Style::Either) {
                if room.style != Style::Either && room.style != old.style {
                    return Err(Issue::invalid(
                        &room.id,
                        "Pinned room: unpin it in a separate revision before changing its style",
                    ));
                }
                room.style = old.style;
            }
        }
    } else if !project.actors.is_empty() || !project.globals.is_empty() {
        return Err(Issue::invalid(
            "Project",
            "Start a fresh 2D layout or open a generated game with its layout record",
        ));
    }
    Ok((request, before))
}

/// Build a complete, disposable snapshot. No scene, history or asset writes.
pub fn preview(
    project: &Project,
    dir: &Path,
    spec: &Spec,
    base: Option<&Record>,
) -> Result<Candidate, Issue> {
    preview_cancellable(
        project,
        dir,
        spec,
        base,
        &std::sync::atomic::AtomicBool::new(false),
    )
}

pub fn preview_cancellable(
    project: &Project,
    dir: &Path,
    spec: &Spec,
    base: Option<&Record>,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<Candidate, Issue> {
    if cancel.load(std::sync::atomic::Ordering::Relaxed) {
        return Err(Issue::unknown(
            "Canceled",
            "Preview again to start a new search",
        ));
    }
    let (request, before) = prepare(project, dir, spec, base)?;
    let search::Plan {
        resolved,
        decisions,
        optimal,
    } = search::solve(
        request,
        base.map(|r| (&r.resolved, project.actors.len())),
        cancel,
    )?;
    let mut record = Record {
        spec: canonical(spec)?,
        resolved,
        scene: project.active_scene.clone(),
        decisions,
        sources: base.map(|r| r.sources.clone()).unwrap_or_default(),
        ids: base.map(|r| r.ids.clone()).unwrap_or_default(),
    };
    let mut files = Files::new();
    let mut next = project.clone();
    kit::place(&mut next, &mut record, &mut files, base)?;
    let mut requirement = None;
    if let Some(previous) = base {
        requirement = game::requirement::update(
            &mut next,
            &record.ids,
            &previous.resolved,
            &record.resolved,
        )?;
    } else {
        let actors = next.actors.len() + game::actor_count(&record.resolved);
        game::install(&record.resolved, &mut next, &mut record.ids)?;
        if next.actors.len() != actors {
            return Err(Issue::unknown(
                "Game",
                "Unexpected actor count: check the selected kit",
            ));
        }
        next.normalize();
    }
    let mut report = inspect(&next, dir, &record, &files)?;
    if cancel.load(std::sync::atomic::Ordering::Relaxed) {
        return Err(Issue::unknown(
            "Canceled",
            "Preview again to start a new search",
        ));
    }
    if let Some(saved) = base {
        kit::relocate::verify_ownership(project, saved, &next, &record)?;
        for (i, room) in saved.resolved.rooms.iter().enumerate() {
            let old = game::directions::sign(&saved.resolved, room, i);
            if report.directions.get(&room.id) != Some(&old) {
                report.replaced_directions.insert(room.id.clone(), old);
            }
        }
    }
    report.optimal = Some(optimal);
    report.requirement = requirement;
    if let Some(before) = before {
        report.previous_traversal = Some(before.traversal);
        report.previous_route = Some(before.route);
    }
    report.retained.clear();
    let gates: BTreeSet<_> = record
        .ids
        .iter()
        .filter(|(role, _)| role.starts_with("gate/"))
        .map(|(_, id)| id)
        .collect();
    for actor in &next.actors {
        match project.actor(&actor.id) {
            None => &mut report.added,
            Some(old) if crate::change::same_actor(old, actor) => &mut report.retained,
            Some(old) => {
                kit::relocate::delta(old, actor, &mut report, gates.contains(&actor.id))?;
                &mut report.changed
            }
        }
        .push(actor.name.clone());
    }
    kit::relocate::retired(project, &next, &mut report)?;
    Ok(Candidate {
        project: next,
        record,
        files,
        report,
    })
}
#[cfg(test)]
mod tests;
