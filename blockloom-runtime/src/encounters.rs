//! Authoritative Encounter Zones runtime service.
//!
//! Registered inside `simulation::add_simulation` gated by `is_authority` so
//! it executes once on the authoritative simulation world (integrated server
//! or direct plugin host). Samples `PhysicsPose` in `FixedPostUpdate`, reduces
//! logical-union membership and dwell through `MembershipReducer`, and delivers
//! effects at tick N+1 through `PrefabSlotCompiler`, `EncounterEvaluator`, and
//! `AdmissionLedger`. Shadow rehearsal stays strictly disjoint from live state.

use crate::engine::{ActorId, CustomComponents, Dimension, Engine, PendingEffects, PhysicsPose};
use crate::simulation::{SimStep, is_authority};
use bevy::prelude::*;
use blockloom_core::encounter::{
    AdmissionLedger, AdmissionReceipt, AdmissionStatus, AttemptId, BranchClaimKey,
    EncounterConditionKind, EncounterEffectKind, EncounterEvaluator, EncounterTrigger,
    EncounterZoneSpec, EntrantFilter, EvalContext, EvalMode, EvalRecord, EvalTraceCode,
    InjectFault, MembershipFrame, MembershipPhase, MembershipReducer, PieceHit,
    PrefabInstanceSnapshot, RepeatScope, ShadowRehearsalHost, SlotKind, SubjectLifetime,
    ZoneSample, compile_instance_actions,
};
use blockloom_core::physics::motor::MotorOwner;
use blockloom_core::prefab;
use blockloom_core::scene::Mode;
use blockloom_core::sound::SoundBus;
use blockloom_core::value::Evaluated;
use blockloom_core::vm::Effect;
use blockloom_protocol::{EncounterTraceEntry, RuntimeMessage};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

const TRACE_CAP: usize = 128;

#[derive(Debug, Clone)]
pub struct PendingEncounterDelivery {
    pub epoch: u64,
    pub sample_tick: u64,
    pub zone_id: String,
    pub zone_actor_id: String,
    pub rule_revision: u64,
    pub subject: SubjectLifetime,
    pub phase: MembershipPhase,
}

/// Authoritative encounter simulation state. Cleared/advanced by epoch rather
/// than tying to `contact_ticks` or `scene_serial`.
#[derive(Resource, Default)]
pub struct EncounterRuntime {
    pub epoch: u64,
    pub tick: u64,
    /// Latched in `FixedUpdate` before `finish_step` re-pauses editor `Step`.
    pub tick_simulated: bool,
    /// Tracks `engine.scene_serial` so scene switches advance the encounter epoch.
    last_scene_serial: u64,
    subject_gens: HashMap<String, u64>,
    next_subject_gen: u64,
    /// Zones observed on the previous tick so despawned zones retire cleanly.
    known_zones: HashSet<String>,
    /// `OncePerRun` zones that have already fired during the current run
    /// (persists across mid-run scene switches; cleared on `begin_epoch`).
    run_issued_zones: HashSet<String>,
    pub reducer: MembershipReducer,
    pub evaluators: HashMap<String, EncounterEvaluator>,
    pub shadow_host: ShadowRehearsalHost,
    pub pending: Vec<PendingEncounterDelivery>,
    /// At-most-one presentation cue per `(epoch, zone_action, tick_key)` activation.
    pub emitted_cues: HashSet<(u64, String, u64)>,
    pub trace: Vec<EncounterTraceEntry>,
    /// Monotonic revision bumped whenever `trace` changes.
    pub trace_revision: u64,
    pub last_live_cues: Vec<(String, String)>,
}

impl EncounterRuntime {
    /// Starts a fresh monotonic encounter epoch for a new run (on Play/Start).
    /// Clears run-scoped latches, trace history and cue diagnostics.
    pub fn begin_epoch(&mut self) {
        self.run_issued_zones.clear();
        self.last_live_cues.clear();
        if !self.trace.is_empty() {
            self.trace.clear();
            self.trace_revision = self.trace_revision.wrapping_add(1);
        }
        self.advance_scene_epoch();
    }

    /// Advances the membership epoch across a mid-run scene switch without
    /// forgetting `OncePerRun` zones that already fired in this run.
    pub fn advance_scene_epoch(&mut self) {
        self.epoch += 1;
        self.tick = 0;
        self.tick_simulated = false;
        self.subject_gens.clear();
        self.known_zones.clear();
        self.evaluators.clear();
        self.pending.clear();
        self.emitted_cues.clear();
        self.shadow_host.advance_epoch();
        // Activate the new epoch on the reducer at its next tick.
        let _ = self.reducer.step(&MembershipFrame {
            epoch: self.epoch,
            tick: 0,
            activate: Some(self.epoch),
            retire_epoch: false,
            paused: true,
            removed_subjects: Vec::new(),
            retired_zones: Vec::new(),
            zones: Vec::new(),
        });
    }

    fn record_live_cue(&mut self, actor: String, cue: String) {
        if self.last_live_cues.len() >= TRACE_CAP {
            let drop = self.last_live_cues.len() + 1 - TRACE_CAP;
            self.last_live_cues.drain(..drop);
        }
        self.last_live_cues.push((actor, cue));
    }

    fn subject_lifetime(&mut self, actor_id: &str) -> SubjectLifetime {
        let generation = *self
            .subject_gens
            .entry(actor_id.to_string())
            .or_insert_with(|| {
                self.next_subject_gen += 1;
                self.next_subject_gen
            });
        SubjectLifetime::new(actor_id, generation)
    }

    fn push_trace(&mut self, entry: EncounterTraceEntry) {
        if self.trace.len() >= TRACE_CAP {
            let drop = self.trace.len() + 1 - TRACE_CAP;
            self.trace.drain(..drop);
        }
        self.trace.push(entry);
        self.trace_revision = self.trace_revision.wrapping_add(1);
    }

    /// Guest-safe redacted trace (hides winner identity and private details).
    #[allow(dead_code)]
    pub fn redacted_trace(&self) -> Vec<EncounterTraceEntry> {
        self.trace
            .iter()
            .map(|row| EncounterTraceEntry {
                winner: None,
                subject: None,
                ..row.clone()
            })
            .collect()
    }
}

fn sanitize_claim_segment(raw: &str, fallback: &str) -> String {
    let mut out: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '-') {
                c
            } else {
                '_'
            }
        })
        .take(128)
        .collect();
    if out.is_empty() {
        out = fallback.to_string();
    }
    out
}

/// Persistent authoritative admission ledger. Intentionally NOT
/// cleared by `forget_on_rebuild` so saved-world claims persist across rebuilds
/// and across restarts via `SaveData` keyed by `(project, branch, slot)`.
#[derive(Resource)]
pub struct EncounterLedgerResource {
    pub ledger: AdmissionLedger,
    save_key: (String, Option<String>, String, u64),
    /// Epoch/save-serial pair for which persisted saved-world door/light states
    /// have already been applied to the active scene.
    applied_world_state: (u64, u64),
}

impl Default for EncounterLedgerResource {
    fn default() -> Self {
        Self {
            ledger: AdmissionLedger::new("world", 1, "local-authority"),
            save_key: (String::new(), None, String::new(), 0),
            applied_world_state: (0, u64::MAX),
        }
    }
}

