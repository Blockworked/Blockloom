//! In-game Encounter Zones.
//!
//! Keeps gameplay trigger regions distinct from environment blend `Volume` and
//! 2D camera `Room` components. Implements:
//! - Authored `EncounterBounds` + `EncounterZoneSpec` (instance-local typed slots)
//! - Post-step logical-union occupancy and dwell reducer (`MembershipReducer`, 215)
//! - Prefab instance-local target compiler and tamper-proof shadow rehearsal
//!   (`PrefabSlotCompiler`, `ShadowRehearsalHost`, 216)
//! - Authoritative single-winner admission receipts, fenced read-only recovery
//!   and redacted public trace (`AdmissionLedger`, 217)
//! - Deterministic live/test encounter rule evaluator (`EncounterEvaluator`, 218)

use blockloom_schema_derive::Schema;
use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub fn default_encounter_bounds() -> EncounterBounds {
    EncounterBounds::default()
}

pub fn new_zone_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

/// One additional oriented box piece belonging to the same encounter zone.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
#[serde(default)]
pub struct ZonePieceSpec {
    #[schema(text)]
    pub piece_id: String,
    pub offset: [f32; 3],
    pub half_extents: [f32; 3],
    /// Local Euler rotation in degrees (XYZ).
    pub rotation: [f32; 3],
}

impl Default for ZonePieceSpec {
    fn default() -> Self {
        Self {
            piece_id: "piece-1".to_string(),
            offset: [0.0; 3],
            half_extents: [2.0, 1.5, 2.0],
            rotation: [0.0; 3],
        }
    }
}

/// Local geometry of an `EncounterZone` component. Kept as a sibling of `zone`
/// on `ActorComponent::EncounterZone` so per-instance resizing never blocks
/// prefab rule updates.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
#[serde(default)]
pub struct EncounterBounds {
    pub offset: [f32; 3],
    pub half_extents: [f32; 3],
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_pieces: Vec<ZonePieceSpec>,
}

impl Default for EncounterBounds {
    fn default() -> Self {
        Self {
            offset: [0.0; 3],
            half_extents: [2.0, 1.5, 2.0],
            extra_pieces: Vec::new(),
        }
    }
}

impl EncounterBounds {
    pub fn for_mode(three_d: bool) -> Self {
        if three_d {
            Self::default()
        } else {
            Self {
                offset: [0.0; 3],
                half_extents: [120.0, 120.0, 16.0],
                extra_pieces: Vec::new(),
            }
        }
    }

    pub fn normalize(&mut self) {
        for axis in &mut self.half_extents {
            if !axis.is_finite() || *axis < 0.01 {
                *axis = 0.01;
            }
        }
        for axis in &mut self.offset {
            if !axis.is_finite() {
                *axis = 0.0;
            }
        }
        for (i, piece) in self.extra_pieces.iter_mut().enumerate() {
            if piece.piece_id.trim().is_empty() {
                piece.piece_id = format!("piece-{}", i + 1);
            }
            for axis in &mut piece.half_extents {
                if !axis.is_finite() || *axis < 0.01 {
                    *axis = 0.01;
                }
            }
            for axis in &mut piece.offset {
                if !axis.is_finite() {
                    *axis = 0.0;
                }
            }
            for axis in &mut piece.rotation {
                if !axis.is_finite() {
                    *axis = 0.0;
                }
            }
        }
    }

    /// Tests whether `point` in world space lies inside any oriented piece of
    /// this zone positioned at `(pos, rot_xyzw, scale)`. Returns matching piece ids.
    pub fn contains_world_point(
        &self,
        zone_pos: [f32; 3],
        zone_rot_xyzw: [f32; 4],
        zone_scale: [f32; 3],
        point: [f32; 3],
        flat_2d: bool,
    ) -> Vec<String> {
        let zone_rot = Quat::from_xyzw(
            zone_rot_xyzw[0],
            zone_rot_xyzw[1],
            zone_rot_xyzw[2],
            zone_rot_xyzw[3],
        )
        .normalize();
        let local = inv_transform_point(zone_pos, zone_rot, zone_scale, point);
        let mut hits = Vec::new();
        if point_in_box(
            local,
            self.offset,
            self.half_extents,
            Quat::IDENTITY,
            flat_2d,
        ) {
            hits.push("primary".to_string());
        }
        for piece in &self.extra_pieces {
            let rot = Quat::from_euler(
                glam::EulerRot::XYZ,
                piece.rotation[0].to_radians(),
                piece.rotation[1].to_radians(),
                piece.rotation[2].to_radians(),
            );
            if point_in_box(local, piece.offset, piece.half_extents, rot, flat_2d) {
                hits.push(piece.piece_id.clone());
            }
        }
        hits
    }
}

fn inv_transform_point(pos: [f32; 3], rot: Quat, scale: [f32; 3], point: [f32; 3]) -> Vec3 {
    let delta = Vec3::from_array(point) - Vec3::from_array(pos);
    let unrotated = rot.inverse() * delta;
    let sx = if scale[0].abs() < 1e-6 { 1.0 } else { scale[0] };
    let sy = if scale[1].abs() < 1e-6 { 1.0 } else { scale[1] };
    let sz = if scale[2].abs() < 1e-6 { 1.0 } else { scale[2] };
    Vec3::new(unrotated.x / sx, unrotated.y / sy, unrotated.z / sz)
}

fn point_in_box(
    point: Vec3,
    offset: [f32; 3],
    half_extents: [f32; 3],
    rot: Quat,
    flat_2d: bool,
) -> bool {
    let local = rot.inverse() * (point - Vec3::from_array(offset));
    let in_xy = local.x.abs() <= half_extents[0] && local.y.abs() <= half_extents[1];
    if flat_2d {
        in_xy
    } else {
        in_xy && local.z.abs() <= half_extents[2]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, Schema)]
pub enum EncounterTrigger {
    #[default]
    Enter,
    Exit,
    Dwell,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, Schema)]
pub enum StartOccupancyPolicy {
    /// Occupants present when the zone activates seed silently until re-entry.
    #[default]
    Quiet,
    /// Fire once on initial fresh activation (never replays after degraded recovery).
    FireOnActivate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, Schema)]
pub enum RepeatScope {
    EveryEligible,
    #[default]
    OncePerRun,
    OncePerSavedWorld,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, Schema)]
pub enum EntrantFilter {
    #[default]
    PlayersOnly,
    AnyActor,
    Named,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, Schema)]
pub enum EncounterConditionKind {
    #[default]
    Always,
    GlobalVarTruthy,
    GlobalVarEquals,
}

/// Distinguishes an unset binding from a prefab root member whose path is `""`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, Schema)]
pub enum TargetBindingScope {
    #[default]
    Unset,
    LocalMember,
    SelfActor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, Schema)]
pub enum SlotKind {
    #[default]
    Door,
    Light,
    AudioCue,
    RewardOwner,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, Schema)]
pub enum EncounterEffectKind {
    #[default]
    SetDoorOpen,
    SetDoorClosed,
    SetLightColor,
    PlayLocalCue,
    AddSalvageCredit,
}

/// One typed action row on an `EncounterZone`, addressed by stable `action_id`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
#[serde(default)]
pub struct EncounterActionSpec {
    #[schema(text)]
    pub action_id: String,
    pub target_scope: TargetBindingScope,
    /// Prefab member path (`""` is the prefab root when `target_scope == LocalMember`).
    #[schema(text)]
    pub target_member: String,
    pub target_kind: SlotKind,
    pub effect: EncounterEffectKind,
    #[schema(color)]
    pub color: String,
    #[schema(text)]
    pub cue: String,
    pub delta: i64,
}

