//! Optional in-game Workbench core contracts.
//!
//! Covers project opt-in policy, per-seat input handoff fences, bounded brush
//! graph sessions, read-set-guarded multi-adapter brush plans with dual
//! visual/collision readiness, owner-brokered confirmation/undo, and data-only
//! world variation branches with non-stacking activation and exact rollback.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

/// Upper bounds for bounded player authoring.
pub const MAX_WORKBENCH_NODES: usize = 64;
pub const MAX_WORKBENCH_VISITS: usize = 4096;
pub const MAX_WORKBENCH_WRITES: usize = 1024;
pub const MAX_WORKBENCH_COLLISION_PAGES: usize = 8;

/// Which in-game Workbench tools a shipped build exposes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum WorkbenchMode {
    /// Sealed game: no Create shelf, shortcuts, registration, or write routes.
    #[default]
    Off,
    /// Fixed cosmetic material/tile/prop brush with preview, cancel and undo.
    FixedBrush,
    /// Fixed brush plus a bounded typed brush graph editor.
    GraphAndBrush,
}

/// Whether local world variations may be staged and activated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum WorkbenchPolicy {
    /// No local variation staging or activation.
    #[default]
    Off,
    /// Local undoable drafts and previews only; no branch activation.
    DraftOnly,
    /// World owner may review and activate one data-only variation branch.
    OwnerFork,
}

/// Project opt-in settings for the in-game Workbench. Defaults to completely
/// off so sealed builds carry zero Workbench behavior or endpoints.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WorkbenchSettings {
    pub mode: WorkbenchMode,
    pub policy: WorkbenchPolicy,
    /// Expose Encounter Zone authoring and shadow rehearsal inside Workbench.
    pub encounter_zones: bool,
    /// Approved cosmetic material names for VOXEL/prop paint adapters.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub approved_materials: Vec<String>,
    /// Approved 2D tile indices for non-VOXEL tilemap paint adapters.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub approved_tiles: Vec<i32>,
    /// Maximum target writes per brush stroke (1..=4096).
    pub max_writes_per_stroke: usize,
    /// Maximum candidate visits per brush plan (1..=4096).
    pub max_visits_per_stroke: usize,
    /// Maximum nodes in a player-edited brush graph (1..=64).
    pub max_graph_nodes: usize,
    /// Use an all-controls-neutral fence instead of per-control rearming.
    pub strict_input_fence: bool,
}

impl Default for WorkbenchSettings {
    fn default() -> Self {
        Self {
            mode: WorkbenchMode::Off,
            policy: WorkbenchPolicy::Off,
            encounter_zones: false,
            approved_materials: Vec::new(),
            approved_tiles: Vec::new(),
            max_writes_per_stroke: MAX_WORKBENCH_WRITES,
            max_visits_per_stroke: MAX_WORKBENCH_VISITS,
            max_graph_nodes: MAX_WORKBENCH_NODES,
            strict_input_fence: false,
        }
    }
}

impl WorkbenchSettings {
    pub fn is_default(&self) -> bool {
        self == &Self::default()
    }

    /// True when the project opts into any runtime Workbench surface.
    pub fn is_enabled(&self) -> bool {
        self.mode != WorkbenchMode::Off
    }

    /// True when Encounter Zone authoring is enabled inside Workbench.
    pub fn allows_encounter_authoring(&self) -> bool {
        self.is_enabled() && self.encounter_zones
    }

    pub fn validate(&self) -> Result<(), String> {
        if !(1..=MAX_WORKBENCH_VISITS).contains(&self.max_writes_per_stroke) {
            return Err(format!(
                "Workbench writes per stroke must be 1 to {MAX_WORKBENCH_VISITS}: adjust the limit in Project Settings"
            ));
        }
        if !(1..=MAX_WORKBENCH_VISITS).contains(&self.max_visits_per_stroke) {
            return Err(format!(
                "Workbench visits per stroke must be 1 to {MAX_WORKBENCH_VISITS}: adjust the limit in Project Settings"
            ));
        }
        if self.max_writes_per_stroke > self.max_visits_per_stroke {
            return Err(
                "Workbench writes per stroke exceeds visit budget: lower writes or raise visits"
                    .into(),
            );
        }
        if !(1..=MAX_WORKBENCH_NODES).contains(&self.max_graph_nodes) {
            return Err(format!(
                "Workbench graph node limit must be 1 to {MAX_WORKBENCH_NODES}: adjust the limit in Project Settings"
            ));
        }
        if self.approved_materials.iter().any(|m| m.trim().is_empty()) {
            return Err(
                "Approved Workbench material name is empty: remove blank entries from the palette"
                    .into(),
            );
        }
        if self.mode == WorkbenchMode::Off
            && (self.encounter_zones || self.policy != WorkbenchPolicy::Off)
        {
            return Err(
                "Workbench mode is Off while sub-features are enabled: turn on FixedBrush or GraphAndBrush first"
                    .into(),
            );
        }
        Ok(())
    }

    /// Sealed settings for a play-only export.
    pub fn sealed() -> Self {
        Self::default()
    }
}

impl<'de> Deserialize<'de> for WorkbenchSettings {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(default, deny_unknown_fields)]
        struct Fields {
            mode: WorkbenchMode,
            policy: WorkbenchPolicy,
            encounter_zones: bool,
            approved_materials: Vec<String>,
            approved_tiles: Vec<i32>,
            max_writes_per_stroke: usize,
            max_visits_per_stroke: usize,
            max_graph_nodes: usize,
            strict_input_fence: bool,
        }
        impl Default for Fields {
            fn default() -> Self {
                let d = WorkbenchSettings::default();
                Self {
                    mode: d.mode,
                    policy: d.policy,
                    encounter_zones: d.encounter_zones,
                    approved_materials: d.approved_materials,
                    approved_tiles: d.approved_tiles,
                    max_writes_per_stroke: d.max_writes_per_stroke,
                    max_visits_per_stroke: d.max_visits_per_stroke,
                    max_graph_nodes: d.max_graph_nodes,
                    strict_input_fence: d.strict_input_fence,
                }
            }
        }
        let f = Fields::deserialize(deserializer)?;
        let settings = Self {
            mode: f.mode,
            policy: f.policy,
            encounter_zones: f.encounter_zones,
            approved_materials: f.approved_materials,
            approved_tiles: f.approved_tiles,
            max_writes_per_stroke: f.max_writes_per_stroke,
            max_visits_per_stroke: f.max_visits_per_stroke,
            max_graph_nodes: f.max_graph_nodes,
            strict_input_fence: f.strict_input_fence,
        };
        settings.validate().map_err(serde::de::Error::custom)?;
        Ok(settings)
    }
}