impl EncounterLedgerResource {
    pub fn sync_from_engine(&mut self, engine: &Engine) {
        let key = (
            engine.project.id.clone(),
            engine.save_branch.clone(),
            engine.save_slot.clone(),
            engine.save_serial,
        );
        if self.save_key == key {
            return;
        }
        let branch_tag = engine.save_branch.as_deref().unwrap_or("author");
        let slot_tag = if engine.save_slot.is_empty() {
            "default"
        } else {
            engine.save_slot.as_str()
        };
        let world_scope = sanitize_claim_segment(
            &format!("{}:{branch_tag}:{slot_tag}", engine.project.id),
            "world",
        );
        let mut ledger = AdmissionLedger::new(world_scope, 1, "local-authority");
        ledger.credits = engine.save_data.encounter_credits.clone();
        ledger.gates = engine.save_data.encounter_gates.clone();
        for (claim_key, receipt) in &engine.save_data.encounter_claims {
            if BranchClaimKey::parse_canonical(claim_key).is_ok() {
                ledger.claims.insert(claim_key.clone(), receipt.clone());
            }
        }
        self.ledger = ledger;
        self.save_key = key;
        self.applied_world_state = (0, u64::MAX);
    }

    fn persist_to_engine(&self, engine: &mut Engine) {
        engine.save_data.encounter_credits = self.ledger.credits.clone();
        engine.save_data.encounter_claims = self.ledger.claims.clone();
        #[cfg(target_arch = "wasm32")]
        {
            if let Err(message) = crate::world::persist_save_data(engine) {
                crate::bridge::send(&RuntimeMessage::Error {
                    actor: String::new(),
                    message: format!("Couldn't save encounter state: {message}"),
                });
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        if !engine.save_path.as_os_str().is_empty()
            && let Err(message) = crate::world::persist_save_data(engine)
        {
            crate::bridge::send(&RuntimeMessage::Error {
                actor: String::new(),
                message: format!("Couldn't save encounter state: {message}"),
            });
        }
    }
}

pub fn register_simulation(app: &mut App) {
    app.init_resource::<EncounterRuntime>()
        .init_resource::<EncounterLedgerResource>()
        .add_systems(
            FixedUpdate,
            latch_simulated
                .in_set(SimStep::Sample)
                .in_set(crate::world::SimulationSet)
                .run_if(is_authority),
        )
        .add_systems(
            FixedUpdate,
            deliver_encounters
                .in_set(SimStep::Verbs)
                .in_set(crate::world::SimulationSet)
                .run_if(is_authority),
        )
        .add_systems(
            FixedPostUpdate,
            sample_encounters
                .after(crate::dim2::record_poses)
                .after(crate::dim3::record_poses)
                .after(crate::dim2::track_contacts)
                .after(crate::dim3::track_contacts)
                .run_if(is_authority),
        );
}

/// Latches whether this fixed tick actually simulated, before `finish_step`
/// re-pauses after an editor `Step`.
fn latch_simulated(engine: NonSend<Engine>, mut runtime: ResMut<EncounterRuntime>) {
    if runtime.last_scene_serial != engine.scene_serial {
        runtime.last_scene_serial = engine.scene_serial;
        if runtime.epoch > 0 {
            runtime.advance_scene_epoch();
        }
    }
    let simulated = engine.running && !engine.paused && !engine.rebuild;
    if simulated && runtime.epoch == 0 {
        runtime.begin_epoch();
    }
    runtime.tick_simulated = simulated;
}

fn subject_eligible(engine: &Engine, actor_id: &str, filter: EntrantFilter, named: &str) -> bool {
    let Some(actor) = engine.actor(actor_id) else {
        return false;
    };
    if actor.components.encounter_zone().is_some() {
        return false;
    }
    match filter {
        EntrantFilter::AnyActor => true,
        EntrantFilter::PlayersOnly => {
            actor
                .components
                .character_motor()
                .is_some_and(|m| m.owner == MotorOwner::Player)
                || actor.components.character_controller().is_some()
                || actor.name.eq_ignore_ascii_case("player")
                || actor.name.to_ascii_lowercase().starts_with("player ")
        }
        EntrantFilter::Named => {
            !named.trim().is_empty() && actor.name.eq_ignore_ascii_case(named.trim())
        }
    }
}

fn eval_condition(engine: &Engine, spec: &EncounterZoneSpec) -> bool {
    match spec.condition {
        EncounterConditionKind::Always => true,
        EncounterConditionKind::GlobalVarTruthy => {
            let name = spec.condition_var.trim();
            if name.is_empty() {
                return false;
            }
            engine.variables.read("", name).as_bool()
        }
        EncounterConditionKind::GlobalVarEquals => {
            let name = spec.condition_var.trim();
            if name.is_empty() {
                return false;
            }
            engine
                .variables
                .read("", name)
                .as_text()
                .eq_ignore_ascii_case(spec.condition_value.trim())
        }
    }
}

fn instance_root_of(engine: &Engine, actor_id: &str) -> String {
    let Some(actor) = engine.actor(actor_id) else {
        return actor_id.to_string();
    };
    match prefab::link(actor) {
        Some(link) if !link.instance.is_empty() => link.instance.clone(),
        _ => actor_id.to_string(),
    }
}

fn snapshot_for_actor(
    engine: &Engine,
    world_scope: &str,
    zone_actor_id: &str,
) -> Result<PrefabInstanceSnapshot, String> {
    let root = instance_root_of(engine, zone_actor_id);
    let mut actors: Vec<blockloom_core::project::Actor> = engine.project.actors.clone();
    // exclude runtime clones so cloning a prefab member never collides
    // with the original instance's `member_path`.
    actors.extend(
        engine
            .spawned
            .values()
            .filter(|a| !engine.clones.contains_key(&a.id))
            .cloned(),
    );
    let snap = prefab::instance_member_snapshot(world_scope, &actors, &root)?;
    if snap.members.is_empty() {
        // Standalone non-prefab actor: expose itself at root path `""`.
        if let Some(actor) = engine.actor(zone_actor_id) {
            return PrefabInstanceSnapshot::from_members(
                world_scope,
                zone_actor_id,
                vec![blockloom_core::encounter::InstanceMember {
                    scene_actor_id: actor.id.clone(),
                    member_path: String::new(),
                    kind: prefab::infer_slot_kind(actor),
                    display_name: actor.name.clone(),
                }],
            );
        }
    }
    Ok(snap)
}

/// Samples all active `EncounterZone` oriented boxes from post-step
/// `PhysicsPose`s and feeds `MembershipReducer`.
pub(crate) fn sample_encounters(
    engine: NonSend<Engine>,
    dimension: Res<Dimension>,
    mut runtime: ResMut<EncounterRuntime>,
    actors: Query<(&ActorId, &PhysicsPose)>,
) {
    if !runtime.tick_simulated || engine.rebuild {
        return;
    }
    runtime.tick_simulated = false;
    if runtime.epoch == 0 {
        runtime.begin_epoch();
    }

    // Check for active zones before collecting poses so projects without
    // Encounter Zones pay zero per-tick HashMap or transform-copy cost.
    let mut zone_actors: Vec<(
        String,
        String,
        blockloom_core::encounter::EncounterBounds,
        EncounterZoneSpec,
    )> = Vec::new();
    for id in engine.actor_ids() {
        let Some(actor) = engine.actor(id) else {
            continue;
        };
        let Some((bounds, spec, zone_id)) = actor.components.encounter_zone() else {
            continue;
        };
        if !spec.enabled || zone_id.is_empty() {
            continue;
        }
        zone_actors.push((
            id.to_string(),
            zone_id.to_string(),
            bounds.clone(),
            spec.clone(),
        ));
    }

    let active_zone_ids: HashSet<String> = zone_actors.iter().map(|z| z.1.clone()).collect();
    let mut retired_zones: Vec<String> = runtime
        .known_zones
        .iter()
        .filter(|id| !active_zone_ids.contains(*id))
        .cloned()
        .collect();
    retired_zones.sort();
    runtime.known_zones = active_zone_ids;

    if zone_actors.is_empty() && retired_zones.is_empty() && runtime.pending.is_empty() {
        return;
    }

    let mut poses: HashMap<String, Transform> = HashMap::new();
    for (id, pose) in &actors {
        poses.insert(id.0.clone(), pose.0);
    }

    // Track subjects that despawned since last tick so removals suppress exit dispatch.
    let mut removed_subjects = Vec::new();
    let gone: Vec<String> = runtime
        .subject_gens
        .keys()
        .filter(|id| !poses.contains_key(*id))
        .cloned()
        .collect();
    for id in gone {
        if let Some(generation) = runtime.subject_gens.remove(&id) {
            removed_subjects.push(SubjectLifetime::new(id, generation));
        }
    }

    zone_actors.sort_by(|a, b| a.1.cmp(&b.1));

    let flat_2d = dimension.0 == Mode::TwoD;
    let mut samples = Vec::with_capacity(zone_actors.len());
    let mut zone_meta: HashMap<String, (String, EncounterZoneSpec)> = HashMap::new();

    for (zone_actor_id, zone_id, bounds, spec) in zone_actors {
        let Some(zone_pose) = poses.get(&zone_actor_id) else {
            continue;
        };
        let mut hits = Vec::new();
        for (subject_id, subject_pose) in &poses {
            if !subject_eligible(&engine, subject_id, spec.entrant_filter, &spec.entrant_name) {
                continue;
            }
            let pieces = bounds.contains_world_point(
                zone_pose.translation.to_array(),
                zone_pose.rotation.to_array(),
                zone_pose.scale.to_array(),
                subject_pose.translation.to_array(),
                flat_2d,
            );
            if pieces.is_empty() {
                continue;
            }
            let lifetime = runtime.subject_lifetime(subject_id);
            for piece_id in pieces {
                hits.push(PieceHit {
                    subject: lifetime.clone(),
                    piece_id,
                    probe_id: "origin".to_string(),
                });
            }
        }
        samples.push(ZoneSample {
            zone_id: zone_id.clone(),
            rev: spec.rule_revision,
            sample_rev: spec.rule_revision,
            complete: true,
            dwell_ticks: if spec.trigger == EncounterTrigger::Dwell {
                spec.dwell_ticks.max(1)
            } else {
                1
            },
            start_policy: spec.start_policy,
            hits,
        });
        zone_meta.insert(zone_id, (zone_actor_id, spec));
    }

    runtime.tick += 1;
    let frame = MembershipFrame {
        epoch: runtime.epoch,
        tick: runtime.tick,
        activate: None,
        retire_epoch: false,
        paused: false,
        removed_subjects,
        retired_zones,
        zones: samples,
    };

    let Ok(events) = runtime.reducer.step(&frame) else {
        return;
    };

    for event in events {
        let Some((zone_actor_id, spec)) = zone_meta.get(&event.zone_id) else {
            continue;
        };
        let trigger_matches = match spec.trigger {
            EncounterTrigger::Enter => event.phase == MembershipPhase::Enter,
            EncounterTrigger::Exit => event.phase == MembershipPhase::Exit,
            EncounterTrigger::Dwell => event.phase == MembershipPhase::Dwell,
        };
        if event.dispatch
            && trigger_matches
            && let Some(subject) = event.subject
        {
            runtime.pending.push(PendingEncounterDelivery {
                epoch: event.epoch,
                sample_tick: event.tick,
                zone_id: event.zone_id,
                zone_actor_id: zone_actor_id.clone(),
                rule_revision: spec.rule_revision,
                subject,
                phase: event.phase,
            });
        }
    }
}

/// Delivers tick N's settled encounter memberships at tick N+1 after
/// revalidating epoch, rule revision, local prefab bindings and admission
/// policy.
fn deliver_encounters(
    mut engine: NonSendMut<Engine>,
    mut runtime: ResMut<EncounterRuntime>,
    mut ledger_res: ResMut<EncounterLedgerResource>,
    mut effects: ResMut<PendingEffects>,
    mut custom: Query<&mut CustomComponents>,
) {
    if !engine.running || engine.paused {
        return;
    }
    ledger_res.sync_from_engine(&engine);
    let epoch = runtime.epoch;
    // Re-apply persisted OncePerSavedWorld door states and light colors once
    // per epoch/save-slot so doors stay open after restarting a saved world.
    let state_tag = (epoch, engine.save_serial);
    if !engine.rebuild && ledger_res.applied_world_state != state_tag {
        for (actor_id, &open) in &engine.save_data.encounter_gates {
            if let Some(&entity) = engine.entities.get(actor_id)
                && let Ok(mut comps) = custom.get_mut(entity)
            {
                comps
                    .0
                    .entry("Door".to_string())
                    .or_default()
                    .insert("open".to_string(), Evaluated::Bool(open));
                effects.0.push(Effect::SetComponentField {
                    actor: actor_id.clone(),
                    component: "Door".into(),
                    field: "open".into(),
                    value: Evaluated::Bool(open),
                });
            }
            ledger_res.ledger.gates.insert(actor_id.clone(), open);
        }
        for (actor_id, color) in &engine.save_data.encounter_light_colors {
            if engine.entities.contains_key(actor_id) {
                effects.0.push(Effect::SetLightColor {
                    actor: actor_id.clone(),
                    color: color.clone(),
                });
            }
        }
        ledger_res.applied_world_state = state_tag;
    }
    if runtime.pending.is_empty() {
        return;
    }
    let deliveries = std::mem::take(&mut runtime.pending);

    // Group simultaneous deliveries by zone_id so two entrants in the same
    // tick are arbitrated deterministically in one batch.
    let mut by_zone: BTreeMap<String, Vec<PendingEncounterDelivery>> = BTreeMap::new();
    for item in deliveries {
        if item.epoch != epoch {
            continue;
        }
        by_zone.entry(item.zone_id.clone()).or_default().push(item);
    }

    for (zone_id, batch) in by_zone {
        let Some(first) = batch.first() else {
            continue;
        };
        let zone_actor_id = first.zone_actor_id.clone();
        let sample_tick = first.sample_tick;
        let phase_str = format!("{:?}", first.phase).to_lowercase();
        let Some(zone_actor) = engine.actor(&zone_actor_id) else {
            continue;
        };
        let Some((_, spec, live_zone_id)) = zone_actor.components.encounter_zone() else {
            continue;
        };
        if !spec.enabled || live_zone_id != zone_id || spec.rule_revision != first.rule_revision {
            continue;
        }
        let spec = spec.clone();
        let condition_ok = eval_condition(&engine, &spec);

        let snap = match snapshot_for_actor(&engine, &engine.project.id, &zone_actor_id) {
            Ok(s) => s,
            Err(why) => {
                runtime.push_trace(EncounterTraceEntry {
                    tick: sample_tick,
                    zone_id: zone_id.clone(),
                    zone_actor: zone_actor_id,
                    zone_label: spec.label,
                    mode: "live".into(),
                    phase: phase_str,
                    status: "declined".into(),
                    reason: format!("missing-local-target: {why}"),
                    subject: Some(first.subject.actor_id.clone()),
                    target: None,
                    winner: None,
                });
                continue;
            }
        };

        let compiled = match compile_instance_actions(
            &snap,
            &zone_actor_id,
            &spec.actions,
            &BTreeMap::new(),
        ) {
            Ok(actions) => actions,
            Err(err) => {
                runtime.push_trace(EncounterTraceEntry {
                    tick: sample_tick,
                    zone_id: zone_id.clone(),
                    zone_actor: zone_actor_id,
                    zone_label: spec.label,
                    mode: "live".into(),
                    phase: phase_str,
                    status: "declined".into(),
                    reason: format!("missing-local-target: {err}"),
                    subject: Some(first.subject.actor_id.clone()),
                    target: None,
                    winner: None,
                });
                continue;
            }
        };

        // Include every distinct resolved target actor in the summary.
        let target_summary = if compiled.is_empty() {
            zone_actor_id.clone()
        } else {
            let mut unique = Vec::new();
            for action in &compiled {
                if !unique.contains(&action.scene_actor_id) {
                    unique.push(action.scene_actor_id.clone());
                }
            }
            unique.join(", ")
        };

        // For OncePerSavedWorld zones, check durable claims stored in the
        // active save slot before firing any effect.
        let saved_claim_key = if spec.repeat_scope == RepeatScope::OncePerSavedWorld {
            let vol = sanitize_claim_segment(&zone_id, "zone");
            let slot = sanitize_claim_segment(&spec.activation_slot, "default");
            BranchClaimKey {
                world: ledger_res.ledger.world.clone(),
                generation: ledger_res.ledger.generation,
                volume: vol,
                activation_slot: slot,
            }
            .canonical_string()
            .ok()
        } else {
            None
        };
        if let Some(ref key) = saved_claim_key
            && ledger_res.ledger.claims.contains_key(key)
        {
            runtime.push_trace(EncounterTraceEntry {
                tick: sample_tick,
                zone_id: zone_id.clone(),
                zone_actor: zone_actor_id,
                zone_label: spec.label,
                mode: "live".into(),
                phase: phase_str,
                status: "declined".into(),
                reason: "already-claimed".into(),
                subject: Some(first.subject.actor_id.clone()),
                target: Some(target_summary),
                winner: ledger_res.ledger.claims.get(key).map(|r| r.winner.clone()),
            });
            continue;
        }
        if spec.repeat_scope == RepeatScope::OncePerRun
            && runtime.run_issued_zones.contains(&zone_id)
        {
            runtime.push_trace(EncounterTraceEntry {
                tick: sample_tick,
                zone_id: zone_id.clone(),
                zone_actor: zone_actor_id,
                zone_label: spec.label,
                mode: "live".into(),
                phase: phase_str,
                status: "declined".into(),
                reason: "already-issued".into(),
                subject: Some(first.subject.actor_id.clone()),
                target: Some(target_summary),
                winner: None,
            });
            continue;
        }

        let eval = runtime
            .evaluators
            .entry(zone_id.clone())
            .or_insert_with(|| {
                EncounterEvaluator::new(
                    engine.project.id.clone(),
                    epoch,
                    EvalMode::Live,
                    BTreeSet::from([zone_id.clone()]),
                    BTreeMap::from([(zone_id.clone(), target_summary.clone())]),
                )
            });
        // Reset per-tick latch when RepeatScope allows every eligible entry.
        if spec.repeat_scope == RepeatScope::EveryEligible {
            eval.issued.clear();
        }
        let next_seq = eval.seq + 1;
        let records: Vec<EvalRecord> = batch
            .iter()
            .enumerate()
            .map(|(idx, d)| EvalRecord {
                record_id: format!("r{idx}"),
                instance_id: zone_id.clone(),
                subject_id: d.subject.actor_id.clone(),
                condition_ok,
            })
            .collect();
        let outcome = eval.evaluate(
            &EvalContext {
                is_owner: true,
                world_id: engine.project.id.clone(),
                epoch,
                tick: next_seq,
                mode: EvalMode::Live,
            },
            &records,
        );

        let mut trace_rows = Vec::new();
        for row in &outcome.trace {
            let (status, reason) = match row.code {
                EvalTraceCode::IntentIssued => ("applied", "intent-issued"),
                EvalTraceCode::ConditionFalse => ("declined", "condition-false"),
                EvalTraceCode::AlreadyIssued => ("declined", "already-issued"),
                EvalTraceCode::MissingLocalTarget => ("declined", "missing-local-target"),
                EvalTraceCode::DuplicateSample => ("declined", "duplicate-sample"),
                EvalTraceCode::AmbiguousLocalTarget => ("declined", "ambiguous-local-target"),
                EvalTraceCode::ContradictorySample => ("declined", "contradictory-sample"),
                EvalTraceCode::WouldIssue => ("rehearsal", "would-issue"),
            };
            trace_rows.push(EncounterTraceEntry {
                tick: sample_tick,
                zone_id: zone_id.clone(),
                zone_actor: zone_actor_id.clone(),
                zone_label: spec.label.clone(),
                mode: "live".into(),
                phase: phase_str.clone(),
                status: status.into(),
                reason: reason.into(),
                subject: Some(row.subject_id.clone()),
                target: row.target.clone(),
                winner: None,
            });
        }

        if !outcome.effects.is_empty() {
            if spec.repeat_scope == RepeatScope::OncePerRun {
                runtime.run_issued_zones.insert(zone_id.clone());
            }
            let entrants: Vec<String> = batch.iter().map(|d| d.subject.actor_id.clone()).collect();
            let mut applied_any_non_credit = false;
            let mut persist_needed = false;
            for action in &compiled {
                match action.effect {
                    EncounterEffectKind::SetDoorOpen | EncounterEffectKind::SetDoorClosed => {
                        let open = action.effect == EncounterEffectKind::SetDoorOpen;
                        // Read live component state so rebuilds/restarts that reset
                        // the door to closed always admit re-opening.
                        let live_open = engine
                            .entities
                            .get(&action.scene_actor_id)
                            .and_then(|entity| custom.get(*entity).ok())
                            .and_then(|comps| comps.0.get("Door"))
                            .and_then(|door| door.get("open"))
                            .is_some_and(Evaluated::as_bool);
                        ledger_res
                            .ledger
                            .gates
                            .insert(action.scene_actor_id.clone(), live_open);
                        let res = ledger_res
                            .ledger
                            .set_desired_gate(&action.scene_actor_id, open);
                        if res.status == AdmissionStatus::Applied {
                            applied_any_non_credit = true;
                            if spec.repeat_scope == RepeatScope::OncePerSavedWorld {
                                engine
                                    .save_data
                                    .encounter_gates
                                    .insert(action.scene_actor_id.clone(), open);
                                persist_needed = true;
                            }
                            if let Some(&entity) = engine.entities.get(&action.scene_actor_id)
                                && let Ok(mut comps) = custom.get_mut(entity)
                            {
                                comps
                                    .0
                                    .entry("Door".to_string())
                                    .or_default()
                                    .insert("open".to_string(), Evaluated::Bool(open));
                            }
                            effects.0.push(Effect::SetComponentField {
                                actor: action.scene_actor_id.clone(),
                                component: "Door".into(),
                                field: "open".into(),
                                value: Evaluated::Bool(open),
                            });
                        } else {
                            trace_rows.push(EncounterTraceEntry {
                                tick: sample_tick,
                                zone_id: zone_id.clone(),
                                zone_actor: zone_actor_id.clone(),
                                zone_label: spec.label.clone(),
                                mode: "live".into(),
                                phase: phase_str.clone(),
                                status: format!("{:?}", res.status).to_lowercase(),
                                reason: res.reason,
                                subject: entrants.first().cloned(),
                                target: Some(action.scene_actor_id.clone()),
                                winner: None,
                            });
                        }
                    }
                    EncounterEffectKind::SetLightColor => {
                        // Emit `Effect::SetLightColor` for both 3D and 2D lights
                        // on direct hosts and integrated clients.
                        applied_any_non_credit = true;
                        if spec.repeat_scope == RepeatScope::OncePerSavedWorld {
                            engine
                                .save_data
                                .encounter_light_colors
                                .insert(action.scene_actor_id.clone(), action.color.clone());
                            persist_needed = true;
                        }
                        effects.0.push(Effect::SetLightColor {
                            actor: action.scene_actor_id.clone(),
                            color: action.color.clone(),
                        });
                        if let Some(&entity) = engine.entities.get(&action.scene_actor_id)
                            && let Ok(mut comps) = custom.get_mut(entity)
                            && let Some(bag) = comps.0.get_mut("Light")
                        {
                            bag.insert("color".to_string(), Evaluated::Text(action.color.clone()));
                            bag.insert("on".to_string(), Evaluated::Bool(true));
                        }
                    }
                    EncounterEffectKind::PlayLocalCue => {
                        // Play positional SFX via `Effect::PlaySound`; allow repeat
                        // cues under `EveryEligible` while keeping at-most-one per
                        // epoch for `OncePer*`.
                        let cue_tick = if spec.repeat_scope == RepeatScope::EveryEligible {
                            sample_tick
                        } else {
                            0
                        };
                        if runtime.emitted_cues.insert((
                            epoch,
                            format!("{zone_id}:{}", action.action_id),
                            cue_tick,
                        )) {
                            applied_any_non_credit = true;
                            runtime
                                .record_live_cue(action.scene_actor_id.clone(), action.cue.clone());
                            effects.0.push(Effect::PlaySound {
                                actor: zone_actor_id.clone(),
                                sound: action.cue.clone(),
                                volume: 1.0,
                                pitch: 1.0,
                                loop_: false,
                                bus: SoundBus::Sfx,
                                at: Some(action.scene_actor_id.clone()),
                            });
                        }
                    }
                    EncounterEffectKind::AddSalvageCredit => {
                        if spec.repeat_scope != RepeatScope::OncePerSavedWorld {
                            trace_rows.push(EncounterTraceEntry {
                                tick: sample_tick,
                                zone_id: zone_id.clone(),
                                zone_actor: zone_actor_id.clone(),
                                zone_label: spec.label.clone(),
                                mode: "live".into(),
                                phase: phase_str.clone(),
                                status: "declined".into(),
                                reason: "saved-scope-required".into(),
                                subject: entrants.first().cloned(),
                                target: Some(action.scene_actor_id.clone()),
                                winner: None,
                            });
                            continue;
                        }
                        ledger_res
                            .ledger
                            .gates
                            .entry(action.scene_actor_id.clone())
                            .or_insert(false);
                        // register eligible entrants as credit owners so
                        // `admit_award` can select a deterministic single winner.
                        let mut allowed: BTreeSet<String> =
                            ledger_res.ledger.credits.keys().cloned().collect();
                        for entrant in &entrants {
                            ledger_res
                                .ledger
                                .credits
                                .entry(entrant.clone())
                                .or_insert(0);
                            allowed.insert(entrant.clone());
                        }
                        let vol = sanitize_claim_segment(&zone_id, "zone");
                        let slot = sanitize_claim_segment(&spec.activation_slot, "default");
                        if let Ok(attempt) = ledger_res.ledger.mint_attempt(&vol, &slot) {
                            let res = ledger_res.ledger.admit_award(
                                &vol,
                                &slot,
                                &action.scene_actor_id,
                                action.delta,
                                &allowed,
                                &entrants,
                                sample_tick,
                                &attempt,
                                InjectFault::None,
                            );
                            if res.status == AdmissionStatus::Applied {
                                persist_needed = true;
                            }
                            trace_rows.push(EncounterTraceEntry {
                                tick: sample_tick,
                                zone_id: zone_id.clone(),
                                zone_actor: zone_actor_id.clone(),
                                zone_label: spec.label.clone(),
                                mode: "live".into(),
                                phase: phase_str.clone(),
                                status: format!("{:?}", res.status).to_lowercase(),
                                reason: res.reason,
                                subject: entrants.first().cloned(),
                                target: Some(action.scene_actor_id.clone()),
                                winner: res.receipt.map(|r| r.winner),
                            });
                        }
                    }
                }
            }
            if applied_any_non_credit
                && let Some(ref claim_key) = saved_claim_key
                && !ledger_res.ledger.claims.contains_key(claim_key)
            {
                let winner = entrants.first().cloned().unwrap_or_default();
                ledger_res.ledger.claims.insert(
                    claim_key.clone(),
                    AdmissionReceipt {
                        attempt: AttemptId {
                            key: claim_key.clone(),
                            admitted_by: "local-authority".into(),
                            attempt_seq: 1,
                        },
                        tick: sample_tick,
                        winner: winner.clone(),
                        from_value: 0,
                        to_value: 0,
                        gate: target_summary.clone(),
                        candidates: entrants,
                    },
                );
                persist_needed = true;
            }
            if persist_needed {
                ledger_res.persist_to_engine(&mut engine);
            }
        }

        for row in trace_rows {
            runtime.push_trace(row);
        }
    }
}

/// Runs a completely isolated shadow rehearsal of the `EncounterZone` on
/// `zone_actor_id`. Never calls `engine.fire` and never
/// mutates any live door, light, audio cue, variable, or claim ledger.
#[cfg_attr(not(feature = "workbench"), allow(dead_code))]
pub fn rehearse_encounter(
    engine: &Engine,
    runtime: &mut EncounterRuntime,
    zone_actor_id: &str,
    subject: &str,
    override_condition: Option<bool>,
) -> Vec<EncounterTraceEntry> {
    let Some(actor) = engine.actor(zone_actor_id) else {
        return vec![EncounterTraceEntry {
            tick: runtime.tick,
            zone_id: String::new(),
            zone_actor: zone_actor_id.to_string(),
            zone_label: String::new(),
            mode: "test".into(),
            phase: "rehearsal".into(),
            status: "declined".into(),
            reason: "missing-zone-actor".into(),
            subject: None,
            target: None,
            winner: None,
        }];
    };
    let Some((_, spec, zone_id)) = actor.components.encounter_zone() else {
        return vec![EncounterTraceEntry {
            tick: runtime.tick,
            zone_id: String::new(),
            zone_actor: zone_actor_id.to_string(),
            zone_label: actor.name.clone(),
            mode: "test".into(),
            phase: "rehearsal".into(),
            status: "declined".into(),
            reason: "actor-has-no-encounter-zone".into(),
            subject: None,
            target: None,
            winner: None,
        }];
    };
    let snap = match snapshot_for_actor(engine, &engine.project.id, zone_actor_id) {
        Ok(snap) => snap,
        Err(why) => {
            return vec![EncounterTraceEntry {
                tick: runtime.tick,
                zone_id: zone_id.to_string(),
                zone_actor: zone_actor_id.to_string(),
                zone_label: spec.label.clone(),
                mode: "test".into(),
                phase: "rehearsal".into(),
                status: "declined".into(),
                reason: format!("missing-local-target: {why}"),
                subject: None,
                target: None,
                winner: None,
            }];
        }
    };
    let session =
        match runtime
            .shadow_host
            .open(&snap, zone_actor_id, &spec.actions, &BTreeMap::new())
        {
            Ok(id) => id,
            Err(err) => {
                return vec![EncounterTraceEntry {
                    tick: runtime.tick,
                    zone_id: zone_id.to_string(),
                    zone_actor: zone_actor_id.to_string(),
                    zone_label: spec.label.clone(),
                    mode: "test".into(),
                    phase: "rehearsal".into(),
                    status: "declined".into(),
                    reason: format!("missing-local-target: {err}"),
                    subject: None,
                    target: None,
                    winner: None,
                }];
            }
        };
    let cond_ok = override_condition.unwrap_or_else(|| eval_condition(engine, spec));
    let test_result = runtime.shadow_host.test(session);
    runtime.shadow_host.close(session);
    let shadow_rows = match test_result {
        Ok((rows, _)) => rows,
        Err(why) => {
            return vec![EncounterTraceEntry {
                tick: runtime.tick,
                zone_id: zone_id.to_string(),
                zone_actor: zone_actor_id.to_string(),
                zone_label: spec.label.clone(),
                mode: "test".into(),
                phase: "rehearsal".into(),
                status: "declined".into(),
                reason: why,
                subject: None,
                target: None,
                winner: None,
            }];
        }
    };
    let ghost_target = if shadow_rows.is_empty() {
        format!("shadow/{zone_id}")
    } else {
        let mut unique = Vec::new();
        for row in &shadow_rows {
            let label = format!("{}/{}", row.shadow_target.world_scope, row.member_path);
            if !unique.contains(&label) {
                unique.push(label);
            }
        }
        unique.join(", ")
    };
    let mut test_eval = EncounterEvaluator::new(
        engine.project.id.clone(),
        runtime.epoch.max(1),
        EvalMode::Test,
        BTreeSet::from([zone_id.to_string()]),
        BTreeMap::from([(zone_id.to_string(), ghost_target)]),
    );
    let subj = if subject.trim().is_empty() {
        "rehearsal-subject".to_string()
    } else {
        subject.to_string()
    };
    let batch = test_eval.evaluate(
        &EvalContext {
            is_owner: true,
            world_id: engine.project.id.clone(),
            epoch: runtime.epoch.max(1),
            tick: 1,
            mode: EvalMode::Test,
        },
        &[EvalRecord {
            record_id: "rehearsal-0".into(),
            instance_id: zone_id.to_string(),
            subject_id: subj,
            condition_ok: cond_ok,
        }],
    );
    let mut out = Vec::new();
    for row in batch.trace {
        let (status, reason) = match row.code {
            EvalTraceCode::WouldIssue => ("rehearsal", "would-issue"),
            EvalTraceCode::ConditionFalse => ("rehearsal", "condition-false"),
            EvalTraceCode::MissingLocalTarget => ("rehearsal", "missing-local-target"),
            other => (
                "rehearsal",
                match other {
                    EvalTraceCode::AlreadyIssued => "already-issued",
                    EvalTraceCode::AmbiguousLocalTarget => "ambiguous-local-target",
                    EvalTraceCode::ContradictorySample => "contradictory-sample",
                    EvalTraceCode::DuplicateSample => "duplicate-sample",
                    EvalTraceCode::IntentIssued => "would-issue",
                    _ => "rehearsal",
                },
            ),
        };
        out.push(EncounterTraceEntry {
            tick: runtime.tick,
            zone_id: zone_id.to_string(),
            zone_actor: zone_actor_id.to_string(),
            zone_label: spec.label.clone(),
            mode: "test".into(),
            phase: "rehearsal".into(),
            status: status.into(),
            reason: reason.into(),
            subject: Some(row.subject_id),
            target: row.target,
            winner: None,
        });
    }
    let _ = SlotKind::Door;
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use blockloom_core::components::{ActorComponent, ComponentField};
    use blockloom_core::encounter::{
        EncounterActionSpec, EncounterBounds, EncounterConditionKind, EncounterEffectKind,
        EncounterTrigger, EncounterZoneSpec, EntrantFilter, RepeatScope, TargetBindingScope,
    };
    use blockloom_core::prefab::PrefabLink;
    use blockloom_core::project::{Actor, Project};
    use blockloom_core::resources::ResourceRef;
    use blockloom_core::scene::{Mode, Visual};
    use blockloom_core::workbench::{WorkbenchMode, WorkbenchSettings};

    fn make_airlock(prefix: &str, root_pos: [f32; 3], rot_y_deg: f32) -> Vec<Actor> {
        let root_id = format!("{prefix}_root");
        let door_id = format!("{prefix}_door");
        let chime_id = format!("{prefix}_chime");
        let source = ResourceRef {
            id: "prefab-airlock".into(),
            path: "assets/prefabs/airlock.blockprefab".into(),
        };

        let mut root = Actor::new(
            &format!("{prefix} Airlock"),
            Visual::Cuboid {
                color: "#666666".into(),
                size: [1.0, 1.0, 1.0],
            },
        );
        root.id = root_id.clone();
        root.components.placement_mut().position = root_pos;
        root.components.placement_mut().rotation = [0.0, rot_y_deg, 0.0];
        root.components.0.push(ActorComponent::Prefab {
            prefab: PrefabLink {
                source: source.clone(),
                member: String::new(),
                // real prefab roots leave `instance` empty; child members point to `root_id`.
                instance: String::new(),
                overrides: Vec::new(),
            },
        });
        root.components.0.push(ActorComponent::EncounterZone {
            bounds: EncounterBounds {
                half_extents: [3.0, 2.0, 1.0],
                ..Default::default()
            },
            zone: EncounterZoneSpec {
                label: format!("{prefix} Zone"),
                enabled: true,
                trigger: EncounterTrigger::Enter,
                dwell_ticks: 1,
                entrant_filter: EntrantFilter::PlayersOnly,
                entrant_name: String::new(),
                condition: EncounterConditionKind::GlobalVarTruthy,
                condition_var: "power_on".into(),
                condition_value: String::new(),
                repeat_scope: RepeatScope::OncePerRun,
                activation_slot: "open".into(),
                rule_revision: 1,
                actions: vec![
                    EncounterActionSpec {
                        action_id: "open_door".into(),
                        target_scope: TargetBindingScope::LocalMember,
                        target_member: "door".into(),
                        target_kind: SlotKind::Door,
                        effect: EncounterEffectKind::SetDoorOpen,
                        color: String::new(),
                        cue: String::new(),
                        delta: 0,
                    },
                    EncounterActionSpec {
                        action_id: "play_chime".into(),
                        target_scope: TargetBindingScope::LocalMember,
                        target_member: "chime".into(),
                        target_kind: SlotKind::AudioCue,
                        effect: EncounterEffectKind::PlayLocalCue,
                        color: String::new(),
                        cue: "airlock_chime".into(),
                        delta: 0,
                    },
                ],
                ..Default::default()
            },
            zone_id: format!("zone_{prefix}"),
        });

        let mut door = Actor::new(
            &format!("{prefix} Door"),
            Visual::Cuboid {
                color: "#888888".into(),
                size: [1.0, 2.0, 0.2],
            },
        );
        door.id = door_id;
        door.components.placement_mut().position = [root_pos[0], root_pos[1], root_pos[2] + 2.0];
        door.components.0.push(ActorComponent::Prefab {
            prefab: PrefabLink {
                source: source.clone(),
                member: "door".into(),
                instance: root_id.clone(),
                overrides: Vec::new(),
            },
        });
        door.components.0.push(ActorComponent::Custom {
            name: "Door".into(),
            fields: vec![ComponentField {
                name: "open".into(),
                value: Evaluated::Bool(false),
            }],
        });

        let mut chime = Actor::new(
            &format!("{prefix} Chime"),
            Visual::Cuboid {
                color: "#AAAAAA".into(),
                size: [0.3, 0.3, 0.3],
            },
        );
        chime.id = chime_id;
        chime.components.placement_mut().position = [root_pos[0], root_pos[1] + 2.0, root_pos[2]];
        chime.components.0.push(ActorComponent::Prefab {
            prefab: PrefabLink {
                source,
                member: "chime".into(),
                instance: root_id,
                overrides: Vec::new(),
            },
        });
        chime.components.0.push(ActorComponent::Custom {
            name: "Audio".into(),
            fields: Vec::new(),
        });

        vec![root, door, chime]
    }

    fn door_open(app: &App, actor_id: &str) -> bool {
        let entity = app.world().non_send::<Engine>().entities[actor_id];
        app.world()
            .get::<CustomComponents>(entity)
            .and_then(|c| c.0.get("Door"))
            .and_then(|d| d.get("open"))
            .is_some_and(Evaluated::as_bool)
    }

    fn move_actor(app: &mut App, actor_id: &str, pos: Vec3) {
        let entity = app.world().non_send::<Engine>().entities[actor_id];
        let mut t = app.world_mut().get_mut::<Transform>(entity).unwrap();
        t.translation = pos;
        let pose = *t;
        if let Some(mut p) = app.world_mut().get_mut::<PhysicsPose>(entity) {
            p.0 = pose;
        }
    }

    #[test]
    fn duplicated_rotated_prefab_airlocks_stay_isolated_and_trace_conditions_and_rehearsal() {
        blockloom_core::value::register_blockloom_operators();
        let mut project = Project::starter("Airlocks", Mode::ThreeD);
        project.workbench = WorkbenchSettings {
            mode: WorkbenchMode::FixedBrush,
            encounter_zones: true,
            ..Default::default()
        };
        project.actors.clear();
        project
            .actors
            .extend(make_airlock("a", [0.0, 0.0, 0.0], 0.0));
        // Airlock B is rotated 90 degrees around Y so local X (half_extent=3) lies along world Z.
        project
            .actors
            .extend(make_airlock("b", [20.0, 0.0, 0.0], 90.0));

        for idx in [1, 2] {
            let mut p = Actor::new(
                &format!("Player {idx}"),
                Visual::Cuboid {
                    color: "#FFFFFF".into(),
                    size: [0.6, 1.8, 0.6],
                },
            );
            p.id = format!("player_{idx}");
            p.components.placement_mut().position = [-10.0, 0.0, idx as f32];
            project.actors.push(p);
        }

        let (_tx, rx) = std::sync::mpsc::channel();
        let mut engine = Engine::new(rx, Mode::ThreeD);
        engine.project = project.clone();
        engine.vm.load(&project);
        engine
            .variables
            .write("", "power_on", Evaluated::Bool(false));

        let mut app = crate::simulation::headless(engine, Mode::ThreeD, true);
        app.update(); // starts clock and runs rebuild_world
        app.update(); // tick 1: activates zones while both players stand outside

        // 1. Shadow rehearsal of Airlock B predicts would-issue without opening any live door or cue.
        {
            let engine = app.world().non_send::<Engine>();
            let mut scratch = EncounterRuntime::default();
            scratch.begin_epoch();
            let rows = rehearse_encounter(engine, &mut scratch, "b_root", "player_1", Some(true));
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].mode, "test");
            assert_eq!(rows[0].reason, "would-issue");
        }
        assert!(!door_open(&app, "a_door"));
        assert!(!door_open(&app, "b_door"));
        assert!(
            app.world()
                .resource::<EncounterRuntime>()
                .last_live_cues
                .is_empty()
        );

        // 2. Player 1 walks into rotated Airlock B along its rotated long axis (world Z = +2.5) while power_on=false.
        move_actor(&mut app, "player_1", Vec3::new(20.0, 0.0, 2.5));
        app.update(); // tick N: sample
        app.update(); // tick N+1: deliver
        assert!(
            !door_open(&app, "b_door"),
            "condition-false must not open door B"
        );
        assert!(!door_open(&app, "a_door"), "door A stays closed");
        let trace = &app.world().resource::<EncounterRuntime>().trace;
        assert!(
            trace
                .iter()
                .any(|r| r.zone_id == "zone_b" && r.reason == "condition-false"),
            "expected condition-false trace, got {trace:?}"
        );

        // 3. Player 1 exits, power turns on, then Player 1 and Player 2 enter Airlock B on the same tick.
        move_actor(&mut app, "player_1", Vec3::new(-10.0, 0.0, 0.0));
        app.update();
        app.world_mut().non_send_mut::<Engine>().variables.write(
            "",
            "power_on",
            Evaluated::Bool(true),
        );
        move_actor(&mut app, "player_1", Vec3::new(20.0, 0.0, 2.5));
        move_actor(&mut app, "player_2", Vec3::new(20.0, 0.0, -2.5));
        app.update(); // tick N: sample both entrants inside rotated B
        app.update(); // tick N+1: deliver once

        assert!(
            door_open(&app, "b_door"),
            "door B should open once power is on"
        );
        assert!(
            !door_open(&app, "a_door"),
            "door A must stay strictly isolated"
        );
        let rt = app.world().resource::<EncounterRuntime>();
        assert_eq!(
            rt.last_live_cues.len(),
            1,
            "simultaneous entry emits at most one chime cue"
        );
        assert_eq!(
            rt.last_live_cues[0],
            ("b_chime".to_string(), "airlock_chime".to_string())
        );

        // 4. Re-entering Airlock B later declines with already-issued and emits no second cue.
        move_actor(&mut app, "player_1", Vec3::new(-10.0, 0.0, 0.0));
        move_actor(&mut app, "player_2", Vec3::new(-10.0, 0.0, 1.0));
        app.update();
        move_actor(&mut app, "player_1", Vec3::new(20.0, 0.0, 2.5));
        app.update();
        app.update();
        let rt = app.world().resource::<EncounterRuntime>();
        assert_eq!(rt.last_live_cues.len(), 1);
        assert!(
            rt.trace
                .iter()
                .any(|r| r.zone_id == "zone_b" && r.reason == "already-issued"),
            "expected already-issued trace on re-entry"
        );
    }