impl Default for EncounterActionSpec {
    fn default() -> Self {
        Self {
            action_id: "action-1".to_string(),
            target_scope: TargetBindingScope::Unset,
            target_member: String::new(),
            target_kind: SlotKind::Door,
            effect: EncounterEffectKind::SetDoorOpen,
            color: "#2ECC71".to_string(),
            cue: String::new(),
            delta: 1,
        }
    }
}

/// Authored rule and action recipe for an `EncounterZone` component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
#[serde(default)]
pub struct EncounterZoneSpec {
    pub enabled: bool,
    #[schema(text)]
    pub label: String,
    pub trigger: EncounterTrigger,
    #[schema(min = 1, max = 3600)]
    pub dwell_ticks: u32,
    pub start_policy: StartOccupancyPolicy,
    pub repeat_scope: RepeatScope,
    #[schema(text)]
    pub activation_slot: String,
    pub entrant_filter: EntrantFilter,
    #[schema(text)]
    pub entrant_name: String,
    pub condition: EncounterConditionKind,
    #[schema(text)]
    pub condition_var: String,
    #[schema(text)]
    pub condition_value: String,
    pub rule_revision: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<EncounterActionSpec>,
}

impl Default for EncounterZoneSpec {
    fn default() -> Self {
        Self {
            enabled: true,
            label: "Encounter zone".to_string(),
            trigger: EncounterTrigger::Enter,
            dwell_ticks: 2,
            start_policy: StartOccupancyPolicy::Quiet,
            repeat_scope: RepeatScope::OncePerRun,
            activation_slot: "primary".to_string(),
            entrant_filter: EntrantFilter::PlayersOnly,
            entrant_name: String::new(),
            condition: EncounterConditionKind::Always,
            condition_var: String::new(),
            condition_value: String::new(),
            rule_revision: 1,
            actions: Vec::new(),
        }
    }
}

impl EncounterZoneSpec {
    pub fn normalize(&mut self) {
        if self.dwell_ticks == 0 {
            self.dwell_ticks = 1;
        }
        if self.rule_revision == 0 {
            self.rule_revision = 1;
        }
        if self.activation_slot.trim().is_empty() {
            self.activation_slot = "primary".to_string();
        }
        for (i, action) in self.actions.iter_mut().enumerate() {
            if action.action_id.trim().is_empty() {
                action.action_id = format!("action-{}", i + 1);
            }
        }
    }
}

// ─── Post-step logical-union membership and dwell reducer ─────────

/// Authoritative subject lifetime: `(actor_id, spawn_generation)` so a clone
/// slot reused in a new scene/run never inherits an earlier avatar's visit.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct SubjectLifetime {
    pub actor_id: String,
    pub generation: u64,
}