fn sha256_hex(domain: &str, bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(domain.as_bytes());
    hasher.update([0u8]);
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

// ─── Per-seat input handoff and neutral fences ────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SeatPolicy {
    Release,
    Creative,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SeatMode {
    Play,
    Create,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SeatFocus {
    Play,
    Tools,
    Text,
    Viewport,
    Suspended,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModeCookie {
    pub generation: u64,
    pub region: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ControlKey {
    pub device: String,
    pub control: String,
}

impl ControlKey {
    pub fn new(device: impl Into<String>, control: impl Into<String>) -> Self {
        Self {
            device: device.into(),
            control: control.into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlPhase {
    Down,
    Up,
    Neutral,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputRouteResult {
    Routed(SeatFocus),
    Released,
    StaleDevice,
    StaleOwner,
    NoOwner,
    NeedsRelease,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveGesture {
    pub id: u64,
    pub generation: u64,
    pub region: String,
    pub key: ControlKey,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StagedDraft {
    pub id: u64,
    pub scope: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReceiptStatus {
    pub scope: String,
    pub label: String,
}

/// Exclusive per-seat input router enforcing neutral fences across Play,
/// Create tools, text input, viewport gestures and window suspend.
#[derive(Debug, Clone)]
pub struct SeatInputRouter {
    pub policy: SeatPolicy,
    pub grant: bool,
    pub strict_fence: bool,
    pub generation: u64,
    pub mode: SeatMode,
    pub focus: SeatFocus,
    pub region: Option<String>,
    pub pending_lock: bool,
    pub tick_count: u64,
    next_id: u64,
    devices: BTreeMap<String, u64>,
    down: BTreeMap<ControlKey, bool>,
    held: BTreeMap<ControlKey, SeatFocus>,
    press_intent: BTreeSet<ControlKey>,
    blocked: BTreeSet<ControlKey>,
    pub gesture: Option<ActiveGesture>,
    pub preview_scope: Option<String>,
    pub draft: Option<StagedDraft>,
    jobs: BTreeMap<u64, String>,
    pub status_log: Vec<ReceiptStatus>,
}

impl SeatInputRouter {
    pub fn new(policy: SeatPolicy, grant: bool, strict_fence: bool) -> Self {
        Self {
            policy,
            grant,
            strict_fence,
            generation: 1,
            mode: SeatMode::Play,
            focus: SeatFocus::Play,
            region: None,
            pending_lock: false,
            tick_count: 0,
            next_id: 0,
            devices: BTreeMap::new(),
            down: BTreeMap::new(),
            held: BTreeMap::new(),
            press_intent: BTreeSet::new(),
            blocked: BTreeSet::new(),
            gesture: None,
            preview_scope: None,
            draft: None,
            jobs: BTreeMap::new(),
            status_log: Vec::new(),
        }
    }

    pub fn exposed(&self) -> bool {
        self.policy == SeatPolicy::Creative && self.grant
    }

    pub fn cookie(&self) -> ModeCookie {
        ModeCookie {
            generation: self.generation,
            region: self.region.clone(),
        }
    }

    pub fn is_current(&self, cookie: &ModeCookie) -> bool {
        cookie.generation == self.generation && cookie.region == self.region
    }

    pub fn device_epoch(&self, device: &str) -> Option<u64> {
        self.devices.get(device).copied()
    }

    /// True while gameplay input must be neutralized for this seat.
    pub fn blocks_gameplay(&self) -> bool {
        self.mode == SeatMode::Create || self.focus != SeatFocus::Play
    }

    /// True if any control is still waiting to return to neutral.
    pub fn has_blocked_controls(&self) -> bool {
        !self.blocked.is_empty()
    }

    pub fn is_control_blocked(&self, device: &str, control: &str) -> bool {
        self.blocked.contains(&ControlKey::new(device, control))
    }

    fn handoff(&mut self, next: SeatFocus) {
        self.focus = next;
        self.generation += 1;
        self.pending_lock = false;
        self.held.clear();
        self.press_intent.clear();
        self.gesture = None;
        self.preview_scope = None;
        for (key, &is_down) in &self.down {
            if is_down {
                self.blocked.insert(key.clone());
            }
        }
    }

    pub fn enter_create(&mut self, region: impl Into<String>) -> bool {
        let region = region.into();
        if !self.exposed() || self.focus == SeatFocus::Suspended || region.trim().is_empty() {
            return false;
        }
        self.mode = SeatMode::Create;
        self.draft = None;
        self.region = Some(region);
        self.handoff(SeatFocus::Tools);
        true
    }

    pub fn move_focus(&mut self, next: SeatFocus) -> bool {
        if self.mode != SeatMode::Create
            || !self.exposed()
            || self.focus == SeatFocus::Suspended
            || !matches!(
                next,
                SeatFocus::Tools | SeatFocus::Text | SeatFocus::Viewport
            )
        {
            return false;
        }
        self.handoff(next);
        true
    }

    pub fn switch_region(&mut self, region: impl Into<String>) -> bool {
        let region = region.into();
        if self.mode != SeatMode::Create
            || !self.exposed()
            || self.focus == SeatFocus::Suspended
            || region.trim().is_empty()
        {
            return false;
        }
        self.draft = None;
        self.region = Some(region);
        self.handoff(SeatFocus::Tools);
        true
    }

    pub fn leave_create(&mut self) {
        self.mode = SeatMode::Play;
        self.draft = None;
        self.region = None;
        let next = if self.focus == SeatFocus::Suspended {
            SeatFocus::Suspended
        } else {
            SeatFocus::Play
        };
        self.handoff(next);
    }

    pub fn blur(&mut self) {
        self.draft = None;
        self.handoff(SeatFocus::Suspended);
    }

    pub fn regain_focus(&mut self) {
        let next = if self.mode == SeatMode::Create && self.exposed() {
            SeatFocus::Tools
        } else {
            self.mode = SeatMode::Play;
            self.region = None;
            SeatFocus::Play
        };
        self.handoff(next);
    }

    pub fn revoke(&mut self) {
        self.grant = false;
        self.leave_create();
    }

    pub fn connect_device(&mut self, device: impl Into<String>, initially_down: &[&str]) -> u64 {
        let device = device.into();
        if let Some(old_epoch) = self.devices.get(&device).copied() {
            self.disconnect_device(&device, old_epoch);
        }
        self.next_id += 1;
        let epoch = self.next_id;
        self.devices.insert(device.clone(), epoch);
        for control in initially_down {
            let key = ControlKey::new(&device, *control);
            self.down.insert(key.clone(), true);
            self.blocked.insert(key);
        }
        epoch
    }

    pub fn disconnect_device(&mut self, device: &str, epoch: u64) -> bool {
        if self.devices.get(device).copied() != Some(epoch) {
            return false;
        }
        self.devices.remove(device);
        self.down.retain(|k, _| k.device != device);
        self.held.retain(|k, _| k.device != device);
        self.press_intent.retain(|k| k.device != device);
        self.blocked.retain(|k| k.device != device);
        if self
            .gesture
            .as_ref()
            .is_some_and(|g| g.key.device == device)
        {
            self.gesture = None;
            self.preview_scope = None;
        }
        true
    }

    pub fn route_input(
        &mut self,
        device: &str,
        epoch: u64,
        control: &str,
        phase: ControlPhase,
        owner: SeatFocus,
        cookie: &ModeCookie,
    ) -> InputRouteResult {
        if self.devices.get(device).copied() != Some(epoch) {
            return InputRouteResult::StaleDevice;
        }
        if !self.is_current(cookie) {
            return InputRouteResult::StaleOwner;
        }
        let key = ControlKey::new(device, control);
        match phase {
            ControlPhase::Up | ControlPhase::Neutral => {
                self.down.insert(key.clone(), false);
                self.held.remove(&key);
                self.press_intent.remove(&key);
                self.blocked.remove(&key);
                InputRouteResult::Released
            }
            ControlPhase::Down => {
                let was_down = self.down.get(&key).copied().unwrap_or(false);
                self.down.insert(key.clone(), true);
                if self.focus == SeatFocus::Suspended || owner != self.focus {
                    self.blocked.insert(key);
                    return InputRouteResult::NoOwner;
                }
                let fence_active = if self.strict_fence {
                    !self.blocked.is_empty()
                } else {
                    self.blocked.contains(&key)
                };
                if was_down || fence_active {
                    self.blocked.insert(key);
                    return InputRouteResult::NeedsRelease;
                }
                self.held.insert(key.clone(), owner);
                self.press_intent.insert(key);
                InputRouteResult::Routed(owner)
            }
        }
    }

    pub fn start_gesture(
        &mut self,
        cookie: &ModeCookie,
        device: &str,
        epoch: u64,
        control: &str,
    ) -> Option<ActiveGesture> {
        if !self.is_current(cookie)
            || self.focus != SeatFocus::Viewport
            || !self.exposed()
            || self.gesture.is_some()
            || self.devices.get(device).copied() != Some(epoch)
        {
            return None;
        }
        let key = ControlKey::new(device, control);
        if self.held.get(&key).copied() != Some(SeatFocus::Viewport) {
            return None;
        }
        let region = self.region.clone()?;
        self.next_id += 1;
        let gesture = ActiveGesture {
            id: self.next_id,
            generation: self.generation,
            region,
            key,
        };
        self.gesture = Some(gesture.clone());
        Some(gesture)
    }

    pub fn cancel_gesture(&mut self) {
        self.gesture = None;
        self.preview_scope = None;
    }

    pub fn record_preview_result(&mut self, gesture_id: u64, scope: &str) -> bool {
        let Some(active) = &self.gesture else {
            return false;
        };
        if !self.exposed()
            || active.id != gesture_id
            || active.generation != self.generation
            || self.region.as_deref() != Some(scope)
            || active.region != scope
        {
            return false;
        }
        self.preview_scope = Some(scope.to_string());
        true
    }

    pub fn stage_draft(&mut self, gesture_id: u64, scope: &str) -> bool {
        let Some(active) = self.gesture.clone() else {
            return false;
        };
        let still_down = self.down.get(&active.key).copied().unwrap_or(false);
        if !self.exposed()
            || active.id != gesture_id
            || active.generation != self.generation
            || self.region.as_deref() != Some(scope)
            || active.region != scope
            || self.preview_scope.as_deref() != Some(scope)
            || still_down
        {
            return false;
        }
        self.draft = Some(StagedDraft {
            id: active.id,
            scope: scope.to_string(),
        });
        self.gesture = None;
        self.preview_scope = None;
        true
    }

    pub fn apply_draft(&mut self, scope: &str, device: &str, epoch: u64) -> Option<u64> {
        let draft = self.draft.as_ref()?;
        if !self.exposed()
            || self.focus != SeatFocus::Tools
            || draft.scope != scope
            || self.region.as_deref() != Some(scope)
            || self.devices.get(device).copied() != Some(epoch)
        {
            return None;
        }
        let apply_key = ControlKey::new(device, "apply");
        if !self.press_intent.remove(&apply_key) {
            return None;
        }
        let id = draft.id;
        self.draft = None;
        self.jobs.insert(id, scope.to_string());
        Some(id)
    }

    pub fn settle_receipt(&mut self, job_id: u64, scope: &str, accepted: bool) -> bool {
        if self.jobs.get(&job_id).map(String::as_str) != Some(scope) {
            return false;
        }
        self.jobs.remove(&job_id);
        self.status_log.push(ReceiptStatus {
            scope: scope.to_string(),
            label: if accepted {
                "applied to test copy".to_string()
            } else {
                "rejected by authority".to_string()
            },
        });
        true
    }

    pub fn lock_by_activation(&mut self, cookie: &ModeCookie, explicit: bool) -> bool {
        self.pending_lock = self.is_current(cookie) && explicit && self.focus == SeatFocus::Play;
        self.pending_lock
    }
}

// ─── Bounded typed brush graph authoring session ──────────────────

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum BrushGraphNode {
    /// Coordinate sample with optional offset: `x + (seed % 3) + offset`.
    Coord {
        #[serde(default)]
        offset: i32,
    },
    /// Clamps `input` to `[lo, hi]`.
    Clamp { input: String, lo: i32, hi: i32 },
    /// Keeps cells whose current material matches `allowed_existing`.
    MaterialMask {
        input: String,
        allowed_existing: Vec<String>,
    },
    /// Selects an approved material name for accepted cells.
    SelectMaterial { input: String, material: String },
}

/// Bounded brush graph document. `layout` is purely presentational and is
/// excluded from the canonical executable digest.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BrushGraph {
    pub bind: String,
    pub nodes: BTreeMap<String, BrushGraphNode>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub layout: BTreeMap<String, [f32; 2]>,
}

impl BrushGraph {
    /// Canonical executable JSON bytes (excludes presentational layout).
    pub fn canonical_executable_bytes(&self) -> Vec<u8> {
        #[derive(Serialize)]
        struct ExecView<'a> {
            bind: &'a str,
            nodes: &'a BTreeMap<String, BrushGraphNode>,
        }
        serde_json::to_vec(&ExecView {
            bind: &self.bind,
            nodes: &self.nodes,
        })
        .unwrap_or_default()
    }

    pub fn executable_digest(&self) -> String {
        sha256_hex(
            "blockloom.workbench.graph.v1",
            &self.canonical_executable_bytes(),
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GraphError {
    Budget,
    Cycle,
    UnknownNode(String),
    InvalidRange,
    UnsupportedMaterial(String),
    MissingOutput,
    Forbidden,
    CandidateMismatch,
    Stale,
    Interrupted,
}

impl std::fmt::Display for GraphError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Budget => write!(f, "Graph exceeds node budget: remove extra nodes"),
            Self::Cycle => write!(f, "Graph contains a cycle: disconnect the loop"),
            Self::UnknownNode(id) => write!(f, "Unknown node \"{id}\": wire to an existing node"),
            Self::InvalidRange => write!(f, "Invalid clamp range: ensure lo <= hi"),
            Self::UnsupportedMaterial(m) => {
                write!(
                    f,
                    "Material \"{m}\" is not approved: choose from the palette"
                )
            }
            Self::MissingOutput => write!(f, "Missing output node: bind a valid node id"),
            Self::Forbidden => write!(f, "Authoring forbidden: enable Workbench with owner grant"),
            Self::CandidateMismatch => {
                write!(
                    f,
                    "Candidate mismatch: run a fresh preview before publishing"
                )
            }
            Self::Stale => write!(f, "Draft is stale: re-preview against the current revision"),
            Self::Interrupted => write!(f, "Publish interrupted before swap: retry publish"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompiledBrushGraph {
    pub bind: String,
    pub digest: String,
    order: Vec<String>,
    nodes: BTreeMap<String, BrushGraphNode>,
}

impl CompiledBrushGraph {
    pub fn compile(
        graph: &BrushGraph,
        max_nodes: usize,
        approved_materials: &BTreeSet<String>,
    ) -> Result<Self, GraphError> {
        if graph.nodes.len() > max_nodes {
            return Err(GraphError::Budget);
        }
        if !graph.nodes.contains_key(&graph.bind) {
            return Err(GraphError::MissingOutput);
        }
        for node in graph.nodes.values() {
            match node {
                BrushGraphNode::Coord { .. } => {}
                BrushGraphNode::Clamp { input, lo, hi } => {
                    if lo > hi {
                        return Err(GraphError::InvalidRange);
                    }
                    if !graph.nodes.contains_key(input) {
                        return Err(GraphError::UnknownNode(input.clone()));
                    }
                }
                BrushGraphNode::MaterialMask { input, .. } => {
                    if !graph.nodes.contains_key(input) {
                        return Err(GraphError::UnknownNode(input.clone()));
                    }
                }
                BrushGraphNode::SelectMaterial { input, material } => {
                    if !graph.nodes.contains_key(input) {
                        return Err(GraphError::UnknownNode(input.clone()));
                    }
                    if !approved_materials.is_empty() && !approved_materials.contains(material) {
                        return Err(GraphError::UnsupportedMaterial(material.clone()));
                    }
                }
            }
        }
        let mut visiting = BTreeSet::new();
        let mut visited = BTreeSet::new();
        let mut order = Vec::with_capacity(graph.nodes.len());
        fn dfs(
            id: &str,
            nodes: &BTreeMap<String, BrushGraphNode>,
            visiting: &mut BTreeSet<String>,
            visited: &mut BTreeSet<String>,
            order: &mut Vec<String>,
        ) -> Result<(), GraphError> {
            if visited.contains(id) {
                return Ok(());
            }
            if !visiting.insert(id.to_string()) {
                return Err(GraphError::Cycle);
            }
            let Some(node) = nodes.get(id) else {
                return Err(GraphError::UnknownNode(id.to_string()));
            };
            let dep = match node {
                BrushGraphNode::Coord { .. } => None,
                BrushGraphNode::Clamp { input, .. }
                | BrushGraphNode::MaterialMask { input, .. }
                | BrushGraphNode::SelectMaterial { input, .. } => Some(input.as_str()),
            };
            if let Some(dep) = dep {
                dfs(dep, nodes, visiting, visited, order)?;
            }
            visiting.remove(id);
            visited.insert(id.to_string());
            order.push(id.to_string());
            Ok(())
        }
        // Check all nodes for cycles, starting from bind so output is reachable.
        dfs(
            &graph.bind,
            &graph.nodes,
            &mut visiting,
            &mut visited,
            &mut order,
        )?;
        for id in graph.nodes.keys() {
            dfs(id, &graph.nodes, &mut visiting, &mut visited, &mut order)?;
        }
        Ok(Self {
            bind: graph.bind.clone(),
            digest: graph.executable_digest(),
            order,
            nodes: graph.nodes.clone(),
        })
    }

    /// Evaluates the scalar pipeline at coordinate `x` with `seed`.
    pub fn eval_scalar(&self, x: i32, seed: i32) -> i32 {
        let mut values: BTreeMap<&str, i32> = BTreeMap::new();
        for id in &self.order {
            let val = match &self.nodes[id] {
                BrushGraphNode::Coord { offset } => {
                    x.saturating_add(seed.rem_euclid(3)).saturating_add(*offset)
                }
                BrushGraphNode::Clamp { input, lo, hi } => values[input.as_str()].clamp(*lo, *hi),
                BrushGraphNode::MaterialMask { input, .. }
                | BrushGraphNode::SelectMaterial { input, .. } => values[input.as_str()],
            };
            values.insert(id.as_str(), val);
        }
        values[self.bind.as_str()]
    }

    /// Evaluates whether a cell with `existing_material` is accepted and what
    /// material it selects (if any).
    pub fn eval_paint(&self, x: i32, seed: i32, existing_material: &str) -> Option<String> {
        let mut active: BTreeMap<&str, bool> = BTreeMap::new();
        let mut selected: BTreeMap<&str, Option<String>> = BTreeMap::new();
        let _ = self.eval_scalar(x, seed);
        for id in &self.order {
            match &self.nodes[id] {
                BrushGraphNode::Coord { .. } | BrushGraphNode::Clamp { .. } => {
                    active.insert(id.as_str(), true);
                    selected.insert(id.as_str(), None);
                }
                BrushGraphNode::MaterialMask {
                    input,
                    allowed_existing,
                } => {
                    let ok = active.get(input.as_str()).copied().unwrap_or(false)
                        && allowed_existing.iter().any(|m| m == existing_material);
                    active.insert(id.as_str(), ok);
                    selected.insert(id.as_str(), selected.get(input.as_str()).cloned().flatten());
                }
                BrushGraphNode::SelectMaterial { input, material } => {
                    let ok = active.get(input.as_str()).copied().unwrap_or(false);
                    active.insert(id.as_str(), ok);
                    selected.insert(id.as_str(), ok.then(|| material.clone()));
                }
            }
        }
        if active.get(self.bind.as_str()).copied().unwrap_or(false) {
            selected.get(self.bind.as_str()).cloned().flatten()
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GraphConfigPins {
    pub catalog: String,
    pub module: String,
    pub materials: Vec<String>,
}

impl GraphConfigPins {
    pub fn digest(&self) -> String {
        let bytes = serde_json::to_vec(self).unwrap_or_default();
        sha256_hex("blockloom.workbench.pins.v1", &bytes)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PreviewTicket {
    pub id: u64,
    pub base_rev: u64,
    pub edit_seq: u64,
    pub graph_id: String,
    pub pins_digest: String,
    pub graph: BrushGraph,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GraphCandidate {
    pub token: u64,
    pub ticket: PreviewTicket,
    pub compiled: CompiledBrushGraph,
    pub preview: Vec<i32>,
}

#[derive(Debug, Clone)]
pub struct GraphSession {
    pub owner: String,
    pub graph_id: String,
    pub base_rev: u64,
    pub edit_seq: u64,
    pub draft: BrushGraph,
    pub pending: Option<PreviewTicket>,
    pub candidate: Option<GraphCandidate>,
}

/// Host for bounded in-game brush graph editing with immutable staged
/// storage and atomic CAS publication.
#[derive(Debug, Clone)]
pub struct GraphSessionHost {
    pub enabled: bool,
    pub target_graph_id: String,
    pub permitted_owners: BTreeSet<String>,
    pub config: GraphConfigPins,
    pub max_nodes: usize,
    pub seed: i32,
    pub published_rev: u64,
    pub published_graph: BrushGraph,
    pub published_compiled: CompiledBrushGraph,
    pub storage: Vec<BrushGraph>,
    next_ticket: u64,
    next_receipt: u64,
}

impl GraphSessionHost {
    pub fn new(
        target_graph_id: impl Into<String>,
        owner: impl Into<String>,
        config: GraphConfigPins,
        initial: BrushGraph,
        max_nodes: usize,
        seed: i32,
    ) -> Result<Self, GraphError> {
        let approved: BTreeSet<String> = config.materials.iter().cloned().collect();
        let compiled = CompiledBrushGraph::compile(&initial, max_nodes, &approved)?;
        let mut permitted_owners = BTreeSet::new();
        permitted_owners.insert(owner.into());
        Ok(Self {
            enabled: true,
            target_graph_id: target_graph_id.into(),
            permitted_owners,
            config,
            max_nodes,
            seed,
            published_rev: 1,
            storage: vec![initial.clone()],
            published_graph: initial,
            published_compiled: compiled,
            next_ticket: 0,
            next_receipt: 0,
        })
    }

    pub fn begin(&self, actor: &str, graph_id: &str) -> Result<GraphSession, GraphError> {
        if !self.enabled
            || !self.permitted_owners.contains(actor)
            || graph_id != self.target_graph_id
        {
            return Err(GraphError::Forbidden);
        }
        Ok(GraphSession {
            owner: actor.to_string(),
            graph_id: graph_id.to_string(),
            base_rev: self.published_rev,
            edit_seq: 0,
            draft: self.published_graph.clone(),
            pending: None,
            candidate: None,
        })
    }

    pub fn edit(&self, session: &mut GraphSession, next: BrushGraph) {
        session.edit_seq += 1;
        session.draft = next;
        session.pending = None;
        session.candidate = None;
    }

    pub fn start_preview(
        &mut self,
        session: &mut GraphSession,
    ) -> Result<PreviewTicket, GraphError> {
        if !self.enabled || !self.permitted_owners.contains(&session.owner) {
            return Err(GraphError::Forbidden);
        }
        self.next_ticket += 1;
        let ticket = PreviewTicket {
            id: self.next_ticket,
            base_rev: session.base_rev,
            edit_seq: session.edit_seq,
            graph_id: session.graph_id.clone(),
            pins_digest: self.config.digest(),
            graph: session.draft.clone(),
        };
        session.pending = Some(ticket.clone());
        session.candidate = None;
        Ok(ticket)
    }

    /// Completes a preview ticket on a read-only sample slice. Stale tickets
    /// return `Ok(None)` without mutating `session.candidate`.
    pub fn complete_preview(
        &mut self,
        session: &mut GraphSession,
        ticket: &PreviewTicket,
        preview_samples: &[i32],
    ) -> Result<Option<GraphCandidate>, GraphError> {
        let fresh = session.pending.as_ref().is_some_and(|p| p == ticket)
            && ticket.edit_seq == session.edit_seq
            && ticket.pins_digest == self.config.digest()
            && ticket.base_rev == self.published_rev;
        if !fresh {
            return Ok(None);
        }
        let approved: BTreeSet<String> = self.config.materials.iter().cloned().collect();
        let compiled = CompiledBrushGraph::compile(&ticket.graph, self.max_nodes, &approved)?;
        let preview: Vec<i32> = preview_samples
            .iter()
            .map(|&x| compiled.eval_scalar(x, self.seed))
            .collect();
        self.next_receipt += 1;
        let candidate = GraphCandidate {
            token: self.next_receipt,
            ticket: ticket.clone(),
            compiled,
            preview,
        };
        session.candidate = Some(candidate.clone());
        Ok(Some(candidate))
    }

    /// Publishes an already-previewed candidate using compare-and-swap.
    /// `fail_before_swap` models an interrupted write before pointer flip.
    pub fn publish(
        &mut self,
        session: &GraphSession,
        token: u64,
        fail_before_swap: bool,
    ) -> Result<u64, GraphError> {
        if !self.enabled
            || !self.permitted_owners.contains(&session.owner)
            || session.graph_id != self.target_graph_id
        {
            return Err(GraphError::Forbidden);
        }
        let Some(candidate) = &session.candidate else {
            return Err(GraphError::CandidateMismatch);
        };
        if candidate.token != token {
            return Err(GraphError::CandidateMismatch);
        }
        let t = &candidate.ticket;
        if t.graph_id != self.target_graph_id
            || t.edit_seq != session.edit_seq
            || t.pins_digest != self.config.digest()
            || t.base_rev != session.base_rev
            || t.base_rev != self.published_rev
        {
            return Err(GraphError::Stale);
        }
        // Stage immutable clone before pointer swap.
        let staged = candidate.ticket.graph.clone();
        self.storage.push(staged.clone());
        if fail_before_swap {
            return Err(GraphError::Interrupted);
        }
        self.published_rev += 1;
        self.published_graph = staged;
        self.published_compiled = candidate.compiled.clone();
        Ok(self.published_rev)
    }

    pub fn read_published(&self, points: &[i32]) -> Vec<i32> {
        points
            .iter()
            .map(|&x| self.published_compiled.eval_scalar(x, self.seed))
            .collect()
    }
}

// ─── Adapter-neutral cosmetic brush planner & owner broker

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum TargetDomain {
    Voxel,
    Tile,
    Prop,
}

/// Stable adapter-neutral target key. Signed section coordinates use Euclidean
/// division so negative cells cross section boundaries cleanly.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "domain", rename_all = "snake_case")]
pub enum TargetKey {
    VoxelCell { x: i32, y: i32, z: i32 },
    TileCell { actor: String, x: i32, y: i32 },
    PropSlot { actor: String, slot: String },
}

impl TargetKey {
    /// 32-cell cubic section for a VOXEL cell, or `None` for non-voxel targets.
    pub fn voxel_section(&self) -> Option<[i32; 3]> {
        match *self {
            Self::VoxelCell { x, y, z } => {
                Some([x.div_euclid(32), y.div_euclid(32), z.div_euclid(32)])
            }
            Self::TileCell { .. } | Self::PropSlot { .. } => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CellState {
    pub value: String,
    pub version: u64,
    /// True if this cell holds solid terrain/content (used for collision checks).
    #[serde(default = "yes")]
    pub solid: bool,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkbenchIdentity {
    pub pack_id: String,
    pub world_epoch: u64,
    pub domain: TargetDomain,
    pub adapter_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrushPlan {
    pub id: String,
    pub identity: WorkbenchIdentity,
    pub policy_epoch: u64,
    /// Every inspected target, including masked-out reads (catches ABA and mask drift).
    pub reads: BTreeMap<TargetKey, CellState>,
    /// Intended writes (empty means a no-op that records no history entry).
    pub writes: BTreeMap<TargetKey, String>,
    /// Voxel sections whose collision geometry changes (empty for cosmetic paint).
    pub collision_pages: BTreeSet<[i32; 3]>,
    pub visits: usize,
    pub expires_at_tick: u64,
    pub undo_of: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BrushOp {
    /// Paint a bounded horizontal band of VOXEL cells at `(lo..=hi, y, z)`
    /// matching `mask_existing` with `value`.
    VoxelBand {
        lo_x: i32,
        hi_x: i32,
        y: i32,
        z: i32,
        mask_existing: String,
        value: String,
        cosmetic_only: bool,
    },
    /// Paint a single tile on a 2D tilemap actor if its current value matches
    /// `mask_existing` (or any when `None`).
    TileCell {
        actor: String,
        x: i32,
        y: i32,
        mask_existing: Option<String>,
        value: String,
    },
    /// Paint a tagged prop actor's appearance slot.
    PropSlot {
        actor: String,
        slot: String,
        value: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanError {
    NodeLimit,
    VisitBudget,
    WriteBudget,
    CollisionPageLimit,
    MissingOrForbidden(TargetKey),
    IntentOverlap(TargetKey),
    UnsupportedMaterial(String),
    InvalidBand,
    MissingGeometryDependency([i32; 3]),
}

impl std::fmt::Display for PlanError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NodeLimit => write!(f, "Brush program exceeds node limit: simplify the brush"),
            Self::VisitBudget => {
                write!(f, "Brush stroke exceeds visit budget: use a smaller radius")
            }
            Self::WriteBudget => {
                write!(f, "Brush stroke exceeds write budget: paint a smaller area")
            }
            Self::CollisionPageLimit => {
                write!(
                    f,
                    "Brush touches too many collision sections: shrink the stroke"
                )
            }
            Self::MissingOrForbidden(_) => {
                write!(
                    f,
                    "Target outside allowed scope: paint inside the permitted region"
                )
            }
            Self::IntentOverlap(_) => {
                write!(
                    f,
                    "Conflicting writes to the same cell: remove overlapping brush nodes"
                )
            }
            Self::UnsupportedMaterial(m) => {
                write!(
                    f,
                    "Unsupported material \"{m}\": choose an approved palette material"
                )
            }
            Self::InvalidBand => write!(f, "Invalid brush span: ensure start <= end within budget"),
            Self::MissingGeometryDependency(sec) => write!(
                f,
                "Missing collision halo for section {sec:?}: include all geometry-changing sections"
            ),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadinessReceipt {
    pub visuals_rev: u64,
    pub collision_rev: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommitOutcome {
    Applied { revision: u64 },
    NoOp,
    Waiting,
    AlreadyApplied,
    Disabled,
    StaleIdentity,
    DifferentRequest,
    OutOfScope,
    StaleInput,
    PendingReadiness,
    Conflict,
    UnknownPlan,
    UnsupportedRecipe,
    Rejected,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalRow {
    pub plan: BrushPlan,
    pub previous: BTreeMap<TargetKey, CellState>,
    pub written_versions: BTreeMap<TargetKey, u64>,
    pub undone: bool,
}

#[derive(Debug, Clone)]
pub struct StagedStroke {
    pub ticket: u64,
    pub plan: BrushPlan,
    pub base_collision_epochs: BTreeMap<[i32; 3], u64>,
    pub acked_leases: BTreeMap<[i32; 3], u64>,
}

/// Authoritative brush owner managing cell versions, read-set validation,
/// staged collision-lease barriers, idempotent journal, and version-monotonic
/// undo.
#[derive(Debug, Clone)]
pub struct BrushOwner {
    pub enabled: bool,
    pub identity: WorkbenchIdentity,
    pub policy_epoch: u64,
    pub tick: u64,
    pub revision: u64,
    pub visuals_rev: u64,
    pub collision_rev: u64,
    pub other_revision: u64,
    pub allowed_scope: BTreeSet<TargetKey>,
    pub approved_materials: BTreeSet<String>,
    pub max_nodes: usize,
    pub max_visits: usize,
    pub max_writes: usize,
    pub max_collision_pages: usize,
    pub cells: BTreeMap<TargetKey, CellState>,
    pub collision_leases: BTreeMap<[i32; 3], u64>,
    pub active_collision_epochs: BTreeMap<[i32; 3], u64>,
    pub pending: Option<StagedStroke>,
    pub journal: BTreeMap<String, JournalRow>,
    pub history: Vec<String>,
    next_ticket: u64,
}

impl BrushOwner {
    pub fn new(identity: WorkbenchIdentity, enabled: bool) -> Self {
        Self {
            enabled,
            identity,
            policy_epoch: 1,
            tick: 0,
            revision: 0,
            visuals_rev: 0,
            collision_rev: 0,
            other_revision: 0,
            allowed_scope: BTreeSet::new(),
            approved_materials: BTreeSet::new(),
            max_nodes: MAX_WORKBENCH_NODES,
            max_visits: MAX_WORKBENCH_VISITS,
            max_writes: MAX_WORKBENCH_WRITES,
            max_collision_pages: MAX_WORKBENCH_COLLISION_PAGES,
            cells: BTreeMap::new(),
            collision_leases: BTreeMap::new(),
            active_collision_epochs: BTreeMap::new(),
            pending: None,
            journal: BTreeMap::new(),
            history: Vec::new(),
            next_ticket: 0,
        }
    }

    /// Pure side-effect-free planning over authoritative cells. Captures every
    /// inspected read (including masked-out cells) so ABA and mask drift fail.
    pub fn plan(
        &self,
        id: impl Into<String>,
        ops: &[BrushOp],
        collision_halo: &BTreeSet<[i32; 3]>,
        wait_ticks: u64,
    ) -> Result<BrushPlan, PlanError> {
        if ops.len() > self.max_nodes {
            return Err(PlanError::NodeLimit);
        }
        if collision_halo.len() > self.max_collision_pages {
            return Err(PlanError::CollisionPageLimit);
        }
        let mut reads: BTreeMap<TargetKey, CellState> = BTreeMap::new();
        let mut writes: BTreeMap<TargetKey, String> = BTreeMap::new();
        let mut required_collision: BTreeSet<[i32; 3]> = BTreeSet::new();
        let mut visits = 0usize;

        for op in ops {
            match op {
                BrushOp::VoxelBand {
                    lo_x,
                    hi_x,
                    y,
                    z,
                    mask_existing,
                    value,
                    cosmetic_only,
                } => {
                    if hi_x < lo_x {
                        return Err(PlanError::InvalidBand);
                    }
                    let span = (i64::from(*hi_x) - i64::from(*lo_x) + 1) as usize;
                    if span > self.max_visits {
                        return Err(PlanError::InvalidBand);
                    }
                    if !self.approved_materials.contains(value) {
                        return Err(PlanError::UnsupportedMaterial(value.clone()));
                    }
                    if *cosmetic_only && value == "air" {
                        return Err(PlanError::UnsupportedMaterial(value.clone()));
                    }
                    for x in *lo_x..=*hi_x {
                        visits += 1;
                        if visits > self.max_visits {
                            return Err(PlanError::VisitBudget);
                        }
                        let key = TargetKey::VoxelCell { x, y: *y, z: *z };
                        if !self.allowed_scope.contains(&key) {
                            return Err(PlanError::MissingOrForbidden(key));
                        }
                        let Some(row) = self.cells.get(&key) else {
                            return Err(PlanError::MissingOrForbidden(key));
                        };
                        reads.entry(key.clone()).or_insert_with(|| row.clone());
                        if row.value == *mask_existing {
                            if let Some(prev) = writes.get(&key)
                                && prev != value
                            {
                                return Err(PlanError::IntentOverlap(key));
                            }
                            let toggling_solid =
                                !*cosmetic_only && ((row.value == "air") != (value == "air"));
                            if toggling_solid && let Some(sec) = key.voxel_section() {
                                if !collision_halo.contains(&sec) {
                                    return Err(PlanError::MissingGeometryDependency(sec));
                                }
                                required_collision.insert(sec);
                            }
                            writes.insert(key, value.clone());
                        }
                    }
                }
                BrushOp::TileCell {
                    actor,
                    x,
                    y,
                    mask_existing,
                    value,
                } => {
                    visits += 1;
                    if visits > self.max_visits {
                        return Err(PlanError::VisitBudget);
                    }
                    if !self.approved_materials.contains(value) {
                        return Err(PlanError::UnsupportedMaterial(value.clone()));
                    }
                    let key = TargetKey::TileCell {
                        actor: actor.clone(),
                        x: *x,
                        y: *y,
                    };
                    if !self.allowed_scope.contains(&key) {
                        return Err(PlanError::MissingOrForbidden(key));
                    }
                    let Some(row) = self.cells.get(&key) else {
                        return Err(PlanError::MissingOrForbidden(key));
                    };
                    reads.entry(key.clone()).or_insert_with(|| row.clone());
                    let matched = mask_existing
                        .as_deref()
                        .is_none_or(|wanted| row.value == wanted);
                    if matched {
                        if let Some(prev) = writes.get(&key)
                            && prev != value
                        {
                            return Err(PlanError::IntentOverlap(key));
                        }
                        writes.insert(key, value.clone());
                    }
                }
                BrushOp::PropSlot { actor, slot, value } => {
                    visits += 1;
                    if visits > self.max_visits {
                        return Err(PlanError::VisitBudget);
                    }
                    if value == "air" || !self.approved_materials.contains(value) {
                        return Err(PlanError::UnsupportedMaterial(value.clone()));
                    }
                    let key = TargetKey::PropSlot {
                        actor: actor.clone(),
                        slot: slot.clone(),
                    };
                    if !self.allowed_scope.contains(&key) {
                        return Err(PlanError::MissingOrForbidden(key));
                    }
                    let Some(row) = self.cells.get(&key) else {
                        return Err(PlanError::MissingOrForbidden(key));
                    };
                    reads.entry(key.clone()).or_insert_with(|| row.clone());
                    if let Some(prev) = writes.get(&key)
                        && prev != value
                    {
                        return Err(PlanError::IntentOverlap(key));
                    }
                    writes.insert(key, value.clone());
                }
            }
        }

        if writes.len() > self.max_writes {
            return Err(PlanError::WriteBudget);
        }
        // Drop writes that already equal the current value so pure no-ops stay empty.
        writes.retain(|k, v| reads.get(k).is_some_and(|r| r.value != *v));

        Ok(BrushPlan {
            id: id.into(),
            identity: self.identity.clone(),
            policy_epoch: self.policy_epoch,
            reads,
            writes,
            collision_pages: required_collision,
            visits,
            expires_at_tick: self.tick.saturating_add(wait_ticks),
            undo_of: None,
        })
    }

    fn validate_plan(&self, plan: &BrushPlan) -> Result<(), CommitOutcome> {
        if !self.enabled {
            return Err(CommitOutcome::Disabled);
        }
        if plan.identity != self.identity {
            return Err(CommitOutcome::StaleIdentity);
        }
        // Check idempotency BEFORE expiry so retrying an applied plan after
        // its wait window still reports `AlreadyApplied`.
        if let Some(existing) = self.journal.get(&plan.id) {
            if existing.plan == *plan {
                return Err(CommitOutcome::AlreadyApplied);
            }
            return Err(CommitOutcome::DifferentRequest);
        }
        if plan.policy_epoch != self.policy_epoch || self.tick > plan.expires_at_tick {
            return Err(CommitOutcome::Rejected);
        }
        if plan.writes.len() > self.max_writes {
            return Err(CommitOutcome::OutOfScope);
        }
        for key in plan.writes.keys() {
            if !self.allowed_scope.contains(key) {
                return Err(CommitOutcome::OutOfScope);
            }
            if !plan.reads.contains_key(key) || !self.cells.contains_key(key) {
                return Err(CommitOutcome::StaleInput);
            }
        }
        for (key, expected) in &plan.reads {
            if !self.allowed_scope.contains(key) {
                return Err(CommitOutcome::OutOfScope);
            }
            if self.cells.get(key) != Some(expected) {
                return Err(CommitOutcome::StaleInput);
            }
        }
        if let Some(undo_of) = &plan.undo_of
            && self.history.last() != Some(undo_of)
        {
            return Err(CommitOutcome::Conflict);
        }
        Ok(())
    }

    /// Commits a cosmetic or geometry-ready plan atomically, checking exact
    /// dual visual + collision readiness.
    pub fn commit(&mut self, plan: BrushPlan, readiness: ReadinessReceipt) -> CommitOutcome {
        if let Err(outcome) = self.validate_plan(&plan) {
            return outcome;
        }
        if plan.writes.is_empty() {
            return CommitOutcome::NoOp;
        }
        let next = self.revision + 1;
        if readiness.visuals_rev != next || readiness.collision_rev != next {
            return CommitOutcome::PendingReadiness;
        }
        self.apply_validated(plan, next)
    }

    /// Stages a plan for multi-step physics/collision readiness barrier.
    pub fn stage(&mut self, plan: BrushPlan) -> Result<u64, CommitOutcome> {
        if self.pending.is_some() {
            return Err(CommitOutcome::Rejected);
        }
        self.validate_plan(&plan)?;
        if plan.writes.is_empty() {
            return Err(CommitOutcome::NoOp);
        }
        let mut base_collision_epochs = BTreeMap::new();
        for &page in &plan.collision_pages {
            let epoch = self
                .active_collision_epochs
                .get(&page)
                .copied()
                .unwrap_or(0);
            base_collision_epochs.insert(page, epoch);
        }
        self.next_ticket += 1;
        let ticket = self.next_ticket;
        self.pending = Some(StagedStroke {
            ticket,
            plan,
            base_collision_epochs,
            acked_leases: BTreeMap::new(),
        });
        Ok(ticket)
    }

    /// Records a physics-sync acknowledgment for one staged collision section.
    pub fn ack_stage(
        &mut self,
        ticket: u64,
        world_epoch: u64,
        page: [i32; 3],
        input_epoch: u64,
        lease: u64,
    ) -> bool {
        let Some(staged) = self.pending.as_mut() else {
            return false;
        };
        if staged.ticket != ticket
            || self.identity.world_epoch != world_epoch
            || !staged.plan.collision_pages.contains(&page)
            || staged.base_collision_epochs.get(&page).copied() != Some(input_epoch)
            || self
                .active_collision_epochs
                .get(&page)
                .copied()
                .unwrap_or(0)
                != input_epoch
            || self.collision_leases.get(&page).copied() != Some(lease)
        {
            return false;
        }
        staged.acked_leases.insert(page, lease);
        true
    }

    /// Publishes a staged stroke at a safe engine boundary once every required
    /// collision section has an active lease-matched acknowledgment.
    pub fn publish_at_safe_step(&mut self, ticket: u64) -> CommitOutcome {
        let Some(staged) = self.pending.as_ref() else {
            return CommitOutcome::Rejected;
        };
        if staged.ticket != ticket {
            return CommitOutcome::Rejected;
        }
        if let Err(outcome) = self.validate_plan(&staged.plan) {
            self.pending = None;
            return outcome;
        }
        for (&page, &base_epoch) in &staged.base_collision_epochs {
            if self
                .active_collision_epochs
                .get(&page)
                .copied()
                .unwrap_or(0)
                != base_epoch
            {
                self.pending = None;
                return CommitOutcome::Rejected;
            }
            let live_lease = self.collision_leases.get(&page).copied();
            if live_lease.is_none() || staged.acked_leases.get(&page).copied() != live_lease {
                return CommitOutcome::Waiting;
            }
        }
        let staged = self.pending.take().expect("checked above");
        let next = self.revision + 1;
        for &page in &staged.plan.collision_pages {
            self.active_collision_epochs.insert(page, staged.ticket);
        }
        self.apply_validated(staged.plan, next)
    }

    fn apply_validated(&mut self, plan: BrushPlan, next_rev: u64) -> CommitOutcome {
        const MAX_JOURNAL: usize = 256;
        let mut previous = BTreeMap::new();
        let mut written_versions = BTreeMap::new();
        for (key, value) in &plan.writes {
            let Some(old) = self.cells.get(key).cloned() else {
                return CommitOutcome::StaleInput;
            };
            let new_ver = old.version + 1;
            let solid = value != "air";
            previous.insert(key.clone(), old);
            written_versions.insert(key.clone(), new_ver);
            self.cells.insert(
                key.clone(),
                CellState {
                    value: value.clone(),
                    version: new_ver,
                    solid,
                },
            );
        }
        let id = plan.id.clone();
        if let Some(undo_of) = &plan.undo_of {
            if let Some(pos) = self.history.iter().rposition(|h| h == undo_of) {
                self.history.remove(pos);
            }
            if let Some(orig) = self.journal.get_mut(undo_of) {
                orig.undone = true;
            }
            let restored: Vec<(TargetKey, String, u64)> = written_versions
                .iter()
                .filter_map(|(k, &v)| plan.writes.get(k).map(|val| (k.clone(), val.clone(), v)))
                .collect();
            self.rebind_earlier_versions(&restored);
        } else {
            self.history.push(id.clone());
            if self.history.len() > MAX_JOURNAL {
                let evicted = self.history.remove(0);
                self.journal.remove(&evicted);
            }
        }
        self.journal.insert(
            id,
            JournalRow {
                plan,
                previous,
                written_versions,
                undone: false,
            },
        );
        while self.journal.len() > MAX_JOURNAL * 2 {
            let Some(drop_key) = self
                .journal
                .keys()
                .find(|k| !self.history.contains(*k))
                .cloned()
            else {
                break;
            };
            self.journal.remove(&drop_key);
        }
        self.revision = next_rev;
        self.visuals_rev = next_rev;
        self.collision_rev = next_rev;
        CommitOutcome::Applied { revision: next_rev }
    }

    /// Builds a guarded inverse plan for the top history entry so undo passes
    /// through the exact same collision/readiness barrier.
    pub fn build_inverse(&self, undo_id: impl Into<String>, wait_ticks: u64) -> Option<BrushPlan> {
        let top = self.history.last()?;
        let row = self.journal.get(top)?;
        if row.plan.identity != self.identity {
            return None;
        }
        let mut reads = BTreeMap::new();
        let mut writes = BTreeMap::new();
        for (key, prev) in &row.previous {
            let expected_ver = row.written_versions.get(key).copied()?;
            let expected_val = row.plan.writes.get(key)?.clone();
            reads.insert(
                key.clone(),
                CellState {
                    value: expected_val.clone(),
                    version: expected_ver,
                    solid: expected_val != "air",
                },
            );
            writes.insert(key.clone(), prev.value.clone());
        }
        let visits = reads.len();
        Some(BrushPlan {
            id: undo_id.into(),
            identity: self.identity.clone(),
            policy_epoch: self.policy_epoch,
            reads,
            writes,
            collision_pages: row.plan.collision_pages.clone(),
            visits,
            expires_at_tick: self.tick.saturating_add(wait_ticks),
            undo_of: Some(top.clone()),
        })
    }

    /// After an undo restores `key` to `restored_val` at monotonic version
    /// `new_ver`, updates the most recent earlier active stroke that wrote
    /// `restored_val` to `key` so repeated paints on the same cell can be
    /// undone all the way back.
    fn rebind_earlier_versions(&mut self, restored: &[(TargetKey, String, u64)]) {
        for (key, restored_val, new_ver) in restored {
            for earlier_id in self.history.iter().rev() {
                if let Some(earlier) = self.journal.get_mut(earlier_id)
                    && !earlier.undone
                    && earlier.written_versions.contains_key(key)
                {
                    if earlier.plan.writes.get(key) == Some(restored_val) {
                        earlier.written_versions.insert(key.clone(), *new_ver);
                    }
                    break;
                }
            }
        }
    }

    /// Version-monotonic direct undo for a named journal entry.
    /// Retains the original journal row so replaying the command stays idempotent.
    pub fn undo(&mut self, command_id: &str, readiness: ReadinessReceipt) -> CommitOutcome {
        if !self.enabled {
            return CommitOutcome::Disabled;
        }
        let Some(row) = self.journal.get(command_id).cloned() else {
            return CommitOutcome::Conflict;
        };
        if row.plan.identity != self.identity {
            return CommitOutcome::StaleIdentity;
        }
        if row.undone {
            return CommitOutcome::Conflict;
        }
        for (key, &written_ver) in &row.written_versions {
            let Some(live) = self.cells.get(key) else {
                if let Some(pos) = self.history.iter().rposition(|id| id == command_id) {
                    self.history.remove(pos);
                }
                return CommitOutcome::Conflict;
            };
            if live.version != written_ver {
                if let Some(pos) = self.history.iter().rposition(|id| id == command_id) {
                    self.history.remove(pos);
                }
                return CommitOutcome::Conflict;
            }
        }
        let next = self.revision + 1;
        if readiness.visuals_rev != next || readiness.collision_rev != next {
            return CommitOutcome::PendingReadiness;
        }
        let mut restored = Vec::with_capacity(row.previous.len());
        for (key, prev) in &row.previous {
            let live_ver = self.cells[key].version;
            let new_ver = live_ver + 1;
            self.cells.insert(
                key.clone(),
                CellState {
                    value: prev.value.clone(),
                    version: new_ver,
                    solid: prev.solid,
                },
            );
            restored.push((key.clone(), prev.value.clone(), new_ver));
        }
        if let Some(entry) = self.journal.get_mut(command_id) {
            entry.undone = true;
        }
        if let Some(pos) = self.history.iter().rposition(|id| id == command_id) {
            self.history.remove(pos);
        }
        self.rebind_earlier_versions(&restored);
        self.revision = next;
        self.visuals_rev = next;
        self.collision_rev = next;
        CommitOutcome::Applied { revision: next }
    }
}

/// Host-side broker issuing opaque plan tokens to authorized seats so UI
/// callers can never supply or forge read sets, writes or readiness.
#[derive(Debug, Default, Clone)]
pub struct OwnerBroker {
    next_token: u64,
    issued: BTreeMap<String, (String, BrushPlan)>,
}

impl OwnerBroker {
    pub fn issue(
        &mut self,
        owner: &BrushOwner,
        seat: &str,
        id: impl Into<String>,
        ops: &[BrushOp],
        collision_halo: &BTreeSet<[i32; 3]>,
        wait_ticks: u64,
    ) -> Result<String, CommitOutcome> {
        const MAX_TOKENS: usize = 128;
        // Prune expired or superseded tokens so long sessions stay bounded.
        self.issued.retain(|_, (_, plan)| {
            plan.identity == owner.identity
                && plan.policy_epoch == owner.policy_epoch
                && owner.tick <= plan.expires_at_tick
        });
        while self.issued.len() >= MAX_TOKENS {
            let Some(oldest) = self.issued.keys().next().cloned() else {
                break;
            };
            self.issued.remove(&oldest);
        }
        if seat != "owner" || !owner.enabled {
            return Err(CommitOutcome::Disabled);
        }
        let plan = owner
            .plan(id, ops, collision_halo, wait_ticks)
            .map_err(|err| match err {
                PlanError::UnsupportedMaterial(_) => CommitOutcome::UnsupportedRecipe,
                PlanError::MissingOrForbidden(_) | PlanError::WriteBudget => {
                    CommitOutcome::OutOfScope
                }
                _ => CommitOutcome::Rejected,
            })?;
        self.next_token += 1;
        let token = format!("plan-{}", self.next_token);
        self.issued.insert(token.clone(), (seat.to_string(), plan));
        Ok(token)
    }

    pub fn plan_for(&self, seat: &str, token: &str) -> Option<&BrushPlan> {
        let (holder, plan) = self.issued.get(token)?;
        (holder == seat).then_some(plan)
    }

    pub fn confirm(
        &mut self,
        owner: &mut BrushOwner,
        seat: &str,
        token: &str,
        readiness: ReadinessReceipt,
    ) -> CommitOutcome {
        if seat != "owner" || !owner.enabled {
            return CommitOutcome::Disabled;
        }
        let Some((holder, plan)) = self.issued.get(token) else {
            return CommitOutcome::UnknownPlan;
        };
        if holder != seat {
            return CommitOutcome::UnknownPlan;
        }
        owner.commit(plan.clone(), readiness)
    }
}

// ─── Data-only local world variation branches and exact rollback ──

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VariationOp {
    pub scope: String,
    pub expected: Option<String>,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VariationManifest {
    pub format: u32,
    pub adapter: String,
    pub base_pin: String,
    pub changes: Vec<VariationOp>,
}

impl VariationManifest {
    pub fn canonical_bytes(&self) -> Result<Vec<u8>, String> {
        if self.format != 1 {
            return Err("Unsupported variation format: re-export with format 1".into());
        }
        // Reject duplicate scopes and sort stably for content-addressed identity.
        let mut sorted = self.clone();
        sorted.changes.sort_by(|a, b| a.scope.cmp(&b.scope));
        for pair in sorted.changes.windows(2) {
            if pair[0].scope == pair[1].scope {
                return Err(format!(
                    "Duplicate scope \"{}\" in variation manifest: keep one edit per scope",
                    pair[0].scope
                ));
            }
        }
        serde_json::to_vec(&sorted).map_err(|e| e.to_string())
    }

    pub fn revision_id(&self) -> Result<String, String> {
        Ok(sha256_hex(
            "blockloom.variation.v1",
            &self.canonical_bytes()?,
        ))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorldSnapshot {
    pub world_id: String,
    pub generation: u64,
    pub head: String,
    pub revision: String,
    pub base_pin: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeadRecord {
    pub revision: String,
    pub art: BTreeMap<String, String>,
    pub progress: u64,
    pub parent: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewReceipt {
    pub expected: WorldSnapshot,
    pub revision: String,
}

#[derive(Debug, Clone)]
pub struct VariationWorld {
    pub id: String,
    pub policy: WorkbenchPolicy,
    pub adapter: String,
    pub base_pin: String,
    pub allowed_scopes: BTreeSet<String>,
    pub catalog: BTreeSet<String>,
    pub max_changes: usize,
    pub generation: u64,
    pub active_head: String,
    pub heads: BTreeMap<String, HeadRecord>,
}

/// Manages staged data-only variations, opaque owner review receipts,
/// non-stacking branch activation, and rollback to original while retaining
/// variant progress.
#[derive(Debug, Default, Clone)]
pub struct VariationStore {
    pub worlds: BTreeMap<String, VariationWorld>,
    pub staged: BTreeMap<String, VariationManifest>,
    receipts: BTreeMap<String, ReviewReceipt>,
    next_receipt: u64,
}

impl VariationStore {
    pub const AUTHOR_HEAD: &'static str = "author";
    pub const AUTHOR_REVISION: &'static str = "author-v1";

    #[allow(clippy::too_many_arguments)]
    pub fn add_world(
        &mut self,
        id: impl Into<String>,
        policy: WorkbenchPolicy,
        adapter: impl Into<String>,
        base_pin: impl Into<String>,
        allowed_scopes: BTreeSet<String>,
        catalog: BTreeSet<String>,
        initial_art: BTreeMap<String, String>,
        max_changes: usize,
    ) {
        let id = id.into();
        let mut heads = BTreeMap::new();
        heads.insert(
            Self::AUTHOR_HEAD.to_string(),
            HeadRecord {
                revision: Self::AUTHOR_REVISION.to_string(),
                art: initial_art,
                progress: 0,
                parent: None,
            },
        );
        self.worlds.insert(
            id.clone(),
            VariationWorld {
                id,
                policy,
                adapter: adapter.into(),
                base_pin: base_pin.into(),
                allowed_scopes,
                catalog,
                max_changes,
                generation: 1,
                active_head: Self::AUTHOR_HEAD.to_string(),
                heads,
            },
        );
    }

    pub fn is_original(world: &VariationWorld) -> bool {
        world.active_head == Self::AUTHOR_HEAD
            && world
                .heads
                .get(Self::AUTHOR_HEAD)
                .is_some_and(|head| head.revision == Self::AUTHOR_REVISION && head.parent.is_none())
    }

    pub fn snapshot(&self, world_id: &str) -> Result<WorldSnapshot, String> {
        let world = self
            .worlds
            .get(world_id)
            .ok_or_else(|| format!("Unknown world \"{world_id}\": open a valid world"))?;
        let head = world
            .heads
            .get(&world.active_head)
            .ok_or_else(|| "Active world head is missing: restore original branch".to_string())?;
        Ok(WorldSnapshot {
            world_id: world.id.clone(),
            generation: world.generation,
            head: world.active_head.clone(),
            revision: head.revision.clone(),
            base_pin: world.base_pin.clone(),
        })
    }

    /// Branch key passed to both variable saves and plugin saves. `None` keeps
    /// original legacy paths unchanged.
    pub fn active_save_branch(&self, world_id: &str) -> Option<&str> {
        let world = self.worlds.get(world_id)?;
        if world.active_head == Self::AUTHOR_HEAD {
            None
        } else {
            Some(world.active_head.as_str())
        }
    }

    fn verify(
        world: &VariationWorld,
        manifest: &VariationManifest,
    ) -> Result<(String, BTreeMap<String, String>), String> {
        if world.policy != WorkbenchPolicy::OwnerFork {
            return Err("Variation is not installable: enable OwnerFork policy".into());
        }
        if !Self::is_original(world) {
            return Err(
                "Return to original before activating a variation: stacking is unsupported in V1"
                    .into(),
            );
        }
        if manifest.format != 1 {
            return Err("Invalid manifest fields: format must be 1".into());
        }
        if manifest.adapter != world.adapter || manifest.base_pin != world.base_pin {
            return Err("Exact base mismatch: re-export the variation for this build".into());
        }
        if manifest.changes.is_empty() || manifest.changes.len() > world.max_changes {
            return Err("Variation exceeds limits: keep changes within declared bounds".into());
        }
        let rev = manifest.revision_id()?;
        let current = world
            .heads
            .get(&world.active_head)
            .ok_or_else(|| "Missing active head: return to original".to_string())?;
        let mut next_art = current.art.clone();
        let mut seen = BTreeSet::new();
        for op in &manifest.changes {
            if !world.allowed_scopes.contains(&op.scope) || !seen.insert(op.scope.as_str()) {
                return Err(format!(
                    "Disallowed or duplicate scope \"{}\": use declared scopes once",
                    op.scope
                ));
            }
            if !world.catalog.contains(&op.value) {
                return Err(format!(
                    "Value \"{}\" is not in catalog: choose a named catalog entry",
                    op.value
                ));
            }
            let live = current.art.get(&op.scope).cloned();
            if live != op.expected {
                return Err(format!(
                    "Scope \"{}\" changed since draft: re-preview and re-stage",
                    op.scope
                ));
            }
            next_art.insert(op.scope.clone(), op.value.clone());
        }
        Ok((rev, next_art))
    }

    pub fn stage(&mut self, world_id: &str, manifest: VariationManifest) -> Result<String, String> {
        let world = self
            .worlds
            .get(world_id)
            .ok_or_else(|| format!("Unknown world \"{world_id}\": select a valid world"))?;
        let (rev, _) = Self::verify(world, &manifest)?;
        self.staged.insert(rev.clone(), manifest);
        Ok(rev)
    }

    pub fn review(
        &mut self,
        world_id: &str,
        revision: &str,
        actor: &str,
    ) -> Result<String, String> {
        if actor != "owner" {
            return Err("Not owner: only the world owner can review variations".into());
        }
        let world = self
            .worlds
            .get(world_id)
            .ok_or_else(|| format!("Unknown world \"{world_id}\": select a valid world"))?;
        let manifest = self
            .staged
            .get(revision)
            .ok_or_else(|| "No staged revision: stage the variation first".to_string())?;
        let (actual_rev, _) = Self::verify(world, manifest)?;
        if actual_rev != revision {
            return Err("Wrong content revision: staged bytes no longer match".into());
        }
        let expected = self.snapshot(world_id)?;
        self.next_receipt += 1;
        let token = format!("review-{}", self.next_receipt);
        self.receipts.insert(
            token.clone(),
            ReviewReceipt {
                expected,
                revision: revision.to_string(),
            },
        );
        Ok(token)
    }

    pub fn activate(
        &mut self,
        world_id: &str,
        receipt_token: &str,
        actor: &str,
        fail_before_commit: bool,
    ) -> Result<String, String> {
        if actor != "owner" {
            return Err("Not owner: only the world owner can activate variations".into());
        }
        let reviewed = self
            .receipts
            .get(receipt_token)
            .cloned()
            .ok_or_else(|| "Stale review: run a fresh owner review".to_string())?;
        let snap = self.snapshot(world_id)?;
        if reviewed.expected != snap {
            return Err("Stale review: world changed after review".into());
        }
        let manifest = self
            .staged
            .get(&reviewed.revision)
            .cloned()
            .ok_or_else(|| "Wrong content revision: staged variation is missing".to_string())?;
        let world = self
            .worlds
            .get(world_id)
            .ok_or_else(|| format!("Unknown world \"{world_id}\""))?;
        let (actual_rev, next_art) = Self::verify(world, &manifest)?;
        if actual_rev != reviewed.revision {
            return Err("Wrong content revision: staged bytes changed".into());
        }
        if fail_before_commit {
            return Err("Activation interrupted before commit: original branch untouched".into());
        }
        let world = self.worlds.get_mut(world_id).expect("checked above");
        let next_gen = world.generation + 1;
        let head_id = format!("local-{next_gen}");
        // Fresh branch starts from the new authored content with zero copied
        // progress by default.
        world.heads.insert(
            head_id.clone(),
            HeadRecord {
                revision: actual_rev,
                art: next_art,
                progress: 0,
                parent: Some(Self::AUTHOR_HEAD.to_string()),
            },
        );
        world.generation = next_gen;
        world.active_head = head_id.clone();
        Ok(head_id)
    }

    pub fn record_progress(&mut self, world_id: &str, delta: u64) -> Result<u64, String> {
        let world = self
            .worlds
            .get_mut(world_id)
            .ok_or_else(|| format!("Unknown world \"{world_id}\""))?;
        let head = world
            .heads
            .get_mut(&world.active_head)
            .ok_or_else(|| "Missing active head".to_string())?;
        world.generation += 1;
        head.progress = head.progress.saturating_add(delta);
        Ok(head.progress)
    }

    /// Returns to the original authored branch while retaining the variation
    /// head and its saved progress separately.
    pub fn rollback_to_original(
        &mut self,
        world_id: &str,
        expected: &WorldSnapshot,
        actor: &str,
        fail_before_commit: bool,
    ) -> Result<(), String> {
        if actor != "owner" {
            return Err("Not owner: only the world owner can return to original".into());
        }
        let snap = self.snapshot(world_id)?;
        if snap != *expected {
            return Err("Stale or not an active variation: refresh snapshot".into());
        }
        let world = self
            .worlds
            .get(world_id)
            .ok_or_else(|| format!("Unknown world \"{world_id}\""))?;
        let active = world
            .heads
            .get(&world.active_head)
            .ok_or_else(|| "Stale or not an active variation".to_string())?;
        if world.active_head == Self::AUTHOR_HEAD
            || active.parent.as_deref() != Some(Self::AUTHOR_HEAD)
            || !world.heads.contains_key(Self::AUTHOR_HEAD)
        {
            return Err("Stale or not an active variation: already on original".into());
        }
        if fail_before_commit {
            return Err("Rollback interrupted before commit: variation stays active".into());
        }
        let world = self.worlds.get_mut(world_id).expect("checked above");
        world.generation += 1;
        world.active_head = Self::AUTHOR_HEAD.to_string();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_default_is_off_and_rejects_invalid_combos() {
        let off = WorkbenchSettings::default();
        assert!(!off.is_enabled());
        assert!(off.validate().is_ok());

        let bad = WorkbenchSettings {
            mode: WorkbenchMode::Off,
            encounter_zones: true,
            ..Default::default()
        };
        assert!(bad.validate().is_err());

        let unknown: Result<WorkbenchSettings, _> =
            serde_json::from_str(r#"{"mode":"FixedBrush","bogus":1}"#);
        assert!(unknown.is_err());
    }

    #[test]
    fn seat_router_fences_play_to_create_and_blocks_sealed_release() {
        // release build ignores grant completely.
        let mut sealed = SeatInputRouter::new(SeatPolicy::Release, true, false);
        assert!(!sealed.exposed());
        assert!(!sealed.enter_create("bridge"));
        let kb = sealed.connect_device("kb", &[]);
        let cookie = sealed.cookie();
        assert_eq!(
            sealed.route_input(
                "kb",
                kb,
                "jump",
                ControlPhase::Down,
                SeatFocus::Play,
                &cookie
            ),
            InputRouteResult::Routed(SeatFocus::Play)
        );

        // Creative build with held jump entering Create fences jump until neutral.
        let mut seat = SeatInputRouter::new(SeatPolicy::Creative, true, false);
        let kb = seat.connect_device("kb", &[]);
        let c0 = seat.cookie();
        assert_eq!(
            seat.route_input("kb", kb, "jump", ControlPhase::Down, SeatFocus::Play, &c0),
            InputRouteResult::Routed(SeatFocus::Play)
        );
        assert!(seat.enter_create("bridge"));
        let c1 = seat.cookie();
        // Stale cookie on delayed up cannot unarm fence.
        assert_eq!(
            seat.route_input("kb", kb, "jump", ControlPhase::Up, SeatFocus::Play, &c0),
            InputRouteResult::StaleOwner
        );
        assert!(seat.is_control_blocked("kb", "jump"));
        // Fresh unrelated tool key works under per-control fence.
        assert_eq!(
            seat.route_input("kb", kb, "tab", ControlPhase::Down, SeatFocus::Tools, &c1),
            InputRouteResult::Routed(SeatFocus::Tools)
        );
        // Gesture -> preview -> release -> stage -> explicit apply.
        assert!(seat.move_focus(SeatFocus::Viewport));
        let c2 = seat.cookie();
        assert_eq!(
            seat.route_input(
                "kb",
                kb,
                "paint",
                ControlPhase::Down,
                SeatFocus::Viewport,
                &c2
            ),
            InputRouteResult::Routed(SeatFocus::Viewport)
        );
        let g = seat.start_gesture(&c2, "kb", kb, "paint").unwrap();
        assert!(seat.record_preview_result(g.id, "bridge"));
        // Cannot stage while stroke is still held down.
        assert!(!seat.stage_draft(g.id, "bridge"));
        assert_eq!(
            seat.route_input(
                "kb",
                kb,
                "paint",
                ControlPhase::Up,
                SeatFocus::Viewport,
                &c2
            ),
            InputRouteResult::Released
        );
        assert!(seat.stage_draft(g.id, "bridge"));
        assert!(seat.move_focus(SeatFocus::Tools));
        let c3 = seat.cookie();
        // Apply requires fresh explicit press in Tools.
        assert!(seat.apply_draft("bridge", "kb", kb).is_none());
        assert_eq!(
            seat.route_input("kb", kb, "apply", ControlPhase::Down, SeatFocus::Tools, &c3),
            InputRouteResult::Routed(SeatFocus::Tools)
        );
        let job = seat.apply_draft("bridge", "kb", kb).unwrap();
        // Second apply consumes pressIntent and fails.
        assert!(seat.apply_draft("bridge", "kb", kb).is_none());
        // Switch region, then late receipt resolves old scope without changing region.
        assert!(seat.switch_region("courtyard"));
        assert!(seat.settle_receipt(job, "bridge", true));
        assert_eq!(seat.region.as_deref(), Some("courtyard"));
        assert_eq!(seat.status_log.len(), 1);
        assert_eq!(seat.status_log[0].scope, "bridge");
    }

    #[test]
    fn graph_session_enforces_preview_cas_budget_and_layout_separation() {
        // splice clamp onto coordinate graph.
        let mut nodes = BTreeMap::new();
        nodes.insert("in".into(), BrushGraphNode::Coord { offset: 0 });
        let base = BrushGraph {
            bind: "in".into(),
            nodes,
            layout: BTreeMap::from([("in".into(), [10.0, 20.0])]),
        };
        let mut moved = base.clone();
        moved.layout.insert("in".into(), [400.0, 900.0]);
        assert_eq!(base.executable_digest(), moved.executable_digest());

        let pins = GraphConfigPins {
            catalog: "cat-v1".into(),
            module: "voxel-v1".into(),
            materials: vec!["copper".into(), "gold".into()],
        };
        let mut host = GraphSessionHost::new("brush-1", "owner", pins, base, 16, 7).unwrap();
        let mut s1 = host.begin("owner", "brush-1").unwrap();
        let mut s2 = host.begin("owner", "brush-1").unwrap();

        // Splice clamp [1, 3].
        let mut edited = s1.draft.clone();
        edited.nodes.insert(
            "clamp".into(),
            BrushGraphNode::Clamp {
                input: "in".into(),
                lo: 1,
                hi: 3,
            },
        );
        edited.bind = "clamp".into();
        host.edit(&mut s1, edited);
        let t_stale = host.start_preview(&mut s1).unwrap();
        // Edit invalidates earlier preview ticket.
        let mut edited2 = s1.draft.clone();
        edited2.layout.insert("clamp".into(), [100.0, 40.0]);
        host.edit(&mut s1, edited2);
        assert_eq!(
            host.complete_preview(&mut s1, &t_stale, &[-2, 0, 3])
                .unwrap(),
            None
        );

        let t_good = host.start_preview(&mut s1).unwrap();
        let cand = host
            .complete_preview(&mut s1, &t_good, &[-2, 0, 3])
            .unwrap()
            .unwrap();
        assert_eq!(cand.preview, vec![1, 1, 3]);
        // Interrupted publish leaves published unchanged.
        assert_eq!(
            host.publish(&s1, cand.token, true),
            Err(GraphError::Interrupted)
        );
        assert_eq!(host.published_rev, 1);
        // Forged token rejected.
        assert_eq!(
            host.publish(&s1, cand.token + 99, false),
            Err(GraphError::CandidateMismatch)
        );
        // Real publish succeeds; competing s2 fails stale CAS.
        assert_eq!(host.publish(&s1, cand.token, false), Ok(2));
        assert_eq!(
            host.read_published(&[-3, -2, -1, 0, 1, 2, 3]),
            vec![1, 1, 1, 1, 2, 3, 3]
        );
        let t2 = host.start_preview(&mut s2).unwrap();
        assert_eq!(host.complete_preview(&mut s2, &t2, &[0]).unwrap(), None);
        // Cycle detection.
        let mut cyc = s1.draft.clone();
        cyc.nodes.insert(
            "a".into(),
            BrushGraphNode::Clamp {
                input: "b".into(),
                lo: 0,
                hi: 1,
            },
        );
        cyc.nodes.insert(
            "b".into(),
            BrushGraphNode::Clamp {
                input: "a".into(),
                lo: 0,
                hi: 1,
            },
        );
        cyc.bind = "a".into();
        assert_eq!(
            CompiledBrushGraph::compile(&cyc, 16, &BTreeSet::new()),
            Err(GraphError::Cycle)
        );
    }

    #[test]
    fn brush_owner_broker_enforces_reads_aba_collision_barriers_and_undo() {
        // cross-section voxel + tile/prop adapters.
        let id = WorkbenchIdentity {
            pack_id: "pack-1".into(),
            world_epoch: 1,
            domain: TargetDomain::Voxel,
            adapter_id: "voxel:paint/v1".into(),
        };
        let mut owner = BrushOwner::new(id, true);
        owner.approved_materials.insert("gold".into());
        owner.approved_materials.insert("air".into());
        for x in 31..=33 {
            let k = TargetKey::VoxelCell { x, y: 0, z: 0 };
            owner.allowed_scope.insert(k.clone());
            owner.cells.insert(
                k,
                CellState {
                    value: if x == 33 {
                        "grass".into()
                    } else {
                        "stone".into()
                    },
                    version: 1,
                    solid: true,
                },
            );
        }
        let prop = TargetKey::PropSlot {
            actor: "gate".into(),
            slot: "trim".into(),
        };
        owner.allowed_scope.insert(prop.clone());
        owner.cells.insert(
            prop.clone(),
            CellState {
                value: "brass".into(),
                version: 1,
                solid: true,
            },
        );

        let mut broker = OwnerBroker::default();
        let ops = vec![
            BrushOp::VoxelBand {
                lo_x: 31,
                hi_x: 33,
                y: 0,
                z: 0,
                mask_existing: "stone".into(),
                value: "gold".into(),
                cosmetic_only: true,
            },
            BrushOp::PropSlot {
                actor: "gate".into(),
                slot: "trim".into(),
                value: "gold".into(),
            },
        ];
        // Non-owner cannot issue.
        assert_eq!(
            broker.issue(&owner, "viewer", "cmd-1", &ops, &BTreeSet::new(), 2),
            Err(CommitOutcome::Disabled)
        );
        let token = broker
            .issue(&owner, "owner", "cmd-1", &ops, &BTreeSet::new(), 2)
            .unwrap();
        // Plan captures masked-out cell x=33 in reads!
        assert!(
            broker
                .plan_for("owner", &token)
                .unwrap()
                .reads
                .contains_key(&TargetKey::VoxelCell { x: 33, y: 0, z: 0 })
        );
        // Unrelated world revision bump does NOT reject.
        owner.other_revision += 5;
        // Visual-only readiness rejected.
        assert_eq!(
            broker.confirm(
                &mut owner,
                "owner",
                &token,
                ReadinessReceipt {
                    visuals_rev: 1,
                    collision_rev: 0
                }
            ),
            CommitOutcome::PendingReadiness
        );
        // Both ready commits across x=31/32 section boundary and prop gate.
        assert_eq!(
            broker.confirm(
                &mut owner,
                "owner",
                &token,
                ReadinessReceipt {
                    visuals_rev: 1,
                    collision_rev: 1
                }
            ),
            CommitOutcome::Applied { revision: 1 }
        );
        assert_eq!(
            owner.cells[&TargetKey::VoxelCell { x: 31, y: 0, z: 0 }].value,
            "gold"
        );
        assert_eq!(
            owner.cells[&TargetKey::VoxelCell { x: 32, y: 0, z: 0 }].value,
            "gold"
        );
        assert_eq!(owner.cells[&prop].value, "gold");
        // Idempotent retry returns AlreadyApplied.
        assert_eq!(
            broker.confirm(
                &mut owner,
                "owner",
                &token,
                ReadinessReceipt {
                    visuals_rev: 2,
                    collision_rev: 2
                }
            ),
            CommitOutcome::AlreadyApplied
        );
        // Undo increments versions forward (1 -> 2 -> 3) and retains journal.
        assert_eq!(
            owner.undo(
                "cmd-1",
                ReadinessReceipt {
                    visuals_rev: 2,
                    collision_rev: 2
                }
            ),
            CommitOutcome::Applied { revision: 2 }
        );
        assert_eq!(
            owner.cells[&TargetKey::VoxelCell { x: 31, y: 0, z: 0 }].version,
            3
        );
        // Original command still idempotent after undo.
        assert_eq!(
            broker.confirm(
                &mut owner,
                "owner",
                &token,
                ReadinessReceipt {
                    visuals_rev: 3,
                    collision_rev: 3
                }
            ),
            CommitOutcome::AlreadyApplied
        );

        // Staged geometry edit waits for per-page lease-matched physics acks.
        let halo = BTreeSet::from([[0, 0, 0], [1, 0, 0]]);
        owner.collision_leases.insert([0, 0, 0], 10);
        owner.collision_leases.insert([1, 0, 0], 20);
        let geo_plan = owner
            .plan(
                "geo-1",
                &[BrushOp::VoxelBand {
                    lo_x: 31,
                    hi_x: 32,
                    y: 0,
                    z: 0,
                    mask_existing: "stone".into(),
                    value: "air".into(),
                    cosmetic_only: false,
                }],
                &halo,
                2,
            )
            .unwrap();
        let ticket = owner.stage(geo_plan).unwrap();
        assert_eq!(owner.publish_at_safe_step(ticket), CommitOutcome::Waiting);
        assert!(owner.ack_stage(ticket, 1, [0, 0, 0], 0, 10));
        assert_eq!(owner.publish_at_safe_step(ticket), CommitOutcome::Waiting);
        // Stale lease rejected.
        assert!(!owner.ack_stage(ticket, 1, [1, 0, 0], 0, 999));
        assert!(owner.ack_stage(ticket, 1, [1, 0, 0], 0, 20));
        assert_eq!(
            owner.publish_at_safe_step(ticket),
            CommitOutcome::Applied { revision: 3 }
        );
    }

    #[test]
    fn variation_store_prevents_stacking_and_preserves_both_histories() {
        let mut store = VariationStore::default();
        store.add_world(
            "w1",
            WorkbenchPolicy::OwnerFork,
            "tile",
            "build-v1:palette-sha",
            BTreeSet::from(["bridge".into(), "plaza".into()]),
            BTreeSet::from(["moss".into(), "gold".into()]),
            BTreeMap::from([("bridge".into(), "stone".into())]),
            2,
        );
        let m1 = VariationManifest {
            format: 1,
            adapter: "tile".into(),
            base_pin: "build-v1:palette-sha".into(),
            changes: vec![VariationOp {
                scope: "bridge".into(),
                expected: Some("stone".into()),
                value: "moss".into(),
            }],
        };
        let m2 = VariationManifest {
            format: 1,
            adapter: "tile".into(),
            base_pin: "build-v1:palette-sha".into(),
            changes: vec![VariationOp {
                scope: "bridge".into(),
                expected: Some("stone".into()),
                value: "gold".into(),
            }],
        };
        let rev1 = store.stage("w1", m1).unwrap();
        let rev2 = store.stage("w1", m2.clone()).unwrap();
        // Guest cannot review.
        assert!(store.review("w1", &rev1, "guest").is_err());
        let r1 = store.review("w1", &rev1, "owner").unwrap();
        let r2 = store.review("w1", &rev2, "owner").unwrap();
        // Progress on original invalidates stale review.
        store.record_progress("w1", 5).unwrap();
        assert!(store.activate("w1", &r1, "owner", false).is_err());
        let r1_fresh = store.review("w1", &rev1, "owner").unwrap();
        assert!(store.activate("w1", &r1_fresh, "owner", true).is_err());
        let branch = store.activate("w1", &r1_fresh, "owner", false).unwrap();
        assert_eq!(store.active_save_branch("w1"), Some(branch.as_str()));
        // Progress on variant stays isolated from original.
        store.record_progress("w1", 9).unwrap();
        // Stacking is refused on stage, review and activate.
        assert!(store.stage("w1", m2).is_err());
        assert!(store.review("w1", &rev2, "owner").is_err());
        assert!(store.activate("w1", &r2, "owner", false).is_err());
        // Rollback returns to original and retains variant progress.
        let snap = store.snapshot("w1").unwrap();
        store
            .rollback_to_original("w1", &snap, "owner", false)
            .unwrap();
        assert_eq!(store.active_save_branch("w1"), None);
        assert_eq!(store.worlds["w1"].heads["author"].progress, 5);
        assert_eq!(store.worlds["w1"].heads[&branch].progress, 9);
        // Rollback again on original refused.
        let orig_snap = store.snapshot("w1").unwrap();
        assert!(
            store
                .rollback_to_original("w1", &orig_snap, "owner", false)
                .is_err()
        );
    }

    #[test]
    fn repeated_paint_on_same_cell_undoes_all_the_way_and_conflict_does_not_wedge_older_strokes() {
        let mut owner = BrushOwner::new(
            WorkbenchIdentity {
                pack_id: "p".into(),
                world_epoch: 1,
                domain: TargetDomain::Tile,
                adapter_id: "tile:paint/v1".into(),
            },
            true,
        );
        for mat in ["tile:0", "tile:1", "tile:2", "tile:3"] {
            owner.approved_materials.insert(mat.into());
        }
        let c1 = TargetKey::TileCell {
            actor: "m".into(),
            x: 1,
            y: 1,
        };
        let c2 = TargetKey::TileCell {
            actor: "m".into(),
            x: 2,
            y: 1,
        };
        for c in [&c1, &c2] {
            owner.allowed_scope.insert(c.clone());
            owner.cells.insert(
                c.clone(),
                CellState {
                    value: "tile:0".into(),
                    version: 1,
                    solid: true,
                },
            );
        }
        let mut broker = OwnerBroker::default();
        let apply =
            |owner: &mut BrushOwner, broker: &mut OwnerBroker, id: &str, x: i32, v: &str| {
                let tok = broker
                    .issue(
                        owner,
                        "owner",
                        id,
                        &[BrushOp::TileCell {
                            actor: "m".into(),
                            x,
                            y: 1,
                            mask_existing: None,
                            value: v.into(),
                        }],
                        &BTreeSet::new(),
                        4,
                    )
                    .unwrap();
                let rev = owner.revision + 1;
                assert_eq!(
                    broker.confirm(
                        owner,
                        "owner",
                        &tok,
                        ReadinessReceipt {
                            visuals_rev: rev,
                            collision_rev: rev
                        }
                    ),
                    CommitOutcome::Applied { revision: rev }
                );
            };

        // Paint c2 once, then paint c1 twice (0 -> 1 -> 2).
        apply(&mut owner, &mut broker, "s0", 2, "tile:1");
        apply(&mut owner, &mut broker, "s1", 1, "tile:1");
        apply(&mut owner, &mut broker, "s2", 1, "tile:2");
        assert_eq!(owner.cells[&c1].value, "tile:2");

        // Undo s2 via build_inverse (2 -> 1), then undo s1 directly (1 -> 0).
        let inv2 = owner.build_inverse("undo-s2", 4).unwrap();
        let rev = owner.revision + 1;
        assert_eq!(
            owner.commit(
                inv2,
                ReadinessReceipt {
                    visuals_rev: rev,
                    collision_rev: rev
                }
            ),
            CommitOutcome::Applied { revision: rev }
        );
        assert_eq!(owner.cells[&c1].value, "tile:1");

        let top = owner.history.last().cloned().unwrap();
        assert_eq!(top, "s1");
        let rev = owner.revision + 1;
        assert_eq!(
            owner.undo(
                &top,
                ReadinessReceipt {
                    visuals_rev: rev,
                    collision_rev: rev
                }
            ),
            CommitOutcome::Applied { revision: rev }
        );
        assert_eq!(owner.cells[&c1].value, "tile:0");

        // Repaint c1, then simulate an external game mutation on c1: undo conflicts
        // without wedging the older untouched stroke s0 on c2.
        apply(&mut owner, &mut broker, "s3", 1, "tile:3");
        owner.cells.get_mut(&c1).unwrap().version += 1;
        let rev = owner.revision + 1;
        assert_eq!(
            owner.undo(
                "s3",
                ReadinessReceipt {
                    visuals_rev: rev,
                    collision_rev: rev
                }
            ),
            CommitOutcome::Conflict
        );
        let next_top = owner.history.last().cloned().unwrap();
        assert_eq!(next_top, "s0");
        let rev = owner.revision + 1;
        assert_eq!(
            owner.undo(
                &next_top,
                ReadinessReceipt {
                    visuals_rev: rev,
                    collision_rev: rev
                }
            ),
            CommitOutcome::Applied { revision: rev }
        );
        assert_eq!(owner.cells[&c2].value, "tile:0");
    }
}