    fn review_app(zone_rule: impl Fn(&mut EncounterZoneSpec)) -> App {
        blockloom_core::value::register_blockloom_operators();
        let mut project = Project::starter("Airlocks", Mode::ThreeD);
        project.id = "proj-airlocks".into();
        project.workbench = WorkbenchSettings {
            mode: WorkbenchMode::FixedBrush,
            encounter_zones: true,
            ..Default::default()
        };
        project.actors.clear();
        let mut lock = make_airlock("a", [0.0; 3], 0.0);
        zone_rule(lock[0].components.encounter_zone_mut().unwrap().1);
        project.actors.extend(lock);
        let mut p = Actor::new(
            "Player 1",
            Visual::Cuboid {
                color: "#FFFFFF".into(),
                size: [0.6, 1.8, 0.6],
            },
        );
        p.id = "player_1".into();
        p.components.placement_mut().position = [-10.0, 0.0, 0.0];
        project.actors.push(p);
        let (_tx, rx) = std::sync::mpsc::channel();
        let mut engine = Engine::new(rx, Mode::ThreeD);
        engine.project = project.clone();
        engine.vm.load(&project);
        engine
            .variables
            .write("", "power_on", Evaluated::Bool(true));
        let mut app = crate::simulation::headless(engine, Mode::ThreeD, true);
        app.update();
        app.update();
        app
    }