impl SubjectLifetime {
    pub fn new(actor_id: impl Into<String>, generation: u64) -> Self {
        Self {
            actor_id: actor_id.into(),
            generation,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PieceHit {
    pub subject: SubjectLifetime,
    pub piece_id: String,
    pub probe_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZoneSample {
    pub zone_id: String,
    pub rev: u64,
    pub sample_rev: u64,
    pub complete: bool,
    pub dwell_ticks: u32,
    pub start_policy: StartOccupancyPolicy,
    pub hits: Vec<PieceHit>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MembershipFrame {
    pub epoch: u64,
    pub tick: u64,
    pub activate: Option<u64>,
    pub retire_epoch: bool,
    pub paused: bool,
    pub removed_subjects: Vec<SubjectLifetime>,
    pub retired_zones: Vec<String>,
    pub zones: Vec<ZoneSample>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MembershipPhase {
    Seed,
    Enter,
    Exit,
    Dwell,
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MembershipReason {
    Activate,
    Step,
    Edit,
    Move,
    Removed,
    EditedOut,
    Threshold,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MembershipEvent {
    pub epoch: u64,
    pub tick: u64,
    pub zone_id: String,
    pub subject: Option<SubjectLifetime>,
    pub phase: MembershipPhase,
    pub reason: MembershipReason,
    pub dispatch: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MembershipError {
    NonContiguousTick { expected: u64, got: u64 },
    DuplicateZoneEnvelope(String),
}

impl std::fmt::Display for MembershipError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NonContiguousTick { expected, got } => write!(
                f,
                "Non-contiguous active tick (expected {expected}, got {got}): deliver contiguous ticks or pause explicitly"
            ),
            Self::DuplicateZoneEnvelope(id) => write!(
                f,
                "Duplicate zone sample envelope for \"{id}\": emit one sample per zone per tick"
            ),
        }
    }
}

#[derive(Debug, Clone)]
struct VisitState {
    armed: bool,
    since_tick: u64,
    dwell_fired: bool,
}

#[derive(Debug, Default, Clone)]
struct ZoneTracker {
    rev: Option<u64>,
    complete: bool,
    occupants: BTreeMap<SubjectLifetime, VisitState>,
}

/// Owned post-step membership and dwell reducer.
#[derive(Debug, Default, Clone)]
pub struct MembershipReducer {
    pub active_epoch: Option<u64>,
    pub tick: u64,
    highest_activation: u64,
    zones: BTreeMap<String, ZoneTracker>,
    retired_zones: BTreeSet<String>,
}

impl MembershipReducer {
    pub fn step(
        &mut self,
        frame: &MembershipFrame,
    ) -> Result<Vec<MembershipEvent>, MembershipError> {
        if let Some(activation) = frame.activate
            && activation > self.highest_activation
        {
            self.highest_activation = activation;
            self.zones.clear();
            self.retired_zones.clear();
            self.active_epoch = Some(frame.epoch);
            self.tick = 0;
        }
        let Some(epoch) = self.active_epoch else {
            return Ok(Vec::new());
        };
        if frame.epoch != epoch {
            return Ok(Vec::new());
        }
        if frame.retire_epoch {
            self.zones.clear();
            self.retired_zones.clear();
            self.active_epoch = None;
            return Ok(Vec::new());
        }
        if frame.paused {
            return Ok(Vec::new());
        }
        let expected_tick = self.tick + 1;
        if frame.tick != expected_tick {
            return Err(MembershipError::NonContiguousTick {
                expected: expected_tick,
                got: frame.tick,
            });
        }
        self.tick = frame.tick;

        for retired in &frame.retired_zones {
            self.zones.remove(retired);
            self.retired_zones.insert(retired.clone());
        }

        // Collect non-retired envelopes; reject duplicates before any mutation.
        let mut by_zone: BTreeMap<String, ZoneSample> = BTreeMap::new();
        for sample in &frame.zones {
            if self.retired_zones.contains(&sample.zone_id) {
                continue;
            }
            if by_zone.contains_key(&sample.zone_id) {
                return Err(MembershipError::DuplicateZoneEnvelope(
                    sample.zone_id.clone(),
                ));
            }
            by_zone.insert(sample.zone_id.clone(), sample.clone());
        }
        // Any active zone omitted from the frame is unknown, never silently empty.
        for active_id in self.zones.keys() {
            if !by_zone.contains_key(active_id) {
                by_zone.insert(
                    active_id.clone(),
                    ZoneSample {
                        zone_id: active_id.clone(),
                        rev: 0,
                        sample_rev: 1,
                        complete: false,
                        dwell_ticks: 1,
                        start_policy: StartOccupancyPolicy::Quiet,
                        hits: Vec::new(),
                    },
                );
            }
        }

        let removed: BTreeSet<&SubjectLifetime> = frame.removed_subjects.iter().collect();
        let mut events = Vec::new();

        for (zone_id, sample) in by_zone {
            let tracker = self.zones.entry(zone_id.clone()).or_default();
            if !sample.complete || sample.rev != sample.sample_rev {
                tracker.complete = false;
                tracker.occupants.clear();
                events.push(MembershipEvent {
                    epoch,
                    tick: self.tick,
                    zone_id,
                    subject: None,
                    phase: MembershipPhase::Unavailable,
                    reason: MembershipReason::Unknown,
                    dispatch: false,
                });
                continue;
            }

            let transition = if !tracker.complete {
                MembershipReason::Activate
            } else if tracker.rev != Some(sample.rev) {
                MembershipReason::Edit
            } else {
                MembershipReason::Step
            };

            let now: BTreeSet<SubjectLifetime> =
                sample.hits.iter().map(|h| h.subject.clone()).collect();
            let mut all_subjects: BTreeSet<SubjectLifetime> =
                tracker.occupants.keys().cloned().collect();
            all_subjects.extend(now.iter().cloned());

            for sid in all_subjects {
                let inside = now.contains(&sid);
                let prev = tracker.occupants.get(&sid).cloned();
                if let Some(ref old) = prev
                    && !inside
                {
                    let reason = if removed.contains(&sid) {
                        MembershipReason::Removed
                    } else if transition == MembershipReason::Edit {
                        MembershipReason::EditedOut
                    } else {
                        MembershipReason::Move
                    };
                    let dispatch = old.armed && reason == MembershipReason::Move;
                    tracker.occupants.remove(&sid);
                    events.push(MembershipEvent {
                        epoch,
                        tick: self.tick,
                        zone_id: zone_id.clone(),
                        subject: Some(sid),
                        phase: MembershipPhase::Exit,
                        reason,
                        dispatch,
                    });
                    continue;
                }
                if prev.is_none() && inside {
                    // Initial FireOnActivate applies only on a brand-new zone
                    // (`tracker.rev.is_none()`), never after an unavailable gap.
                    let armed = transition == MembershipReason::Step
                        || (transition == MembershipReason::Activate
                            && sample.start_policy == StartOccupancyPolicy::FireOnActivate
                            && tracker.rev.is_none());
                    tracker.occupants.insert(
                        sid.clone(),
                        VisitState {
                            armed,
                            since_tick: self.tick,
                            dwell_fired: false,
                        },
                    );
                    events.push(MembershipEvent {
                        epoch,
                        tick: self.tick,
                        zone_id: zone_id.clone(),
                        subject: Some(sid.clone()),
                        phase: if armed {
                            MembershipPhase::Enter
                        } else {
                            MembershipPhase::Seed
                        },
                        reason: transition,
                        dispatch: armed,
                    });
                }
                if let Some(visit) = tracker.occupants.get_mut(&sid)
                    && visit.armed
                    && !visit.dwell_fired
                    && sample.dwell_ticks >= 1
                    && self.tick.saturating_sub(visit.since_tick) + 1
                        >= u64::from(sample.dwell_ticks)
                {
                    visit.dwell_fired = true;
                    events.push(MembershipEvent {
                        epoch,
                        tick: self.tick,
                        zone_id: zone_id.clone(),
                        subject: Some(sid),
                        phase: MembershipPhase::Dwell,
                        reason: MembershipReason::Threshold,
                        dispatch: true,
                    });
                }
            }

            tracker.complete = true;
            tracker.rev = Some(sample.rev);
        }

        Ok(events)
    }

    pub fn is_inside(&self, zone_id: &str, subject: &SubjectLifetime) -> bool {
        self.zones
            .get(zone_id)
            .is_some_and(|z| z.complete && z.occupants.contains_key(subject))
    }
}

/// Separate analytic 1D segment crossing check for thin fast-moving probes.
/// Strictly rejects teleports and never grants dwell.
pub fn crosses_interval_1d(start: f32, end: f32, lo: f32, hi: f32, continuous: bool) -> bool {
    if !continuous || !start.is_finite() || !end.is_finite() || lo > hi {
        return false;
    }
    let min_x = start.min(end);
    let max_x = start.max(end);
    max_x >= lo && min_x <= hi
}

// ─── Prefab instance-local typed slot compiler & shadow rehearsal

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct MemberKey {
    pub world_scope: String,
    pub instance_root: String,
    pub member_path: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstanceMember {
    pub scene_actor_id: String,
    pub member_path: String,
    pub kind: SlotKind,
    pub display_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrefabInstanceSnapshot {
    pub world_scope: String,
    pub instance_root: String,
    pub members: BTreeMap<String, InstanceMember>,
}

impl PrefabInstanceSnapshot {
    pub fn from_members(
        world_scope: impl Into<String>,
        instance_root: impl Into<String>,
        list: Vec<InstanceMember>,
    ) -> Result<Self, String> {
        let mut members = BTreeMap::new();
        for member in list {
            if members.contains_key(&member.member_path) {
                return Err(format!(
                    "Duplicate member key \"{}\": each prefab member must have a unique path",
                    member.member_path
                ));
            }
            members.insert(member.member_path.clone(), member);
        }
        Ok(Self {
            world_scope: world_scope.into(),
            instance_root: instance_root.into(),
            members,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompiledEncounterAction {
    pub action_id: String,
    pub effect: EncounterEffectKind,
    pub kind: SlotKind,
    pub member_path: String,
    pub key: MemberKey,
    pub scene_actor_id: String,
    pub color: String,
    pub cue: String,
    pub delta: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SlotCompileError {
    UnboundAction(String),
    UnboundTypedTarget(String),
    KindMismatch {
        path: String,
        expected: SlotKind,
        found: SlotKind,
    },
    DuplicateActionId(String),
}

impl std::fmt::Display for SlotCompileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnboundAction(id) => {
                write!(
                    f,
                    "Action \"{id}\" has no target: bind a local prefab member"
                )
            }
            Self::UnboundTypedTarget(path) => write!(
                f,
                "Missing local target \"{path}\": select a member inside this prefab instance"
            ),
            Self::KindMismatch {
                path,
                expected,
                found,
            } => write!(
                f,
                "Target \"{path}\" has kind {found:?} instead of {expected:?}: bind a matching member"
            ),
            Self::DuplicateActionId(id) => {
                write!(
                    f,
                    "Duplicate action id \"{id}\": keep each action id unique"
                )
            }
        }
    }
}

/// Compiles `actions` strictly against `instance` members, applying optional
/// per-`action_id` same-kind overrides. All-or-nothing.
pub fn compile_instance_actions(
    instance: &PrefabInstanceSnapshot,
    self_actor_id: &str,
    actions: &[EncounterActionSpec],
    overrides: &BTreeMap<String, String>,
) -> Result<Vec<CompiledEncounterAction>, SlotCompileError> {
    let mut seen_ids = BTreeSet::new();
    let mut compiled = Vec::with_capacity(actions.len());
    for action in actions {
        if !seen_ids.insert(action.action_id.as_str()) {
            return Err(SlotCompileError::DuplicateActionId(
                action.action_id.clone(),
            ));
        }
        match action.target_scope {
            TargetBindingScope::Unset => {
                return Err(SlotCompileError::UnboundAction(action.action_id.clone()));
            }
            TargetBindingScope::SelfActor => {
                compiled.push(CompiledEncounterAction {
                    action_id: action.action_id.clone(),
                    effect: action.effect,
                    kind: action.target_kind,
                    member_path: String::new(),
                    key: MemberKey {
                        world_scope: instance.world_scope.clone(),
                        instance_root: self_actor_id.to_string(),
                        member_path: String::new(),
                    },
                    scene_actor_id: self_actor_id.to_string(),
                    color: action.color.clone(),
                    cue: action.cue.clone(),
                    delta: action.delta,
                });
            }
            TargetBindingScope::LocalMember => {
                let path = overrides
                    .get(&action.action_id)
                    .map(String::as_str)
                    .unwrap_or(action.target_member.as_str());
                let Some(member) = instance.members.get(path) else {
                    return Err(SlotCompileError::UnboundTypedTarget(path.to_string()));
                };
                if member.kind != action.target_kind {
                    return Err(SlotCompileError::KindMismatch {
                        path: path.to_string(),
                        expected: action.target_kind,
                        found: member.kind,
                    });
                }
                compiled.push(CompiledEncounterAction {
                    action_id: action.action_id.clone(),
                    effect: action.effect,
                    kind: action.target_kind,
                    member_path: path.to_string(),
                    key: MemberKey {
                        world_scope: instance.world_scope.clone(),
                        instance_root: instance.instance_root.clone(),
                        member_path: path.to_string(),
                    },
                    scene_actor_id: member.scene_actor_id.clone(),
                    color: action.color.clone(),
                    cue: action.cue.clone(),
                    delta: action.delta,
                });
            }
        }
    }
    Ok(compiled)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShadowTraceRow {
    pub action_id: String,
    pub effect: EncounterEffectKind,
    pub shadow_target: MemberKey,
    pub member_path: String,
}

#[derive(Debug, Clone)]
struct ShadowSession {
    epoch: u64,
    projection: BTreeMap<MemberKey, u64>,
    plan: Vec<ShadowTraceRow>,
}

/// Isolated shadow rehearsal host. Holds immutable compiled shadow
/// plans over disjoint `shadow-<epoch>-<id>` targets and returns detached
/// diagnostic transcripts so live state can never be mutated.
#[derive(Debug, Default, Clone)]
pub struct ShadowRehearsalHost {
    pub epoch: u64,
    pub live_counters: BTreeMap<MemberKey, u64>,
    sessions: BTreeMap<u64, ShadowSession>,
    next_session: u64,
}

impl ShadowRehearsalHost {
    pub fn advance_epoch(&mut self) {
        self.epoch += 1;
        self.sessions.clear();
    }

    pub fn open(
        &mut self,
        instance: &PrefabInstanceSnapshot,
        self_actor_id: &str,
        actions: &[EncounterActionSpec],
        overrides: &BTreeMap<String, String>,
    ) -> Result<u64, SlotCompileError> {
        let compiled = compile_instance_actions(instance, self_actor_id, actions, overrides)?;
        self.next_session += 1;
        let id = self.next_session;
        let shadow_scope = format!("shadow-{}-{id}", self.epoch);
        let mut projection = BTreeMap::new();
        for path in instance.members.keys() {
            projection.insert(
                MemberKey {
                    world_scope: shadow_scope.clone(),
                    instance_root: instance.instance_root.clone(),
                    member_path: path.clone(),
                },
                0,
            );
        }
        let mut plan = Vec::with_capacity(compiled.len());
        for row in compiled {
            let shadow_target = MemberKey {
                world_scope: shadow_scope.clone(),
                instance_root: row.key.instance_root,
                member_path: row.member_path.clone(),
            };
            projection.entry(shadow_target.clone()).or_insert(0);
            plan.push(ShadowTraceRow {
                action_id: row.action_id,
                effect: row.effect,
                shadow_target,
                member_path: row.member_path,
            });
        }
        self.sessions.insert(
            id,
            ShadowSession {
                epoch: self.epoch,
                projection,
                plan,
            },
        );
        Ok(id)
    }

    /// Runs the shadow plan, returning a detached copy of the trace and shadow
    /// counts. Mutating the returned data cannot affect subsequent runs.
    pub fn test(
        &mut self,
        session_id: u64,
    ) -> Result<(Vec<ShadowTraceRow>, BTreeMap<MemberKey, u64>), String> {
        let Some(session) = self.sessions.get_mut(&session_id) else {
            return Err("Stale shadow session: reopen rehearsal".into());
        };
        if session.epoch != self.epoch {
            return Err("Stale shadow session: world epoch advanced".into());
        }
        for row in &session.plan {
            if self.live_counters.contains_key(&row.shadow_target) {
                return Err("Shadow target mismatch: shadow overlapped a live target".into());
            }
            let Some(count) = session.projection.get_mut(&row.shadow_target) else {
                return Err("Shadow target mismatch: target missing from projection".into());
            };
            *count += 1;
        }
        Ok((session.plan.clone(), session.projection.clone()))
    }

    /// Closes a completed rehearsal session so shadow state never accumulates.
    pub fn close(&mut self, session_id: u64) {
        self.sessions.remove(&session_id);
    }
}

// ─── Deterministic encounter evaluator & rehearsal isolation ──────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EvalMode {
    Live,
    Test,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvalContext {
    pub is_owner: bool,
    pub world_id: String,
    pub epoch: u64,
    pub tick: u64,
    pub mode: EvalMode,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvalRecord {
    pub record_id: String,
    pub instance_id: String,
    pub subject_id: String,
    pub condition_ok: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EvalTraceCode {
    AmbiguousLocalTarget,
    ContradictorySample,
    DuplicateSample,
    MissingLocalTarget,
    ConditionFalse,
    AlreadyIssued,
    IntentIssued,
    WouldIssue,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvalTraceRow {
    pub instance_id: String,
    pub subject_id: String,
    pub target: Option<String>,
    pub code: EvalTraceCode,
    pub mode: EvalMode,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvalEffect {
    pub instance_id: String,
    pub target: String,
    pub mode: EvalMode,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvalBatchOutcome {
    pub admitted: bool,
    pub trace: Vec<EvalTraceRow>,
    pub effects: Vec<EvalEffect>,
}

/// Deterministic encounter rule evaluator keeping live and test rehearsal
/// instances strictly disjoint.
#[derive(Debug, Clone)]
pub struct EncounterEvaluator {
    pub world_id: String,
    pub epoch: u64,
    pub mode: EvalMode,
    pub seq: u64,
    pub instances: BTreeSet<String>,
    pub slots: BTreeMap<String, String>,
    pub issued: BTreeSet<String>,
    pub visible_trace: Vec<EvalTraceRow>,
    pub effect_count: u64,
}

impl EncounterEvaluator {
    pub fn new(
        world_id: impl Into<String>,
        epoch: u64,
        mode: EvalMode,
        instances: BTreeSet<String>,
        slots: BTreeMap<String, String>,
    ) -> Self {
        Self {
            world_id: world_id.into(),
            epoch,
            mode,
            seq: 0,
            instances,
            slots,
            issued: BTreeSet::new(),
            visible_trace: Vec::new(),
            effect_count: 0,
        }
    }

    pub fn evaluate(&mut self, ctx: &EvalContext, records: &[EvalRecord]) -> EvalBatchOutcome {
        if !ctx.is_owner
            || ctx.world_id != self.world_id
            || ctx.epoch != self.epoch
            || ctx.mode != self.mode
            || ctx.tick != self.seq + 1
        {
            return EvalBatchOutcome {
                admitted: false,
                trace: Vec::new(),
                effects: Vec::new(),
            };
        }

        // Reject duplicate slot bindings across instances before mutating state.
        let mut unique_targets = BTreeSet::new();
        for target in self.slots.values() {
            if !unique_targets.insert(target.as_str()) {
                return EvalBatchOutcome {
                    admitted: false,
                    trace: vec![EvalTraceRow {
                        instance_id: String::new(),
                        subject_id: String::new(),
                        target: Some(target.clone()),
                        code: EvalTraceCode::AmbiguousLocalTarget,
                        mode: self.mode,
                    }],
                    effects: Vec::new(),
                };
            }
        }

        // Reject contradictory condition samples for the same (instance, subject) tuple.
        let mut batch_cond: BTreeMap<(&str, &str), bool> = BTreeMap::new();
        for r in records {
            let key = (r.instance_id.as_str(), r.subject_id.as_str());
            if let Some(&prev) = batch_cond.get(&key)
                && prev != r.condition_ok
            {
                return EvalBatchOutcome {
                    admitted: false,
                    trace: vec![EvalTraceRow {
                        instance_id: r.instance_id.clone(),
                        subject_id: r.subject_id.clone(),
                        target: None,
                        code: EvalTraceCode::ContradictorySample,
                        mode: self.mode,
                    }],
                    effects: Vec::new(),
                };
            }
            batch_cond.insert(key, r.condition_ok);
        }

        self.seq = ctx.tick;
        let mut ordered: Vec<&EvalRecord> = records.iter().collect();
        ordered.sort_by(|a, b| {
            a.instance_id
                .cmp(&b.instance_id)
                .then(a.subject_id.cmp(&b.subject_id))
                .then(a.record_id.cmp(&b.record_id))
        });

        let mut seen: BTreeSet<(&str, &str)> = BTreeSet::new();
        let mut trace = Vec::new();
        let mut effects = Vec::new();

        for r in ordered {
            let key = (r.instance_id.as_str(), r.subject_id.as_str());
            if !seen.insert(key) {
                trace.push(EvalTraceRow {
                    instance_id: r.instance_id.clone(),
                    subject_id: r.subject_id.clone(),
                    target: None,
                    code: EvalTraceCode::DuplicateSample,
                    mode: self.mode,
                });
                continue;
            }
            let target = if self.instances.contains(&r.instance_id) {
                self.slots.get(&r.instance_id).cloned()
            } else {
                None
            };
            let Some(target) = target else {
                trace.push(EvalTraceRow {
                    instance_id: r.instance_id.clone(),
                    subject_id: r.subject_id.clone(),
                    target: None,
                    code: EvalTraceCode::MissingLocalTarget,
                    mode: self.mode,
                });
                continue;
            };
            if !r.condition_ok {
                // Failed condition never consumes the per-instance once latch.
                trace.push(EvalTraceRow {
                    instance_id: r.instance_id.clone(),
                    subject_id: r.subject_id.clone(),
                    target: Some(target),
                    code: EvalTraceCode::ConditionFalse,
                    mode: self.mode,
                });
                continue;
            }
            if self.issued.contains(&r.instance_id) {
                trace.push(EvalTraceRow {
                    instance_id: r.instance_id.clone(),
                    subject_id: r.subject_id.clone(),
                    target: Some(target),
                    code: EvalTraceCode::AlreadyIssued,
                    mode: self.mode,
                });
                continue;
            }
            self.issued.insert(r.instance_id.clone());
            self.effect_count += 1;
            effects.push(EvalEffect {
                instance_id: r.instance_id.clone(),
                target: target.clone(),
                mode: self.mode,
            });
            trace.push(EvalTraceRow {
                instance_id: r.instance_id.clone(),
                subject_id: r.subject_id.clone(),
                target: Some(target),
                code: match self.mode {
                    EvalMode::Live => EvalTraceCode::IntentIssued,
                    EvalMode::Test => EvalTraceCode::WouldIssue,
                },
                mode: self.mode,
            });
        }

        self.visible_trace = trace.clone();
        EvalBatchOutcome {
            admitted: true,
            trace,
            effects,
        }
    }
}

// ─── Authoritative admission receipts, fenced recovery & redaction

/// Canonical 4-tuple claim key: `["world", generation, "volume", "slot"]`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct BranchClaimKey {
    pub world: String,
    pub generation: u64,
    pub volume: String,
    pub activation_slot: String,
}

fn valid_key_segment(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'-'))
}

impl BranchClaimKey {
    pub fn canonical_string(&self) -> Result<String, String> {
        if self.generation == 0
            || !valid_key_segment(&self.world)
            || !valid_key_segment(&self.volume)
            || !valid_key_segment(&self.activation_slot)
        {
            return Err(
                "Invalid branch claim key: use non-empty ASCII segments and generation >= 1".into(),
            );
        }
        let encoded = serde_json::to_string(&(
            &self.world,
            self.generation,
            &self.volume,
            &self.activation_slot,
        ))
        .map_err(|e| e.to_string())?;
        if encoded.len() > 420 {
            return Err("Branch claim key exceeds 420 bytes: shorten key segments".into());
        }
        Ok(encoded)
    }

    pub fn parse_canonical(raw: &str) -> Result<Self, String> {
        if raw.len() > 420 {
            return Err("Branch claim key too long".into());
        }
        let (world, generation, volume, activation_slot): (String, u64, String, String) =
            serde_json::from_str(raw).map_err(|_| "Malformed branch claim key".to_string())?;
        let key = Self {
            world,
            generation,
            volume,
            activation_slot,
        };
        if key.canonical_string()? != raw {
            return Err("Non-canonical branch claim key".into());
        }
        Ok(key)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttemptId {
    pub key: String,
    pub admitted_by: String,
    pub attempt_seq: u64,
}

impl AttemptId {
    pub fn is_valid(&self) -> bool {
        self.attempt_seq >= 1
            && valid_key_segment(&self.admitted_by)
            && BranchClaimKey::parse_canonical(&self.key).is_ok()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdmissionReceipt {
    pub attempt: AttemptId,
    pub tick: u64,
    pub winner: String,
    pub from_value: i64,
    pub to_value: i64,
    pub gate: String,
    pub candidates: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FenceProof {
    Recovered,
    TerminalAbort,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryFence {
    pub attempt: AttemptId,
    pub authority: String,
    pub proof: FenceProof,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AdmissionStatus {
    Applied,
    Declined,
    Uncertain,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdmissionOutcome {
    pub status: AdmissionStatus,
    pub reason: String,
    pub receipt: Option<AdmissionReceipt>,
    pub prior: Option<AdmissionReceipt>,
}

/// Guest-safe redacted trace view: exposes status and reason only, hiding
/// winner identity and private receipts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicAdmissionView {
    pub status: AdmissionStatus,
    pub reason: String,
}

impl AdmissionOutcome {
    pub fn public_view(&self) -> PublicAdmissionView {
        PublicAdmissionView {
            status: self.status,
            reason: self.reason.clone(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InjectFault {
    None,
    AckOnly,
    BeforeCommit,
    LostReply,
}

/// Authoritative encounter admission ledger managing idempotent desired-state
/// setters, single-winner persistent claims, and read-only fenced recovery
///.
#[derive(Debug, Clone)]
pub struct AdmissionLedger {
    pub world: String,
    pub generation: u64,
    pub authority: String,
    pub readable: bool,
    pub credits: BTreeMap<String, i64>,
    pub gates: BTreeMap<String, bool>,
    pub claims: BTreeMap<String, AdmissionReceipt>,
    next_attempt: u64,
}

impl AdmissionLedger {
    pub fn new(world: impl Into<String>, generation: u64, authority: impl Into<String>) -> Self {
        Self {
            world: world.into(),
            generation: generation.max(1),
            authority: authority.into(),
            readable: true,
            credits: BTreeMap::new(),
            gates: BTreeMap::new(),
            claims: BTreeMap::new(),
            next_attempt: 0,
        }
    }

    pub fn mint_attempt(
        &mut self,
        volume: &str,
        activation_slot: &str,
    ) -> Result<AttemptId, String> {
        let key = BranchClaimKey {
            world: self.world.clone(),
            generation: self.generation,
            volume: volume.to_string(),
            activation_slot: activation_slot.to_string(),
        }
        .canonical_string()?;
        self.next_attempt += 1;
        Ok(AttemptId {
            key,
            admitted_by: self.authority.clone(),
            attempt_seq: self.next_attempt,
        })
    }

    /// Idempotent absolute setter (e.g. SetDoorOpen). Never writes a claim.
    pub fn set_desired_gate(&mut self, gate_id: &str, open: bool) -> AdmissionOutcome {
        let Some(current) = self.gates.get_mut(gate_id) else {
            return AdmissionOutcome {
                status: AdmissionStatus::Declined,
                reason: "missing-gate".to_string(),
                receipt: None,
                prior: None,
            };
        };
        if *current == open {
            return AdmissionOutcome {
                status: AdmissionStatus::Declined,
                reason: "already-in-desired-state".to_string(),
                receipt: None,
                prior: None,
            };
        }
        *current = open;
        AdmissionOutcome {
            status: AdmissionStatus::Applied,
            reason: "set-absolute-value".to_string(),
            receipt: None,
            prior: None,
        }
    }

    /// Authoritative single-winner relative award committed atomically with its
    /// claim receipt and target gate flag.
    #[allow(clippy::too_many_arguments)]
    pub fn admit_award(
        &mut self,
        volume: &str,
        activation_slot: &str,
        gate_id: &str,
        delta: i64,
        allowed_owners: &BTreeSet<String>,
        entrants: &[String],
        tick: u64,
        attempt: &AttemptId,
        fault: InjectFault,
    ) -> AdmissionOutcome {
        let Ok(expected_key) = (BranchClaimKey {
            world: self.world.clone(),
            generation: self.generation,
            volume: volume.to_string(),
            activation_slot: activation_slot.to_string(),
        })
        .canonical_string() else {
            return AdmissionOutcome {
                status: AdmissionStatus::Uncertain,
                reason: "no-trusted-lookup".to_string(),
                receipt: None,
                prior: None,
            };
        };
        if !attempt.is_valid()
            || attempt.admitted_by != self.authority
            || attempt.key != expected_key
        {
            return AdmissionOutcome {
                status: AdmissionStatus::Uncertain,
                reason: "wrong-activation-binding".to_string(),
                receipt: None,
                prior: None,
            };
        }
        if !self.readable {
            return AdmissionOutcome {
                status: AdmissionStatus::Uncertain,
                reason: "no-trusted-lookup".to_string(),
                receipt: None,
                prior: None,
            };
        }
        if fault == InjectFault::AckOnly {
            return AdmissionOutcome {
                status: AdmissionStatus::Uncertain,
                reason: "acknowledgment-only".to_string(),
                receipt: None,
                prior: None,
            };
        }
        if let Some(prior) = self.claims.get(&expected_key) {
            return AdmissionOutcome {
                status: AdmissionStatus::Declined,
                reason: "already-claimed".to_string(),
                receipt: None,
                prior: Some(prior.clone()),
            };
        }
        if !self.gates.contains_key(gate_id) {
            return AdmissionOutcome {
                status: AdmissionStatus::Declined,
                reason: "missing-gate".to_string(),
                receipt: None,
                prior: None,
            };
        }
        // Canonicalize entrants (dedupe + lexicographic sort) before selecting
        // first eligible durable owner. Seats without durable owner records fail.
        let candidates: Vec<String> = entrants
            .iter()
            .cloned()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let winner = candidates
            .iter()
            .find(|id| allowed_owners.contains(*id) && self.credits.contains_key(*id))
            .cloned();
        let Some(winner) = winner else {
            return AdmissionOutcome {
                status: AdmissionStatus::Declined,
                reason: "no-eligible-owner".to_string(),
                receipt: None,
                prior: None,
            };
        };
        if fault == InjectFault::BeforeCommit {
            return AdmissionOutcome {
                status: AdmissionStatus::Declined,
                reason: "known-no-commit".to_string(),
                receipt: None,
                prior: None,
            };
        }
        let from_value = self.credits[&winner];
        let to_value = from_value.saturating_add(delta);
        let receipt = AdmissionReceipt {
            attempt: attempt.clone(),
            tick,
            winner: winner.clone(),
            from_value,
            to_value,
            gate: gate_id.to_string(),
            candidates,
        };
        // Single whole-state commit for credits, gate flag and claim receipt.
        self.credits.insert(winner, to_value);
        self.gates.insert(gate_id.to_string(), true);
        self.claims.insert(expected_key, receipt.clone());

        if fault == InjectFault::LostReply {
            return AdmissionOutcome {
                status: AdmissionStatus::Uncertain,
                reason: "reply-lost".to_string(),
                receipt: None,
                prior: None,
            };
        }
        AdmissionOutcome {
            status: AdmissionStatus::Applied,
            reason: "committed".to_string(),
            receipt: Some(receipt),
            prior: None,
        }
    }

    /// Strictly read-only recovery of an uncertain admission attempt. Never
    /// dispatches, retries, or recalculates candidates.
    pub fn recover_pending(
        &self,
        pending: &AttemptId,
        fence: Option<&RecoveryFence>,
    ) -> AdmissionOutcome {
        if !pending.is_valid() {
            return AdmissionOutcome {
                status: AdmissionStatus::Uncertain,
                reason: "invalid-attempt".to_string(),
                receipt: None,
                prior: None,
            };
        }
        let Ok(parsed) = BranchClaimKey::parse_canonical(&pending.key) else {
            return AdmissionOutcome {
                status: AdmissionStatus::Uncertain,
                reason: "invalid-attempt".to_string(),
                receipt: None,
                prior: None,
            };
        };
        if !self.readable {
            return AdmissionOutcome {
                status: AdmissionStatus::Uncertain,
                reason: "no-trusted-lookup".to_string(),
                receipt: None,
                prior: None,
            };
        }
        if parsed.world != self.world || parsed.generation != self.generation {
            return AdmissionOutcome {
                status: AdmissionStatus::Uncertain,
                reason: "wrong-world-or-generation".to_string(),
                receipt: None,
                prior: None,
            };
        }
        if let Some(receipt) = self.claims.get(&pending.key) {
            if !receipt.attempt.is_valid() {
                return AdmissionOutcome {
                    status: AdmissionStatus::Uncertain,
                    reason: "no-fenced-proof-of-absence".to_string(),
                    receipt: None,
                    prior: None,
                };
            }
            if receipt.attempt == *pending {
                return AdmissionOutcome {
                    status: AdmissionStatus::Applied,
                    reason: "recovered-matching-receipt".to_string(),
                    receipt: Some(receipt.clone()),
                    prior: None,
                };
            }
            return AdmissionOutcome {
                status: AdmissionStatus::Declined,
                reason: "claimed-by-another-attempt".to_string(),
                receipt: None,
                prior: Some(receipt.clone()),
            };
        }
        let fenced = fence.is_some_and(|f| {
            f.authority == self.authority
                && f.attempt == *pending
                && match f.proof {
                    // Same writer cannot self-certify a recovered barrier.
                    FenceProof::Recovered => pending.admitted_by != self.authority,
                    // Exact-attempt terminal abort from the current writer.
                    FenceProof::TerminalAbort => pending.admitted_by == self.authority,
                }
        });
        if fenced {
            return AdmissionOutcome {
                status: AdmissionStatus::Declined,
                reason: "confirmed-absent-in-authority-state".to_string(),
                receipt: None,
                prior: None,
            };
        }
        AdmissionOutcome {
            status: AdmissionStatus::Uncertain,
            reason: "no-fenced-proof-of-absence".to_string(),
            receipt: None,
            prior: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn membership_reducer_unions_pieces_preserves_edit_dwell_and_rejects_duplicates() {
        let mut reducer = MembershipReducer::default();
        let a = SubjectLifetime::new("player-a", 1);
        let b = SubjectLifetime::new("player-b", 1);

        // Tick 1: activate with A inside quiet zone -> Seed (not Enter).
        let e1 = reducer
            .step(&MembershipFrame {
                epoch: 1,
                tick: 1,
                activate: Some(1),
                retire_epoch: false,
                paused: false,
                removed_subjects: vec![],
                retired_zones: vec![],
                zones: vec![ZoneSample {
                    zone_id: "arch".into(),
                    rev: 1,
                    sample_rev: 1,
                    complete: true,
                    dwell_ticks: 2,
                    start_policy: StartOccupancyPolicy::Quiet,
                    hits: vec![PieceHit {
                        subject: a.clone(),
                        piece_id: "p1".into(),
                        probe_id: "c1".into(),
                    }],
                }],
            })
            .unwrap();
        assert_eq!(e1.len(), 1);
        assert_eq!(e1[0].phase, MembershipPhase::Seed);
        assert!(!e1[0].dispatch);

        // Tick 2: B enters across two pieces -> single Enter; A leaves quietly (was unarmed).
        let e2 = reducer
            .step(&MembershipFrame {
                epoch: 1,
                tick: 2,
                activate: None,
                retire_epoch: false,
                paused: false,
                removed_subjects: vec![],
                retired_zones: vec![],
                zones: vec![ZoneSample {
                    zone_id: "arch".into(),
                    rev: 1,
                    sample_rev: 1,
                    complete: true,
                    dwell_ticks: 2,
                    start_policy: StartOccupancyPolicy::Quiet,
                    hits: vec![
                        PieceHit {
                            subject: b.clone(),
                            piece_id: "p1".into(),
                            probe_id: "c1".into(),
                        },
                        PieceHit {
                            subject: b.clone(),
                            piece_id: "p2".into(),
                            probe_id: "c2".into(),
                        },
                    ],
                }],
            })
            .unwrap();
        assert_eq!(e2.len(), 2);
        assert_eq!(e2[0].phase, MembershipPhase::Exit);
        assert!(!e2[0].dispatch);
        assert_eq!(e2[1].phase, MembershipPhase::Enter);
        assert!(e2[1].dispatch);

        // Paused tick preserves tick counter and dwell.
        assert!(
            reducer
                .step(&MembershipFrame {
                    epoch: 1,
                    tick: 99,
                    activate: None,
                    retire_epoch: false,
                    paused: true,
                    removed_subjects: vec![],
                    retired_zones: vec![],
                    zones: vec![],
                })
                .unwrap()
                .is_empty()
        );

        // Tick 3: atomic geometry edit (rev 1 -> 2) with B still inside -> Dwell fires!
        let e3 = reducer
            .step(&MembershipFrame {
                epoch: 1,
                tick: 3,
                activate: None,
                retire_epoch: false,
                paused: false,
                removed_subjects: vec![],
                retired_zones: vec![],
                zones: vec![ZoneSample {
                    zone_id: "arch".into(),
                    rev: 2,
                    sample_rev: 2,
                    complete: true,
                    dwell_ticks: 2,
                    start_policy: StartOccupancyPolicy::Quiet,
                    hits: vec![PieceHit {
                        subject: b.clone(),
                        piece_id: "p2".into(),
                        probe_id: "c9".into(),
                    }],
                }],
            })
            .unwrap();
        assert_eq!(e3.len(), 1);
        assert_eq!(e3[0].phase, MembershipPhase::Dwell);
        assert!(e3[0].dispatch);

        // Tick 4: omitted active zone emits Unavailable (no synthetic Exit).
        let e4 = reducer
            .step(&MembershipFrame {
                epoch: 1,
                tick: 4,
                activate: None,
                retire_epoch: false,
                paused: false,
                removed_subjects: vec![],
                retired_zones: vec![],
                zones: vec![],
            })
            .unwrap();
        assert_eq!(e4.len(), 1);
        assert_eq!(e4[0].phase, MembershipPhase::Unavailable);
        assert!(!e4[0].dispatch);

        // Duplicate zone envelopes rejected before mutation.
        let dup = reducer.step(&MembershipFrame {
            epoch: 1,
            tick: 5,
            activate: None,
            retire_epoch: false,
            paused: false,
            removed_subjects: vec![],
            retired_zones: vec![],
            zones: vec![
                ZoneSample {
                    zone_id: "arch".into(),
                    rev: 2,
                    sample_rev: 2,
                    complete: true,
                    dwell_ticks: 2,
                    start_policy: StartOccupancyPolicy::Quiet,
                    hits: vec![],
                },
                ZoneSample {
                    zone_id: "arch".into(),
                    rev: 2,
                    sample_rev: 2,
                    complete: true,
                    dwell_ticks: 2,
                    start_policy: StartOccupancyPolicy::Quiet,
                    hits: vec![],
                },
            ],
        });
        assert!(matches!(
            dup,
            Err(MembershipError::DuplicateZoneEnvelope(_))
        ));
    }

    #[test]
    fn prefab_slot_compiler_and_shadow_rehearsal_isolate_copies_and_root() {
        // two airlocks with identical display names + root path `""`.
        let make_airlock = |world: &str, root: &str, door_id: &str, lamp_id: &str| {
            PrefabInstanceSnapshot::from_members(
                world,
                root,
                vec![
                    InstanceMember {
                        scene_actor_id: root.into(),
                        member_path: String::new(),
                        kind: SlotKind::AudioCue,
                        display_name: "Airlock".into(),
                    },
                    InstanceMember {
                        scene_actor_id: door_id.into(),
                        member_path: "door".into(),
                        kind: SlotKind::Door,
                        display_name: "Airlock door".into(),
                    },
                    InstanceMember {
                        scene_actor_id: lamp_id.into(),
                        member_path: "lamp".into(),
                        kind: SlotKind::Light,
                        display_name: "Status lamp".into(),
                    },
                ],
            )
            .unwrap()
        };
        let a = make_airlock("w1", "inst-a", "door-a", "lamp-a");
        let b = make_airlock("w1", "inst-b", "door-b", "lamp-b");
        let actions = vec![
            EncounterActionSpec {
                action_id: "open".into(),
                target_scope: TargetBindingScope::LocalMember,
                target_member: "door".into(),
                target_kind: SlotKind::Door,
                effect: EncounterEffectKind::SetDoorOpen,
                ..Default::default()
            },
            EncounterActionSpec {
                action_id: "chime".into(),
                target_scope: TargetBindingScope::LocalMember,
                target_member: String::new(), // Root member path!
                target_kind: SlotKind::AudioCue,
                effect: EncounterEffectKind::PlayLocalCue,
                cue: "unlock".into(),
                ..Default::default()
            },
        ];
        let compiled_a =
            compile_instance_actions(&a, "inst-a", &actions, &BTreeMap::new()).unwrap();
        let compiled_b =
            compile_instance_actions(&b, "inst-b", &actions, &BTreeMap::new()).unwrap();
        assert_eq!(compiled_a[0].scene_actor_id, "door-a");
        assert_eq!(compiled_b[0].scene_actor_id, "door-b");
        assert_eq!(compiled_a[1].scene_actor_id, "inst-a");
        assert_eq!(compiled_b[1].scene_actor_id, "inst-b");

        // Shadow rehearsal leaves live counters completely untouched and is tamper-proof.
        let mut host = ShadowRehearsalHost::default();
        host.live_counters.insert(compiled_b[0].key.clone(), 0);
        let session = host.open(&b, "inst-b", &actions, &BTreeMap::new()).unwrap();
        let (mut trace1, counts1) = host.test(session).unwrap();
        assert_eq!(trace1.len(), 2);
        assert_eq!(counts1[&trace1[0].shadow_target], 1);
        assert_eq!(host.live_counters[&compiled_b[0].key], 0);
        // Mutating returned trace does not retarget subsequent tests.
        trace1[0].shadow_target = compiled_b[0].key.clone();
        let (trace2, counts2) = host.test(session).unwrap();
        assert_eq!(counts2[&trace2[0].shadow_target], 2);
        assert_eq!(host.live_counters[&compiled_b[0].key], 0);
        // Advancing epoch invalidates open shadow session.
        host.advance_epoch();
        assert!(host.test(session).is_err());
    }

    #[test]
    fn encounter_evaluator_rejects_contradictions_and_preserves_latch_on_false_condition() {
        let mut live = EncounterEvaluator::new(
            "w1",
            1,
            EvalMode::Live,
            BTreeSet::from(["room-a".into(), "room-b".into()]),
            BTreeMap::from([
                ("room-a".into(), "door-a".into()),
                ("room-b".into(), "door-b".into()),
            ]),
        );
        // Contradictory sample rejects whole batch without advancing seq.
        let bad = live.evaluate(
            &EvalContext {
                is_owner: true,
                world_id: "w1".into(),
                epoch: 1,
                tick: 1,
                mode: EvalMode::Live,
            },
            &[
                EvalRecord {
                    record_id: "r1".into(),
                    instance_id: "room-a".into(),
                    subject_id: "s1".into(),
                    condition_ok: true,
                },
                EvalRecord {
                    record_id: "r2".into(),
                    instance_id: "room-a".into(),
                    subject_id: "s1".into(),
                    condition_ok: false,
                },
            ],
        );
        assert!(!bad.admitted);
        assert_eq!(bad.trace[0].code, EvalTraceCode::ContradictorySample);
        assert_eq!(live.seq, 0);

        // False condition does not consume room-a's once latch.
        let deny = live.evaluate(
            &EvalContext {
                is_owner: true,
                world_id: "w1".into(),
                epoch: 1,
                tick: 1,
                mode: EvalMode::Live,
            },
            &[EvalRecord {
                record_id: "r1".into(),
                instance_id: "room-a".into(),
                subject_id: "s1".into(),
                condition_ok: false,
            }],
        );
        assert!(deny.admitted);
        assert_eq!(deny.trace[0].code, EvalTraceCode::ConditionFalse);
        assert!(deny.effects.is_empty());

        // Fixing condition fires exactly once across two simultaneous entrants.
        let ok = live.evaluate(
            &EvalContext {
                is_owner: true,
                world_id: "w1".into(),
                epoch: 1,
                tick: 2,
                mode: EvalMode::Live,
            },
            &[
                EvalRecord {
                    record_id: "r2".into(),
                    instance_id: "room-a".into(),
                    subject_id: "s2".into(),
                    condition_ok: true,
                },
                EvalRecord {
                    record_id: "r1".into(),
                    instance_id: "room-a".into(),
                    subject_id: "s1".into(),
                    condition_ok: true,
                },
            ],
        );
        assert_eq!(ok.effects.len(), 1);
        assert_eq!(ok.trace[0].code, EvalTraceCode::IntentIssued);
        assert_eq!(ok.trace[1].code, EvalTraceCode::AlreadyIssued);
        // Mode isolation: Test session rejected on Live owner.
        let wrong_mode = live.evaluate(
            &EvalContext {
                is_owner: true,
                world_id: "w1".into(),
                epoch: 1,
                tick: 3,
                mode: EvalMode::Test,
            },
            &[],
        );
        assert!(!wrong_mode.admitted);
    }

    #[test]
    fn admission_ledger_handles_single_winner_lost_reply_and_fenced_recovery() {
        let mut ledger = AdmissionLedger::new("w1", 1, "auth-1");
        ledger.credits.insert("owner-a".into(), 0);
        ledger.credits.insert("owner-b".into(), 0);
        ledger.gates.insert("north-lift".into(), false);
        let allowed = BTreeSet::from(["owner-a".into(), "owner-b".into()]);

        // Guest seat without durable owner record is declined.
        let a0 = ledger.mint_attempt("vol-1", "salvage").unwrap();
        let guest = ledger.admit_award(
            "vol-1",
            "salvage",
            "north-lift",
            1,
            &allowed,
            &["guest-seat-2".into()],
            5,
            &a0,
            InjectFault::None,
        );
        assert_eq!(guest.status, AdmissionStatus::Declined);
        assert_eq!(guest.reason, "no-eligible-owner");

        // Two simultaneous attempts share one claim key; abort of first does not settle second.
        let a1 = ledger.mint_attempt("vol-1", "salvage").unwrap();
        let a2 = ledger.mint_attempt("vol-1", "salvage").unwrap();
        let ack = ledger.admit_award(
            "vol-1",
            "salvage",
            "north-lift",
            1,
            &allowed,
            &["owner-b".into(), "owner-a".into()],
            8,
            &a1,
            InjectFault::AckOnly,
        );
        assert_eq!(ack.status, AdmissionStatus::Uncertain);
        // Same writer cannot self-certify Recovered fence.
        let bad_fence = RecoveryFence {
            attempt: a1.clone(),
            authority: "auth-1".into(),
            proof: FenceProof::Recovered,
        };
        assert_eq!(
            ledger.recover_pending(&a1, Some(&bad_fence)).status,
            AdmissionStatus::Uncertain
        );
        // Exact terminal abort settles a1, leaving a2 Uncertain.
        let abort_a1 = RecoveryFence {
            attempt: a1.clone(),
            authority: "auth-1".into(),
            proof: FenceProof::TerminalAbort,
        };
        assert_eq!(
            ledger.recover_pending(&a1, Some(&abort_a1)).status,
            AdmissionStatus::Declined
        );
        assert_eq!(
            ledger.recover_pending(&a2, Some(&abort_a1)).status,
            AdmissionStatus::Uncertain
        );

        // Lost reply after commit: recovery resolves Applied for a2 (winner = owner-a),
        // and Declined (claimed-by-another-attempt) for a1.
        let lost = ledger.admit_award(
            "vol-1",
            "salvage",
            "north-lift",
            1,
            &allowed,
            &["owner-b".into(), "owner-a".into()],
            9,
            &a2,
            InjectFault::LostReply,
        );
        assert_eq!(lost.status, AdmissionStatus::Uncertain);
        let rec2 = ledger.recover_pending(&a2, None);
        assert_eq!(rec2.status, AdmissionStatus::Applied);
        assert_eq!(rec2.receipt.as_ref().unwrap().winner, "owner-a");
        assert_eq!(rec2.public_view().reason, "recovered-matching-receipt");
        let rec1 = ledger.recover_pending(&a1, None);
        assert_eq!(rec1.status, AdmissionStatus::Declined);
        assert_eq!(rec1.reason, "claimed-by-another-attempt");
        // Idempotent desired gate setter does not touch claims.
        let noop = ledger.set_desired_gate("north-lift", true);
        assert_eq!(noop.status, AdmissionStatus::Declined);
        assert_eq!(noop.reason, "already-in-desired-state");
    }
}