    fn walk_in(app: &mut App) {
        move_actor(app, "player_1", Vec3::ZERO);
        app.update();
        app.update();
        app.update();
    }

    #[test]
    fn review_door_opens_on_second_run() {
        let mut app = review_app(|_| {});
        walk_in(&mut app);
        assert!(door_open(&app, "a_door"), "first run opens");
        app.world_mut().non_send_mut::<Engine>().rebuild = true;
        app.world_mut()
            .resource_mut::<EncounterRuntime>()
            .begin_epoch();
        app.update();
        app.update();
        app.update();
        assert!(
            !door_open(&app, "a_door"),
            "rebuild reseeds the authored closed door"
        );
        move_actor(&mut app, "player_1", Vec3::new(-10.0, 0.0, 0.0));
        app.update();
        app.update();
        walk_in(&mut app);
        assert!(door_open(&app, "a_door"), "second run opens too");
    }

    #[test]
    fn review_salvage_credit_awards_and_persists_across_restarts() {
        let dir = std::env::temp_dir().join(format!("blockloom-enc-save-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let save_file = dir.join("slot.json");

        // Run 1: awards credit and persists claim to `save_file`.
        {
            let mut app = review_app(|z| {
                z.repeat_scope = RepeatScope::OncePerSavedWorld;
                z.actions.truncate(1);
                z.actions[0].effect = EncounterEffectKind::AddSalvageCredit;
                z.actions[0].delta = 5;
            });
            app.world_mut().non_send_mut::<Engine>().save_path = save_file.clone();
            walk_in(&mut app);
            let trace = app.world().resource::<EncounterRuntime>().trace.clone();
            assert!(
                trace
                    .iter()
                    .any(|r| r.winner.as_deref() == Some("player_1")),
                "expected credit winner, got {trace:#?}"
            );
            assert!(save_file.is_file(), "claim receipt must persist to disk");
        }

        // Run 2 (fresh world loading the same save file): declines as already-claimed.
        {
            let mut app = review_app(|z| {
                z.repeat_scope = RepeatScope::OncePerSavedWorld;
                z.actions.truncate(1);
                z.actions[0].effect = EncounterEffectKind::AddSalvageCredit;
                z.actions[0].delta = 5;
            });
            let loaded = blockloom_core::save::read(&save_file).unwrap();
            {
                let mut engine = app.world_mut().non_send_mut::<Engine>();
                engine.save_path = save_file.clone();
                engine.save_data = loaded;
                engine.save_serial += 1;
            }
            walk_in(&mut app);
            let trace = app.world().resource::<EncounterRuntime>().trace.clone();
            assert!(
                trace.iter().any(|r| r.reason == "already-claimed"),
                "expected already-claimed on restart, got {trace:#?}"
            );
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn once_per_saved_world_door_reopens_after_restart_without_refiring() {
        let dir = std::env::temp_dir().join(format!("blockloom-enc-door-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let save_file = dir.join("slot.json");

        // Run 1: opens door and persists both claim and door gate state.
        {
            let mut app = review_app(|z| {
                z.repeat_scope = RepeatScope::OncePerSavedWorld;
            });
            app.world_mut().non_send_mut::<Engine>().save_path = save_file.clone();
            walk_in(&mut app);
            assert!(door_open(&app, "a_door"), "door opens on first run");
            assert!(save_file.is_file());
        }

        // Run 2: fresh app restores saved door state immediately and declines re-trigger.
        {
            let mut app = review_app(|z| {
                z.repeat_scope = RepeatScope::OncePerSavedWorld;
            });
            let loaded = blockloom_core::save::read(&save_file).unwrap();
            {
                let mut engine = app.world_mut().non_send_mut::<Engine>();
                engine.save_path = save_file.clone();
                engine.save_data = loaded;
                engine.save_serial += 1;
            }
            app.update();
            assert!(
                door_open(&app, "a_door"),
                "saved door state must rehydrate open on load before re-entry"
            );
            walk_in(&mut app);
            let trace = app.world().resource::<EncounterRuntime>().trace.clone();
            assert!(
                trace.iter().any(|r| r.reason == "already-claimed"),
                "re-entering saved zone declines with already-claimed: {trace:#?}"
            );
            assert!(door_open(&app, "a_door"), "door stays open");
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn once_per_run_does_not_refire_after_scene_switch() {
        let mut app = review_app(|z| {
            z.repeat_scope = RepeatScope::OncePerRun;
        });
        walk_in(&mut app);
        assert!(door_open(&app, "a_door"));
        assert_eq!(
            app.world()
                .resource::<EncounterRuntime>()
                .last_live_cues
                .len(),
            1
        );

        // Simulate a mid-run scene switch (bumps scene_serial without starting a new run).
        move_actor(&mut app, "player_1", Vec3::new(-10.0, 0.0, 0.0));
        app.world_mut().non_send_mut::<Engine>().scene_serial += 1;
        app.update();
        app.update();

        walk_in(&mut app);
        let rt = app.world().resource::<EncounterRuntime>();
        assert_eq!(
            rt.last_live_cues.len(),
            1,
            "OncePerRun zone must not refire after a scene switch"
        );
        assert!(
            rt.trace.iter().any(|r| r.reason == "already-issued"),
            "expected already-issued trace after scene switch"
        );
    }
}
